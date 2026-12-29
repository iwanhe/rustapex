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
        common::set_departments(&self.pool, username, &common::DEPARTMENTS).await;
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
        .replace("schema_version: \"1.2\"", "schema_version: \"1.1\"")
        .replace(HISTORY_REGION, "");
    assert!(!app.contains("workflow_history"));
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

const FORM: &str = "/requests/edit";

/// The example's history region (E09-007), as written in `app.yaml`.
const HISTORY_REGION: &str = "      - id: approval_history
        type: workflow_history
        title: Approval History
        workflow: purchase_approval
";

impl Demo {
    async fn panel(&self, s: &Session) -> Reply {
        self.get(&format!("{API}/page/workflow?path={FORM}"), Some(s))
            .await
    }

    async fn act(&self, s: &Session, action: &str, comment: Option<&str>) -> Reply {
        self.post(
            &format!("{API}/page/workflow"),
            s,
            json!({ "path": FORM, "workflow": "purchase_approval", "action": action, "comment": comment }),
        )
        .await
    }
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn requesters_submit_and_cancel_from_the_form_page_and_every_action_is_audited(pool: PgPool) {
    let demo = Demo::new(pool, APP).await;
    let agus = demo.user("agus", &["APP_USER"]).await;
    let dewi = demo.user("dewi", &["APP_USER"]).await;
    let rina = demo.user("rina", &["APPROVER"]).await;
    let key = demo.request(1_000_000).await;
    // No record open yet: the workflow is listed but cannot be submitted.
    let r = demo.panel(&dewi).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.json);
    assert!(r.json["key"].is_null());
    assert_eq!(r.json["workflows"][0]["id"], "purchase_approval");
    assert_eq!(r.json["workflows"][0]["can_submit"], false);
    assert_eq!(
        demo.act(&dewi, "submit", None).await.status,
        StatusCode::BAD_REQUEST
    );

    // agus opens the record: the key lives in his page state, not in the request.
    let opened = demo
        .get(
            &format!("{API}/page/state?path={FORM}&key={key}"),
            Some(&agus),
        )
        .await;
    assert_eq!(opened.status, StatusCode::OK, "{}", opened.json);
    let r = demo.panel(&agus).await;
    assert_eq!(r.json["key"], key.as_str());
    assert!(r.json["workflows"][0]["status"].is_null());
    assert_eq!(r.json["workflows"][0]["can_submit"], true);
    assert_eq!(r.json["workflows"][0]["can_cancel"], false);

    let r = demo.act(&agus, "submit", Some("Please approve")).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.json);
    assert_eq!(r.json["instance"]["status"], "running");
    let r = demo.panel(&agus).await;
    let wf = &r.json["workflows"][0];
    assert_eq!(wf["status"], "running");
    assert_eq!(wf["current_step_name"], "Department approval");
    assert_eq!(wf["submitted_by"], "agus");
    assert_eq!(
        (wf["can_submit"].clone(), wf["can_cancel"].clone()),
        (json!(false), json!(true))
    );

    // dewi opens the same record: she sees the state but may not cancel agus's request.
    demo.get(
        &format!("{API}/page/state?path={FORM}&key={key}"),
        Some(&dewi),
    )
    .await;
    assert_eq!(
        demo.panel(&dewi).await.json["workflows"][0]["can_cancel"],
        false
    );
    assert_eq!(
        demo.act(&dewi, "cancel", None).await.status,
        StatusCode::FORBIDDEN
    );
    // Bad input; the approver cannot open the form page at all.
    assert_eq!(
        demo.act(&agus, "explode", None).await.status,
        StatusCode::BAD_REQUEST
    );
    let r = demo
        .post(
            &format!("{API}/page/workflow"),
            &agus,
            json!({ "path": FORM, "workflow": "nope", "action": "submit" }),
        )
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND, "{}", r.json);
    assert_eq!(demo.panel(&rina).await.status, StatusCode::FORBIDDEN);

    let r = demo.act(&agus, "cancel", Some("Changed my mind")).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.json);
    assert_eq!(r.json["instance"]["status"], "cancelled");
    assert_eq!(
        demo.panel(&agus).await.json["workflows"][0]["can_submit"],
        true,
        "a cancelled request can be submitted again"
    );
    // Cancelling again through the record API is a replay.
    let r = demo
        .post(
            &format!("{API}/workflows/purchase_approval/cancel"),
            &agus,
            json!({ "key": key }),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.json);
    assert_eq!(r.json["replayed"], true);

    // Submit again and let rina approve it from her inbox, with a comment.
    demo.act(&agus, "submit", None).await;
    let task = demo.inbox(&rina).await[0]["task_id"]
        .as_str()
        .unwrap()
        .to_owned();
    demo.decide(&rina, &task, "approve", Some("Within budget"))
        .await;
    let r = demo
        .post(
            &format!("{API}/workflows/purchase_approval/cancel"),
            &agus,
            json!({ "key": key }),
        )
        .await;
    assert_eq!(
        r.status,
        StatusCode::CONFLICT,
        "an approved request cannot be cancelled: {}",
        r.json
    );

    // Each action audited with actor and comment (AC E09-004), with IP and request id fields.
    let rows: Vec<(String, String, Value, Option<String>)> = sqlx::query_as(
        "select action, actor, new_data, correlation_id from audit_logs
          where object_type = 'workflow_instance' order by created_at, id",
    )
    .fetch_all(&demo.pool)
    .await
    .unwrap();
    let summary: Vec<_> = rows
        .iter()
        .map(|r| {
            (
                r.0.as_str(),
                r.1.as_str(),
                r.2["comment"].as_str().unwrap_or(""),
            )
        })
        .collect();
    assert_eq!(
        summary,
        [
            ("workflow_submit", "agus", "Please approve"),
            ("workflow_cancel", "agus", "Changed my mind"),
            ("workflow_submit", "agus", ""),
            ("workflow_approve", "rina", "Within budget"),
        ]
    );
    assert!(
        rows.iter().all(|r| r.3.is_some()),
        "every entry carries the request id"
    );
    assert!(rows.iter().all(|r| r.2["key"] == key.as_str()));
}

impl Demo {
    async fn history(&self, s: Option<&Session>, region: &str) -> Reply {
        self.get(
            &format!("{API}/page/workflow/history?path={FORM}&region={region}"),
            s,
        )
        .await
    }
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn the_history_region_shows_every_round_of_the_open_record(pool: PgPool) {
    let demo = Demo::new(pool, APP).await;
    let agus = demo.user("agus", &["APP_USER"]).await;
    let rina = demo.user("rina", &["APPROVER"]).await;
    let fina = demo.user("fina", &["FINANCE"]).await;
    let key = demo.request(75_000_000).await;
    let other = demo.request(1_000_000).await;

    // No record open: an empty trail, not an error.
    let r = demo.history(Some(&agus), "approval_history").await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.json);
    assert!(r.json["key"].is_null());
    assert_eq!(r.json["entries"], json!([]));
    assert_eq!(r.json["workflow_name"], "Purchase Request Approval");

    demo.get(
        &format!("{API}/page/state?path={FORM}&key={key}"),
        Some(&agus),
    )
    .await;
    assert_eq!(
        demo.history(Some(&agus), "approval_history").await.json["entries"],
        json!([])
    );
    // Round 1: submitted and cancelled. Round 2: department, then finance approves.
    demo.act(&agus, "submit", Some("Please approve")).await;
    demo.act(&agus, "cancel", Some("Wrong amount")).await;
    demo.act(&agus, "submit", None).await;
    let task = demo.inbox(&rina).await[0]["task_id"]
        .as_str()
        .unwrap()
        .to_owned();
    demo.decide(&rina, &task, "approve", Some("OK for IT"))
        .await;
    let task = demo.inbox(&fina).await[0]["task_id"]
        .as_str()
        .unwrap()
        .to_owned();
    demo.decide(&fina, &task, "approve", None).await;
    // Another record's trail is not this one's.
    demo.submit(&agus, &other).await;

    let r = demo.history(Some(&agus), "approval_history").await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.json);
    assert_eq!(r.json["key"], key.as_str());
    let entries = r.json["entries"].as_array().unwrap();
    let summary: Vec<_> = entries
        .iter()
        .map(|e| {
            (
                e["round"].as_u64().unwrap(),
                e["action"].as_str().unwrap().to_owned(),
                e["actor"].as_str().unwrap().to_owned(),
                e["comment"].as_str().unwrap_or("").to_owned(),
                e["to_step_name"].as_str().unwrap_or("").to_owned(),
            )
        })
        .collect();
    let row = |round, action: &str, actor: &str, comment: &str, to: &str| {
        (
            round,
            action.to_owned(),
            actor.to_owned(),
            comment.to_owned(),
            to.to_owned(),
        )
    };
    assert_eq!(
        summary,
        [
            row(1, "submit", "agus", "Please approve", "Department approval"),
            row(1, "cancel", "agus", "Wrong amount", ""),
            row(2, "submit", "agus", "", "Department approval"),
            row(2, "approve", "rina", "OK for IT", "Finance review"),
            row(2, "approve", "fina", "", "Approved"),
        ]
    );
    assert_eq!(entries[3]["from_step_name"], "Department approval");
    // Timestamps are RFC 3339 text, in order.
    let at: Vec<&str> = entries.iter().map(|e| e["at"].as_str().unwrap()).collect();
    assert!(at.iter().all(|t| t.contains('T')), "{at:?}");
    assert!(at.windows(2).all(|w| w[0] <= w[1]), "{at:?}");

    // Negative: anonymous, the approver (no access to the form page), a region that is not a
    // history region, an unknown region.
    assert_eq!(
        demo.history(None, "approval_history").await.status,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        demo.history(Some(&rina), "approval_history").await.status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        demo.history(Some(&agus), "request_header").await.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        demo.history(Some(&agus), "nope").await.status,
        StatusCode::NOT_FOUND
    );
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn the_history_region_keeps_its_own_authorization(pool: PgPool) {
    let restricted = APP.replace(
        "        title: Approval History\n",
        "        title: Approval History\n        authorization:\n          roles: [APPROVER]\n",
    );
    assert_ne!(restricted, APP, "the example's history region moved");
    let demo = Demo::new(pool, &restricted).await;
    let agus = demo.user("agus", &["APP_USER"]).await;
    let both = demo.user("lead", &["APP_USER", "APPROVER"]).await;
    // agus may use the form, but not see the history region.
    assert_eq!(demo.panel(&agus).await.status, StatusCode::OK);
    assert_eq!(
        demo.history(Some(&agus), "approval_history").await.status,
        StatusCode::FORBIDDEN
    );
    let r = demo.history(Some(&both), "approval_history").await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.json);
}

// --- delegation and due dates (E09-009) ----------------------------------------------------

fn at(offset: time::Duration) -> String {
    (time::OffsetDateTime::now_utc() + offset)
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap()
}

impl Demo {
    async fn delegate(
        &self,
        s: &Session,
        to: &str,
        from: time::Duration,
        until: time::Duration,
    ) -> Reply {
        self.post(
            &format!("{API}/delegations"),
            s,
            json!({ "delegate": to, "starts_at": at(from), "ends_at": at(until), "comment": "On leave" }),
        )
        .await
    }
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn a_delegate_sees_and_decides_the_delegators_tasks_over_http(pool: PgPool) {
    use time::Duration;
    let demo = Demo::new(pool, APP).await;
    let agus = demo.user("agus", &["APP_USER"]).await;
    let rina = demo.user("rina", &["APPROVER"]).await;
    let dewi = demo.user("dewi", &["APP_USER"]).await;
    let key = demo.request(1_000_000).await;
    demo.submit(&agus, &key).await;
    assert!(demo.inbox(&dewi).await.is_empty());

    let r = demo
        .delegate(&rina, "dewi", -Duration::hours(1), Duration::days(7))
        .await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.json);
    assert_eq!(r.json["direction"], "given");
    assert_eq!(r.json["active"], true);
    let id = r.json["id"].as_str().unwrap().to_owned();
    let listed = demo.get(&format!("{API}/delegations"), Some(&dewi)).await;
    assert_eq!(listed.json["delegations"][0]["direction"], "received");
    assert_eq!(listed.json["delegations"][0]["delegator"], "rina");

    // dewi now has rina's task, marked as such, and decides it.
    let tasks = demo.inbox(&dewi).await;
    assert_eq!(tasks.len(), 1, "{tasks:?}");
    assert_eq!(tasks[0]["on_behalf_of"], "rina");
    let task = tasks[0]["task_id"].as_str().unwrap().to_owned();
    let r = demo.decide(&dewi, &task, "approve", Some("For rina")).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.json);
    assert_eq!(r.json["instance"]["status"], "approved");
    let (actor, data): (String, Value) =
        sqlx::query_as("select actor, new_data from audit_logs where action = 'workflow_approve'")
            .fetch_one(&demo.pool)
            .await
            .unwrap();
    assert_eq!(actor, "dewi");
    assert_eq!(data["on_behalf_of"], "rina");
    let delegated: i64 = sqlx::query_scalar(
        "select count(*) from audit_logs where action = 'workflow_delegate' and actor = 'rina'",
    )
    .fetch_one(&demo.pool)
    .await
    .unwrap();
    assert_eq!(delegated, 1);

    // Negative cases.
    let bad = |r: Reply, status: StatusCode| assert_eq!(r.status, status, "{}", r.json);
    bad(
        demo.delegate(&rina, "nobody", Duration::ZERO, Duration::days(1))
            .await,
        StatusCode::BAD_REQUEST,
    );
    bad(
        demo.delegate(&rina, "rina", Duration::ZERO, Duration::days(1))
            .await,
        StatusCode::BAD_REQUEST,
    );
    bad(
        demo.delegate(&rina, "agus", Duration::days(1), Duration::days(2))
            .await,
        StatusCode::CONFLICT,
    );
    bad(
        demo.post(
            &format!("{API}/delegations"),
            &rina,
            json!({ "delegate": "agus" }),
        )
        .await,
        StatusCode::UNPROCESSABLE_ENTITY,
    );
    let no_csrf = demo
        .post_with(
            &format!("{API}/delegations"),
            &rina,
            json!({ "delegate": "agus", "starts_at": at(Duration::days(30)), "ends_at": at(Duration::days(31)) }),
            None,
        )
        .await;
    assert_eq!(no_csrf.status, StatusCode::FORBIDDEN, "{}", no_csrf.json);
    assert_eq!(
        demo.get(&format!("{API}/delegations"), None).await.status,
        StatusCode::UNAUTHORIZED
    );
    let revoke = |s: &'static str| format!("{API}/delegations/{s}/revoke");
    bad(
        demo.post(&format!("{API}/delegations/{id}/revoke"), &dewi, json!({}))
            .await,
        StatusCode::FORBIDDEN,
    );
    bad(
        demo.post(&revoke("not-a-uuid"), &rina, json!({})).await,
        StatusCode::NOT_FOUND,
    );
    bad(
        demo.post(
            &revoke("0193a000-0000-7000-8000-000000000099"),
            &rina,
            json!({}),
        )
        .await,
        StatusCode::NOT_FOUND,
    );

    // Revoked: dewi stands in for nobody any more.
    let other = demo.request(2_000_000).await;
    demo.submit(&agus, &other).await;
    let r = demo
        .post(&format!("{API}/delegations/{id}/revoke"), &rina, json!({}))
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.json);
    assert_eq!(r.json["revoked"], true);
    assert!(demo.inbox(&dewi).await.is_empty());
    assert_eq!(demo.inbox(&rina).await.len(), 1);
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn inbox_entries_carry_the_due_date(pool: PgPool) {
    let demo = Demo::new(pool, APP).await;
    let agus = demo.user("agus", &["APP_USER"]).await;
    let rina = demo.user("rina", &["APPROVER"]).await;
    let key = demo.request(1_000_000).await;
    demo.submit(&agus, &key).await;
    // The example's department approval is due in three days.
    let t = &demo.inbox(&rina).await[0];
    let due = time::OffsetDateTime::parse(
        t["due_at"].as_str().unwrap(),
        &time::format_description::well_known::Rfc3339,
    )
    .unwrap();
    let expected = time::OffsetDateTime::now_utc() + time::Duration::days(3);
    assert!((due - expected).abs() < time::Duration::minutes(1));
    assert_eq!(
        (t["overdue"].clone(), t["escalated"].clone()),
        (json!(false), json!(false))
    );
    assert!(t["on_behalf_of"].is_null());

    // Past due: overdue in the inbox before the sweep marks it.
    sqlx::query("update workflow_tasks set due_at = now() - interval '1 hour'")
        .execute(&demo.pool)
        .await
        .unwrap();
    assert_eq!(demo.inbox(&rina).await[0]["overdue"], true);
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn overdue_tasks_are_escalated_by_the_background_job(pool: PgPool) {
    let demo = Demo::new(pool, APP).await;
    let agus = demo.user("agus", &["APP_USER"]).await;
    let rina = demo.user("rina", &["APPROVER"]).await;
    let key = demo.request(1_000_000).await;
    demo.submit(&agus, &key).await;
    sqlx::query("update workflow_tasks set due_at = now() - interval '1 hour'")
        .execute(&demo.pool)
        .await
        .unwrap();
    assert_eq!(demo.inbox(&rina).await[0]["escalated"], false);

    // The job the server schedules every sweep interval, run by its worker (E11-004).
    let state = rustapex_server::AppState::new(demo.pool.clone());
    let worker =
        rustapex_server::jobs::worker(&state, &rustapex_server::jobs::JobOptions::default());
    state
        .jobs()
        .enqueue(rustapex_jobs::NewJob::new(
            rustapex_server::jobs::ESCALATE_OVERDUE,
            json!({}),
        ))
        .await
        .unwrap();
    // Also due: the approval request email of the submit (mail is not configured here).
    let mut ran = Vec::new();
    loop {
        match worker.run_once().await.unwrap() {
            rustapex_jobs::Ran::Idle => break,
            rustapex_jobs::Ran::Succeeded(j) => ran.push(j.kind),
            other => panic!("unexpected {other:?}"),
        }
    }
    ran.sort();
    assert_eq!(ran, ["mail.approval_request", "workflow.escalate_overdue"]);
    // The example's step has no escalate_to: the task is marked, still rina's.
    let t = &demo.inbox(&rina).await[0];
    assert_eq!(
        (t["overdue"].clone(), t["escalated"].clone()),
        (json!(true), json!(true))
    );
}

// --- email notifications (E11-005) -----------------------------------------------------------

impl Demo {
    async fn email(&self, username: &str, address: &str) {
        sqlx::query(
            "update platform_users set email = $2, display_name = initcap($1) where username = $1",
        )
        .bind(username)
        .bind(address)
        .execute(&self.pool)
        .await
        .unwrap();
    }

    /// Runs every due job with `mailer`, until none is left.
    async fn run_jobs(
        &self,
        mailer: Option<std::sync::Arc<rustapex_mail::MemoryMailer>>,
    ) -> Vec<rustapex_jobs::Ran> {
        let state = rustapex_server::AppState::new(self.pool.clone());
        let options = rustapex_server::jobs::JobOptions {
            mailer: mailer.map(|m| m as std::sync::Arc<dyn rustapex_mail::Mailer>),
            public_url: Some("https://apps.example.test/".to_owned()),
            ..rustapex_server::jobs::JobOptions::default()
        };
        let worker = rustapex_server::jobs::worker(&state, &options);
        let mut ran = Vec::new();
        loop {
            match worker.run_once().await.unwrap() {
                rustapex_jobs::Ran::Idle => return ran,
                other => ran.push(other),
            }
        }
    }

    async fn deliveries(&self) -> Vec<(String, String, String, String)> {
        sqlx::query_as(
            "select username, reason, status, coalesce(detail, '') from notification_deliveries
              order by created_at, username",
        )
        .fetch_all(&self.pool)
        .await
        .unwrap()
    }
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn approvers_and_their_delegates_are_emailed_once(pool: PgPool) {
    use std::sync::Arc;
    let demo = Demo::new(pool, APP).await;
    let agus = demo.user("agus", &["APP_USER"]).await;
    let rina = demo.user("rina", &["APPROVER"]).await;
    demo.user("wawan", &["APPROVER"]).await; // no email address
    demo.user("sari", &["APPROVER"]).await; // disabled below
    demo.user("dewi", &["APP_USER"]).await; // rina's delegate
    let fina = demo.user("fina", &["FINANCE"]).await;
    for (u, a) in [
        ("agus", "agus@example.test"),
        ("rina", "rina@example.test"),
        ("sari", "sari@example.test"),
        ("dewi", "dewi@example.test"),
        ("fina", "fina@example.test"),
    ] {
        demo.email(u, a).await;
    }
    sqlx::query("update platform_users set status = 'disabled' where username = 'sari'")
        .execute(&demo.pool)
        .await
        .unwrap();
    let r = demo
        .post(
            &format!("{API}/delegations"),
            &rina,
            json!({ "delegate": "dewi", "starts_at": at(-time::Duration::hours(1)), "ends_at": at(time::Duration::days(3)) }),
        )
        .await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.json);

    // Submitting creates the task and, in the same transaction, its notification job.
    let key = demo.request(75_000_000).await;
    demo.submit(&agus, &key).await;
    let queued: Vec<(String, Value)> =
        sqlx::query_as("select kind, payload from jobs where kind = 'mail.approval_request'")
            .fetch_all(&demo.pool)
            .await
            .unwrap();
    assert_eq!(queued.len(), 1);
    assert_eq!(queued[0].1["reason"], "assigned");

    // dewi's mail fails first: the job is retried and only dewi is mailed again.
    let mailer = Arc::new(rustapex_mail::MemoryMailer::new());
    mailer.fail_for("dewi@example.test");
    let ran = demo.run_jobs(Some(mailer.clone())).await;
    assert!(
        matches!(ran.as_slice(), [rustapex_jobs::Ran::Failed(_)]),
        "{ran:?}"
    );
    let to =
        |m: &rustapex_mail::MemoryMailer| m.sent().iter().map(|e| e.to.clone()).collect::<Vec<_>>();
    assert_eq!(to(&mailer), ["rina@example.test"]);
    mailer.heal("dewi@example.test");
    sqlx::query("update jobs set run_at = now() where status = 'queued'")
        .execute(&demo.pool)
        .await
        .unwrap();
    let ran = demo.run_jobs(Some(mailer.clone())).await;
    assert!(
        matches!(ran.as_slice(), [rustapex_jobs::Ran::Succeeded(_)]),
        "{ran:?}"
    );
    assert_eq!(to(&mailer), ["rina@example.test", "dewi@example.test"]);

    let sent = mailer.sent();
    let to_rina = &sent[0];
    assert_eq!(
        to_rina.subject,
        format!("[Purchase Request] Approval needed: Purchase Request Approval {key}")
    );
    assert!(to_rina.text.contains("Hello Rina,"), "{}", to_rina.text);
    assert!(to_rina.text.contains("Step:         Department approval"));
    assert!(to_rina.text.contains("Submitted by: agus"));
    assert!(
        to_rina.text.contains("Due:          "),
        "the example's step has an sla"
    );
    assert!(
        to_rina
            .text
            .contains("https://apps.example.test/apps/purchase-request/inbox")
    );
    assert!(sent[1].text.contains("as the delegate of rina"));
    let mut d = demo.deliveries().await;
    d.sort();
    assert_eq!(
        d,
        [
            (
                "dewi".into(),
                "assigned".into(),
                "sent".into(),
                String::new()
            ),
            (
                "rina".into(),
                "assigned".into(),
                "sent".into(),
                String::new()
            ),
            (
                "sari".into(),
                "assigned".into(),
                "skipped".into(),
                "no active account".into()
            ),
            (
                "wawan".into(),
                "assigned".into(),
                "skipped".into(),
                "no email address".into()
            ),
        ]
    );

    // The department approves: the finance task notifies finance.
    let task = demo.inbox(&rina).await[0]["task_id"]
        .as_str()
        .unwrap()
        .to_owned();
    demo.decide(&rina, &task, "approve", None).await;
    demo.run_jobs(Some(mailer.clone())).await;
    assert_eq!(to(&mailer).last().unwrap(), "fina@example.test");
    assert!(
        mailer
            .sent()
            .last()
            .unwrap()
            .text
            .contains("Step:         Finance review")
    );
    assert_eq!(demo.inbox(&fina).await.len(), 1);
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn no_email_when_mail_is_off_or_the_task_is_already_decided(pool: PgPool) {
    use std::sync::Arc;
    let demo = Demo::new(pool, APP).await;
    let agus = demo.user("agus", &["APP_USER"]).await;
    let rina = demo.user("rina", &["APPROVER"]).await;
    demo.email("rina", "rina@example.test").await;

    // Without email settings the job succeeds and records nothing.
    let key = demo.request(1_000_000).await;
    demo.submit(&agus, &key).await;
    let ran = demo.run_jobs(None).await;
    assert!(
        matches!(ran.as_slice(), [rustapex_jobs::Ran::Succeeded(_)]),
        "{ran:?}"
    );
    assert!(demo.deliveries().await.is_empty());

    // Decided before the job ran: nobody is asked any more.
    let other = demo.request(2_000_000).await;
    demo.submit(&agus, &other).await;
    let task = demo
        .inbox(&rina)
        .await
        .into_iter()
        .find(|t| t["key"] == other.as_str())
        .unwrap()["task_id"]
        .as_str()
        .unwrap()
        .to_owned();
    demo.decide(&rina, &task, "approve", None).await;
    let mailer = Arc::new(rustapex_mail::MemoryMailer::new());
    demo.run_jobs(Some(mailer.clone())).await;
    assert!(mailer.sent().is_empty());
    assert!(demo.deliveries().await.is_empty());
}
