//! Workflow inbox and task decisions over HTTP (E09-003): the Purchase Request approval as
//! shipped. Approvers see and act on their own tasks only.
#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use http_body_util::BodyExt;
use rustapex_auth::{NewUser, Password, SESSION_COOKIE, SessionToken, UserStore};
use rustapex_server::{AppState, StaticSecrets, router};
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;

mod common;
use common::TOKEN;

const SCHEMA: &str = include_str!("../../../examples/purchase-request/schema.sql");
const APP: &str = include_str!("../../../examples/purchase-request/app.yaml");
const PASSWORD: &str = "correct-horse-battery-staple-7";
const API: &str = "/api/v1/runtime/apps/purchase-request";

struct Reply {
    status: StatusCode,
    json: Value,
}

struct Session {
    token: SessionToken,
    csrf: String,
}

struct Demo {
    router: Router,
    pool: PgPool,
}

impl Demo {
    async fn new(pool: PgPool, app: &str) -> Self {
        sqlx::raw_sql(SCHEMA).execute(&pool).await.unwrap();
        let db: String = sqlx::query_scalar("select current_database()::text")
            .fetch_one(&pool)
            .await
            .unwrap();
        let base = std::env::var("DATABASE_URL").unwrap();
        let url = format!("{}/{db}", base.rsplit_once('/').unwrap().0);
        let secrets = StaticSecrets::new([("RUSTAPEX_DB_PRIMARY", url)]);
        let demo = Self {
            router: router(AppState::with_secrets(
                common::seeded(pool.clone()).await,
                Arc::new(secrets),
            )),
            pool,
        };
        let req = Request::post("/api/v1/applications")
            .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
            .header(header::CONTENT_TYPE, "application/yaml")
            .body(Body::from(app.to_owned()))
            .unwrap();
        let created = demo.send(req).await;
        assert_eq!(created.status, StatusCode::CREATED, "{}", created.json);
        let req = Request::post("/api/v1/applications/purchase-request/publish")
            .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
            .body(Body::empty())
            .unwrap();
        let published = demo.send(req).await;
        assert_eq!(published.status, StatusCode::OK, "{}", published.json);
        demo
    }

    async fn send(&self, req: Request<Body>) -> Reply {
        let res = self.router.clone().oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        Reply {
            status,
            json: serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        }
    }

    async fn user(&self, username: &str, roles: &[&str]) -> Session {
        UserStore::new(self.pool.clone())
            .create(
                &NewUser {
                    username: username.into(),
                    email: None,
                    display_name: None,
                    password: Password::new(PASSWORD),
                },
                "test",
            )
            .await
            .unwrap();
        for role in roles {
            let req = Request::put(format!(
                "/api/v1/applications/purchase-request/roles/{role}/users/{username}"
            ))
            .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
            .body(Body::empty())
            .unwrap();
            let r = self.send(req).await;
            assert!(r.status.is_success(), "{}", r.json);
        }
        let req = Request::post("/api/v1/auth/login")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({ "username": username, "password": PASSWORD }).to_string(),
            ))
            .unwrap();
        let res = self.router.clone().oneshot(req).await.unwrap();
        let token = res
            .headers()
            .get_all(header::SET_COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .find_map(|c| c.strip_prefix(&format!("{SESSION_COOKIE}=")))
            .and_then(|rest| rest.split(';').next())
            .and_then(SessionToken::from_client)
            .unwrap();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        Session {
            token,
            csrf: body["csrf_token"].as_str().unwrap().to_owned(),
        }
    }

    async fn get(&self, uri: &str, s: Option<&Session>) -> Reply {
        let mut req = Request::get(uri);
        if let Some(s) = s {
            req = req.header(
                header::COOKIE,
                format!("{SESSION_COOKIE}={}", s.token.expose()),
            );
        }
        self.send(req.body(Body::empty()).unwrap()).await
    }

    async fn post(&self, uri: &str, s: &Session, body: Value) -> Reply {
        self.post_with(uri, s, body, Some(&s.csrf)).await
    }

    async fn post_with(&self, uri: &str, s: &Session, body: Value, csrf: Option<&str>) -> Reply {
        let mut req = Request::post(uri)
            .header(header::CONTENT_TYPE, "application/json")
            .header(
                header::COOKIE,
                format!("{SESSION_COOKIE}={}", s.token.expose()),
            );
        if let Some(c) = csrf {
            req = req.header("x-csrf-token", c);
        }
        self.send(req.body(Body::from(body.to_string())).unwrap())
            .await
    }

    async fn request(&self, amount: i64) -> String {
        let id: i64 = sqlx::query_scalar(
            "insert into purchase_requests (department, description, amount)
             values ('IT', 'Laptops', $1) returning id",
        )
        .bind(amount)
        .fetch_one(&self.pool)
        .await
        .unwrap();
        id.to_string()
    }

    async fn submit(&self, s: &Session, key: &str) -> Reply {
        self.post(
            &format!("{API}/workflows/purchase_approval/submit"),
            s,
            json!({ "key": key }),
        )
        .await
    }

    async fn inbox(&self, s: &Session) -> Vec<Value> {
        let r = self.get(&format!("{API}/inbox"), Some(s)).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.json);
        r.json["tasks"].as_array().unwrap().clone()
    }

    async fn decide(
        &self,
        s: &Session,
        task: &str,
        decision: &str,
        comment: Option<&str>,
    ) -> Reply {
        self.post(
            &format!("{API}/tasks/{task}/decision"),
            s,
            json!({ "decision": decision, "comment": comment }),
        )
        .await
    }
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn approvers_see_and_act_on_their_own_tasks_only(pool: PgPool) {
    let demo = Demo::new(pool, APP).await;
    let agus = demo.user("agus", &["APP_USER"]).await;
    let rina = demo.user("rina", &["APPROVER"]).await;
    let fina = demo.user("fina", &["FINANCE"]).await;

    let small = demo.request(1_000_000).await;
    let large = demo.request(75_000_000).await;
    for key in [&small, &large] {
        let r = demo.submit(&agus, key).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.json);
        assert_eq!(r.json["instance"]["status"], "running");
        assert_eq!(
            r.json["instance"]["current_step_name"],
            "Department approval"
        );
    }

    // The department approver sees both, finance and the requester see none.
    let tasks = demo.inbox(&rina).await;
    assert_eq!(tasks.len(), 2);
    assert_eq!(tasks[0]["key"], small.as_str());
    assert_eq!(tasks[0]["workflow_name"], "Purchase Request Approval");
    assert_eq!(tasks[0]["step_name"], "Department approval");
    assert_eq!(tasks[0]["submitted_by"], "agus");
    assert_eq!(tasks[0]["record"]["amount"], "1000000");
    assert!(
        tasks[0]["record"].get("status").is_none(),
        "status column left out"
    );
    for field in ["submitted_at", "assigned_at"] {
        let text = tasks[0][field]
            .as_str()
            .unwrap_or_else(|| panic!("{field}: {}", tasks[0]));
        assert!(
            time::OffsetDateTime::parse(text, &time::format_description::well_known::Rfc3339)
                .is_ok(),
            "{field} is RFC 3339: {text}"
        );
    }
    assert!(demo.inbox(&fina).await.is_empty());
    assert!(demo.inbox(&agus).await.is_empty());
    let small_task = tasks[0]["task_id"].as_str().unwrap().to_owned();
    let large_task = tasks[1]["task_id"].as_str().unwrap().to_owned();

    // Someone else's task: 403, and nothing changes.
    for (who, task) in [(&agus, &small_task), (&fina, &small_task)] {
        let r = demo.decide(who, task, "approve", None).await;
        assert_eq!(r.status, StatusCode::FORBIDDEN, "{}", r.json);
    }
    assert_eq!(demo.inbox(&rina).await.len(), 2);

    let r = demo.decide(&rina, &small_task, "approve", Some("OK")).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.json);
    assert_eq!(r.json["instance"]["status"], "approved");
    assert!(r.json["open_task"].is_null());
    // Replayed: the same decision again is accepted and changes nothing.
    let r = demo.decide(&rina, &small_task, "approve", None).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.json);
    assert_eq!(r.json["replayed"], true);
    // A different decision on a decided task is a conflict.
    let r = demo.decide(&rina, &small_task, "reject", None).await;
    assert_eq!(r.status, StatusCode::CONFLICT, "{}", r.json);

    // The large request moves on to finance: it leaves rina's inbox and enters fina's.
    let r = demo.decide(&rina, &large_task, "approve", None).await;
    assert_eq!(r.json["instance"]["current_step"], "finance_review");
    assert!(demo.inbox(&rina).await.is_empty());
    let finance = demo.inbox(&fina).await;
    assert_eq!(finance.len(), 1);
    assert_eq!(finance[0]["step_name"], "Finance review");
    let r = demo
        .decide(
            &fina,
            finance[0]["task_id"].as_str().unwrap(),
            "reject",
            Some("Over budget"),
        )
        .await;
    assert_eq!(r.json["instance"]["status"], "rejected");

    let status: Vec<String> = sqlx::query_scalar(
        "select status from purchase_requests where id = any($1::bigint[]) order by id",
    )
    .bind(vec![
        small.parse::<i64>().unwrap(),
        large.parse::<i64>().unwrap(),
    ])
    .fetch_all(&demo.pool)
    .await
    .unwrap();
    assert_eq!(status, ["APPROVED", "REJECTED"]);
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn inbox_and_actions_are_refused_without_a_session_or_csrf(pool: PgPool) {
    let demo = Demo::new(pool, APP).await;
    let agus = demo.user("agus", &["APP_USER"]).await;
    let rina = demo.user("rina", &["APPROVER"]).await;
    let key = demo.request(1_000_000).await;

    // Anonymous: 401 on the inbox and on its access check; signed in: 204.
    assert_eq!(
        demo.get(&format!("{API}/inbox"), None).await.status,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        demo.get(&format!("{API}/access?path=/inbox"), None)
            .await
            .status,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        demo.get(&format!("{API}/access?path=/inbox"), Some(&rina))
            .await
            .status,
        StatusCode::NO_CONTENT
    );
    // The shell links the inbox for signed-in viewers.
    let shell = demo.get(API, Some(&rina)).await;
    assert_eq!(shell.json["application"]["inbox_path"], "/inbox");

    // No CSRF token: refused before the engine runs.
    let r = demo
        .post_with(
            &format!("{API}/workflows/purchase_approval/submit"),
            &agus,
            json!({ "key": key }),
            None,
        )
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN, "{}", r.json);
    assert_eq!(r.json["error"]["code"], "csrf_failed");
    // Approvers may not start the workflow (start role APP_USER).
    let r = demo.submit(&rina, &key).await;
    assert_eq!(r.status, StatusCode::FORBIDDEN, "{}", r.json);

    let r = demo.submit(&agus, &key).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.json);
    let task = demo.inbox(&rina).await[0]["task_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let r = demo
        .post_with(
            &format!("{API}/tasks/{task}/decision"),
            &rina,
            json!({ "decision": "approve" }),
            Some(&"0".repeat(64)),
        )
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN, "{}", r.json);

    // Bad input: unknown decision, unknown or malformed task, unknown workflow or record.
    let r = demo.decide(&rina, &task, "escalate", None).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.json);
    for bad in ["not-a-uuid", "0193a000-0000-7000-8000-00000000dead"] {
        let r = demo.decide(&rina, bad, "approve", None).await;
        assert_eq!(r.status, StatusCode::NOT_FOUND, "{}", r.json);
    }
    let r = demo
        .post(
            &format!("{API}/workflows/nope/submit"),
            &agus,
            json!({ "key": key }),
        )
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND, "{}", r.json);
    let r = demo.submit(&agus, "999999").await;
    assert_eq!(r.status, StatusCode::NOT_FOUND, "{}", r.json);
    // Submitting again by someone else while it runs: conflict.
    let dewi = demo.user("dewi", &["APP_USER"]).await;
    let r = demo.submit(&dewi, &key).await;
    assert_eq!(r.status, StatusCode::CONFLICT, "{}", r.json);
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn applications_without_workflows_have_no_inbox(pool: PgPool) {
    // The example without its workflow, back to schema 1.1.
    let app = APP
        .split("\n# Approval workflow")
        .next()
        .unwrap()
        .replace("schema_version: \"1.2\"", "schema_version: \"1.1\"");
    let demo = Demo::new(pool, &app).await;
    let rina = demo.user("rina", &["APPROVER"]).await;
    assert_eq!(
        demo.get(&format!("{API}/inbox"), Some(&rina)).await.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        demo.get(&format!("{API}/access?path=/inbox"), Some(&rina))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    assert!(demo.get(API, Some(&rina)).await.json["application"]["inbox_path"].is_null());
}
