//! Application jobs (E02-008, ADR-0049) on the Purchase Request demo: a scheduled job runs on
//! its slot with its own roles and stops when the version that declares it is rolled back; an
//! endpoint queues a job that runs as the caller, with their roles and row policies; a dead job
//! is queued again only with `jobs:manage`, audited.
#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use http_body_util::BodyExt;
use rustapex_auth::{NewUser, Password, SESSION_COOKIE, SessionToken, UserStore};
use rustapex_jobs::Ran;
use rustapex_server::jobs::{JobOptions, schedule_app_jobs, worker};
use rustapex_server::{AppState, StaticSecrets, router};
use serde_json::{Value, json};
use sqlx::PgPool;
use time::OffsetDateTime;
use tower::ServiceExt;

mod common;
use common::TOKEN;

const SCHEMA: &str = include_str!("../../../examples/purchase-request/schema.sql");
const APP: &str = include_str!("../../../examples/purchase-request/app.yaml");
const PASSWORD: &str = "correct-horse-battery-staple-7";
const SLUG: &str = "purchase-request";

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
    state: AppState,
    pool: PgPool,
}

/// The demo at schema 1.11 with a BATCH role; `jobs` and `endpoints` are YAML blocks (or
/// empty) put under `jobs:` and `rest_api.endpoints`.
fn app(jobs: &str, endpoints: &str) -> String {
    let mut app = APP
        .replacen("schema_version: \"1.6\"", "schema_version: \"1.11\"", 1)
        .replacen(
            "roles: [APP_USER, APPROVER, FINANCE]",
            "roles: [APP_USER, APPROVER, FINANCE, BATCH]",
            1,
        );
    // The department lists' policy is not about jobs.
    let start = app.find("  # The department lists offer only").unwrap();
    let end = app.find("# Approval workflow (E09-001").unwrap();
    app = format!("{}{}", &app[..start], &app[end..]);
    if !endpoints.is_empty() {
        app = app.replacen("  endpoints:\n", &format!("  endpoints:\n{endpoints}"), 1);
    }
    if !jobs.is_empty() {
        app = format!("{app}\njobs:\n{jobs}");
    }
    app
}

/// Every hour, as FINANCE (which row policies let through): a new draft request whose
/// description is the job's user name.
const HOURLY: &str = r"  - id: hourly_request
    description: Opens a request every hour
    schedule: { every: 3600 }
    roles: [FINANCE]
    process:
      type: write
      operation: create
      datasource: primary
      table: purchase_requests
      primary_key: id
      values:
        department: { value: IT }
        description: { username: true }
        amount: { value: 1000 }
        status: { value: DRAFT }
";

/// Queued by `close_later`: changes a request's description, once, as the caller.
const CLOSE: &str = r"  - id: close_request
    roles: [APP_USER]
    max_attempts: 1
    parameters:
      - { name: id, type: integer, required: true }
      - { name: description, type: string, required: true }
    validations:
      - { id: description_short, type: max_length, item: description, value: 20 }
    process:
      type: write
      operation: update
      datasource: primary
      table: purchase_requests
      primary_key: id
      key: id
      values:
        description: { parameter: description }
";

const CLOSE_LATER: &str = r"    - name: close_later
      version: 1
      method: post
      parameters:
        - { name: id, type: integer, required: true }
        - { name: description, type: string, required: true }
      process: { type: enqueue, job: close_request }
      authorization: { roles: [APP_USER, APPROVER] }
";

impl Demo {
    async fn new(pool: PgPool, first: &str) -> Self {
        sqlx::raw_sql(SCHEMA).execute(&pool).await.unwrap();
        let db: String = sqlx::query_scalar("select current_database()::text")
            .fetch_one(&pool)
            .await
            .unwrap();
        let base = std::env::var("DATABASE_URL").unwrap();
        let url = format!("{}/{db}", base.rsplit_once('/').unwrap().0);
        let secrets = StaticSecrets::new([("RUSTAPEX_DB_PRIMARY", url)]);
        let state = AppState::with_secrets(common::seeded(pool.clone()).await, Arc::new(secrets));
        let demo = Self {
            router: router(state.clone()),
            state,
            pool,
        };
        let req = Request::post("/api/v1/applications")
            .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
            .header(header::CONTENT_TYPE, "application/yaml")
            .body(Body::from(first.to_owned()))
            .unwrap();
        let created = demo.send(req).await;
        assert_eq!(created.status, StatusCode::CREATED, "{}", created.json);
        demo.publish().await;
        demo
    }

    async fn send(&self, req: Request<Body>) -> Reply {
        let res = self.router.clone().oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        Reply { status, json }
    }

    async fn api(&self, method: Method, uri: &str, token: &str, body: Option<Value>) -> Reply {
        let mut req = Request::builder()
            .method(method)
            .uri(uri)
            .header(header::AUTHORIZATION, format!("Bearer {token}"));
        let body = match body {
            Some(b) => {
                req = req.header(header::CONTENT_TYPE, "application/json");
                Body::from(b.to_string())
            }
            None => Body::empty(),
        };
        self.send(req.body(body).unwrap()).await
    }

    async fn publish(&self) {
        let r = self
            .api(
                Method::POST,
                &format!("/api/v1/applications/{SLUG}/publish"),
                TOKEN,
                None,
            )
            .await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.json);
    }

    /// Saves `yaml` as the draft and publishes it.
    async fn republish(&self, yaml: &str) {
        let req = Request::put(format!("/api/v1/applications/{SLUG}/draft"))
            .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
            .header(header::CONTENT_TYPE, "application/yaml")
            .body(Body::from(yaml.to_owned()))
            .unwrap();
        let saved = self.send(req).await;
        assert!(saved.status.is_success(), "{}", saved.json);
        self.publish().await;
    }

    async fn user(&self, username: &str, roles: &[&str], departments: &[&str]) -> Session {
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
        common::set_departments(&self.pool, username, departments).await;
        for role in roles {
            self.grant(username, role).await;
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

    async fn grant(&self, username: &str, role: &str) {
        let r = self
            .api(
                Method::PUT,
                &format!("/api/v1/applications/{SLUG}/roles/{role}/users/{username}"),
                TOKEN,
                None,
            )
            .await;
        assert!(r.status.is_success(), "{}", r.json);
    }

    async fn rest(&self, uri: &str, s: &Session, body: Value) -> Reply {
        let req = Request::post(format!("/api/v1/rest/{SLUG}{uri}"))
            .header(
                header::COOKIE,
                format!("{SESSION_COOKIE}={}", s.token.expose()),
            )
            .header("x-csrf-token", &s.csrf)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        self.send(req).await
    }

    /// Runs every due job until none is left.
    async fn run_jobs(&self) -> Vec<Ran> {
        let w = worker(
            &self.state,
            &JobOptions {
                sweep_every: std::time::Duration::ZERO,
                app_jobs_every: std::time::Duration::ZERO,
                ..JobOptions::default()
            },
        );
        let mut ran = Vec::new();
        loop {
            match w.run_once().await.unwrap() {
                Ran::Idle => return ran,
                other => ran.push(other),
            }
        }
    }

    /// Makes every queued application job due now.
    async fn due_now(&self) {
        sqlx::query("update jobs set run_at = now() where kind = 'app.job' and status = 'queued'")
            .execute(&self.pool)
            .await
            .unwrap();
    }

    async fn scalar(&self, sql: &'static str) -> i64 {
        sqlx::query_scalar(sql).fetch_one(&self.pool).await.unwrap()
    }

    async fn insert(&self, department: &str) -> i64 {
        sqlx::query_scalar(
            "insert into purchase_requests (department, description, amount)
             values ($1, 'Open', 1000000) returning id",
        )
        .bind(department)
        .fetch_one(&self.pool)
        .await
        .unwrap()
    }

    async fn job(&self, id: &str) -> Value {
        let r = self
            .api(Method::GET, &format!("/api/v1/jobs/{id}"), TOKEN, None)
            .await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.json);
        r.json["job"].clone()
    }
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn a_scheduled_job_runs_on_its_slot_and_stops_when_rolled_back(pool: PgPool) {
    // Revision 1 has no job; revision 2 declares the hourly one.
    let demo = Demo::new(pool, &app("", "")).await;
    assert_eq!(
        schedule_app_jobs(&demo.state, OffsetDateTime::now_utc())
            .await
            .unwrap(),
        0
    );
    demo.republish(&app(HOURLY, "")).await;

    let now = OffsetDateTime::now_utc();
    assert_eq!(schedule_app_jobs(&demo.state, now).await.unwrap(), 1);
    // Every replica ticks; the slot is queued once.
    assert_eq!(schedule_app_jobs(&demo.state, now).await.unwrap(), 0);
    let (run_at, application): (OffsetDateTime, Option<uuid::Uuid>) =
        sqlx::query_as("select run_at, application_id from jobs where kind = 'app.job'")
            .fetch_one(&demo.pool)
            .await
            .unwrap();
    assert!(run_at > now, "the next slot, not the current one");
    assert_eq!(run_at.unix_timestamp() % 3600, 0);
    assert!(application.is_some());
    // Not due yet.
    assert!(demo.run_jobs().await.is_empty());

    demo.due_now().await;
    let ran = demo.run_jobs().await;
    assert!(matches!(ran.as_slice(), [Ran::Succeeded(_)]), "{ran:?}");
    assert_eq!(
        demo.scalar(
            "select count(*) from purchase_requests where description = 'job:hourly_request'"
        )
        .await,
        1
    );
    assert_eq!(
        demo.scalar("select count(*) from audit_logs where action = 'create' and actor = 'job:hourly_request' and correlation_id like 'job:%'")
            .await,
        1
    );

    // The next slot is queued, then the version is rolled back to revision 1.
    let later = OffsetDateTime::now_utc() + time::Duration::hours(2);
    assert_eq!(schedule_app_jobs(&demo.state, later).await.unwrap(), 1);
    let rolled = demo
        .api(
            Method::POST,
            &format!("/api/v1/applications/{SLUG}/rollback"),
            TOKEN,
            Some(json!({ "revision": 1 })),
        )
        .await;
    assert_eq!(rolled.status, StatusCode::OK, "{}", rolled.json);
    // Nothing more is scheduled, and the queued slot runs nothing.
    let much_later = OffsetDateTime::now_utc() + time::Duration::hours(5);
    assert_eq!(schedule_app_jobs(&demo.state, much_later).await.unwrap(), 0);
    demo.due_now().await;
    let ran = demo.run_jobs().await;
    assert!(matches!(ran.as_slice(), [Ran::Succeeded(_)]), "{ran:?}");
    assert_eq!(
        demo.scalar(
            "select count(*) from purchase_requests where description = 'job:hourly_request'"
        )
        .await,
        1,
        "the rolled-back job wrote nothing"
    );
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn a_scheduled_job_holds_only_its_roles(pool: PgPool) {
    // As APP_USER, with no department attribute, the job may write no request of any
    // department: the row policy refuses it, and the single attempt ends dead.
    let job = HOURLY.replace("roles: [FINANCE]", "roles: [APP_USER]");
    let demo = Demo::new(pool, &app(&job, "")).await;
    let later = OffsetDateTime::now_utc();
    assert_eq!(schedule_app_jobs(&demo.state, later).await.unwrap(), 1);
    demo.due_now().await;
    let ran = demo.run_jobs().await;
    let [Ran::Failed(job)] = ran.as_slice() else {
        panic!("{ran:?}")
    };
    assert_eq!(job.status, rustapex_jobs::JobStatus::Dead);
    assert_eq!(
        demo.scalar("select count(*) from purchase_requests where description like 'job:%'")
            .await,
        0
    );
    assert_eq!(
        demo.scalar("select count(*) from audit_logs where action = 'job_dead'")
            .await,
        1
    );
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn an_endpoint_queues_a_job_that_runs_as_the_caller(pool: PgPool) {
    let demo = Demo::new(pool, &app(CLOSE, CLOSE_LATER)).await;
    let andi = demo.user("andi", &["APP_USER"], &["IT"]).await;
    let own = demo.insert("IT").await;
    let other = demo.insert("HR").await;

    // The job's validations run before anything is queued.
    let invalid = demo
        .rest(
            "/v1/close_later",
            &andi,
            json!({ "id": own, "description": "far too long for the job's limit" }),
        )
        .await;
    assert_eq!(
        invalid.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        invalid.json
    );
    assert_eq!(
        demo.scalar("select count(*) from jobs where kind = 'app.job'")
            .await,
        0
    );

    let queued = demo
        .rest(
            "/v1/close_later",
            &andi,
            json!({ "id": own, "description": "Closed" }),
        )
        .await;
    assert_eq!(queued.status, StatusCode::ACCEPTED, "{}", queued.json);
    assert_eq!(queued.json["job"], "close_request");
    assert_eq!(queued.json["status"], "queued");
    let job_id = queued.json["job_id"].as_str().unwrap().to_owned();
    assert_eq!(
        demo.scalar(
            "select count(*) from audit_logs where action = 'job_enqueued' and actor = 'andi'"
        )
        .await,
        1
    );
    let ran = demo.run_jobs().await;
    assert!(matches!(ran.as_slice(), [Ran::Succeeded(_)]), "{ran:?}");
    let description: String =
        sqlx::query_scalar("select description from purchase_requests where id = $1")
            .bind(own)
            .fetch_one(&demo.pool)
            .await
            .unwrap();
    assert_eq!(description, "Closed");
    assert_eq!(
        demo.scalar("select count(*) from audit_logs where action = 'update' and actor = 'andi' and actor_id is not null")
            .await,
        1
    );
    assert_eq!(demo.job(&job_id).await["status"], "succeeded");

    // A record outside andi's rows: queued, but the run cannot reach it and ends dead.
    let outside = demo
        .rest(
            "/v1/close_later",
            &andi,
            json!({ "id": other, "description": "Closed" }),
        )
        .await;
    assert_eq!(outside.status, StatusCode::ACCEPTED, "{}", outside.json);
    let dead_id = outside.json["job_id"].as_str().unwrap().to_owned();
    demo.run_jobs().await;
    let dead = demo.job(&dead_id).await;
    assert_eq!(dead["status"], "dead", "{dead}");
    let description: String =
        sqlx::query_scalar("select description from purchase_requests where id = $1")
            .bind(other)
            .fetch_one(&demo.pool)
            .await
            .unwrap();
    assert_eq!(description, "Open");

    // The endpoint lets approvers call it, but the job runs only for its own roles.
    let budi = demo.user("budi", &["APPROVER"], &[]).await;
    let refused = demo
        .rest(
            "/v1/close_later",
            &budi,
            json!({ "id": own, "description": "Approved" }),
        )
        .await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.json);

    // A caller who loses the job's role before it runs: the run is refused.
    let queued = demo
        .rest(
            "/v1/close_later",
            &andi,
            json!({ "id": own, "description": "Again" }),
        )
        .await;
    assert_eq!(queued.status, StatusCode::ACCEPTED, "{}", queued.json);
    let revoked = demo
        .api(
            Method::DELETE,
            &format!("/api/v1/applications/{SLUG}/roles/APP_USER/users/andi"),
            TOKEN,
            None,
        )
        .await;
    assert!(revoked.status.is_success(), "{}", revoked.json);
    demo.run_jobs().await;
    let job = demo.job(queued.json["job_id"].as_str().unwrap()).await;
    assert_eq!(job["status"], "dead");
    assert!(
        job["last_error"]
            .as_str()
            .unwrap()
            .contains("no longer holds"),
        "{job}"
    );
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn a_dead_job_is_queued_again_only_with_jobs_manage(pool: PgPool) {
    let demo = Demo::new(pool, &app(CLOSE, CLOSE_LATER)).await;
    let andi = demo.user("andi", &["APP_USER"], &["IT"]).await;
    let other = demo.insert("HR").await;
    let queued = demo
        .rest(
            "/v1/close_later",
            &andi,
            json!({ "id": other, "description": "Closed" }),
        )
        .await;
    assert_eq!(queued.status, StatusCode::ACCEPTED, "{}", queued.json);
    let id = queued.json["job_id"].as_str().unwrap().to_owned();
    demo.run_jobs().await;

    // The application's dead jobs, by slug.
    let listed = demo
        .api(
            Method::GET,
            &format!("/api/v1/jobs?status=dead&application={SLUG}"),
            TOKEN,
            None,
        )
        .await;
    assert_eq!(listed.status, StatusCode::OK, "{}", listed.json);
    let ids: Vec<&str> = listed.json["jobs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|j| j["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, [id.as_str()]);
    let unknown = demo
        .api(Method::GET, "/api/v1/jobs?application=nope", TOKEN, None)
        .await;
    assert_eq!(unknown.status, StatusCode::NOT_FOUND, "{}", unknown.json);

    // A developer (apps:write, no jobs:manage) and a token without the scope are refused.
    let dev = common::new_token();
    common::seed_user(
        &demo.pool,
        "dewi",
        &["DEVELOPER"],
        Some((&dev, &["apps:read", "apps:write"])),
    )
    .await;
    let uri = format!("/api/v1/jobs/{id}/requeue");
    let r = demo.api(Method::POST, &uri, &dev, None).await;
    assert_eq!(r.status, StatusCode::FORBIDDEN, "{}", r.json);
    let r = demo.api(Method::POST, &uri, TOKEN, None).await;
    assert_eq!(
        r.status,
        StatusCode::FORBIDDEN,
        "the admin token lacks the scope: {}",
        r.json
    );
    assert_eq!(demo.job(&id).await["status"], "dead");

    let manager = common::new_token();
    let admin_id: uuid::Uuid =
        sqlx::query_scalar("select id from platform_users where username = $1")
            .bind(common::ADMIN_USER)
            .fetch_one(&demo.pool)
            .await
            .unwrap();
    common::add_token(
        &demo.pool,
        admin_id,
        &manager,
        &["apps:read", "apps:write", "jobs:manage"],
        None,
    )
    .await;
    let r = demo
        .api(
            Method::POST,
            &uri,
            &manager,
            Some(json!({ "max_attempts": 0 })),
        )
        .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.json);
    let r = demo
        .api(
            Method::POST,
            &uri,
            &manager,
            Some(json!({ "max_attempts": 2 })),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.json);
    assert_eq!(r.json["job"]["status"], "queued");
    assert_eq!(r.json["job"]["max_attempts"], 2);
    // Only a dead job is queued again.
    let again = demo.api(Method::POST, &uri, &manager, None).await;
    assert_eq!(again.status, StatusCode::CONFLICT, "{}", again.json);
    let missing = demo
        .api(
            Method::POST,
            &format!("/api/v1/jobs/{}/requeue", uuid::Uuid::nil()),
            &manager,
            None,
        )
        .await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND, "{}", missing.json);
    assert_eq!(
        demo.scalar("select count(*) from audit_logs where action = 'job_requeued' and actor = 'platform-admin' and application_id is not null")
            .await,
        1
    );
    let detail = demo
        .api(Method::GET, &format!("/api/v1/jobs/{id}"), TOKEN, None)
        .await;
    let events: Vec<&str> = detail.json["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["event"].as_str().unwrap())
        .collect();
    assert_eq!(events, ["enqueued", "started", "dead", "requeued"]);
}
