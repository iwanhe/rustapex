//! Outgoing webhooks (E11-003): administration over the API, signed delivery of workflow
//! events from the Purchase Request demo to a local receiver, retries, and destinations the
//! outbound policy refuses.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::Body;
use axum::http::{HeaderMap, Method, Request, StatusCode, header};
use http_body_util::BodyExt;
use rustapex_auth::{NewUser, Password, SESSION_COOKIE, SessionToken, UserStore};
use rustapex_outbound::OutboundPolicy;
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
const HOOKS: &str = "/api/v1/applications/purchase-request/webhooks";

struct Reply {
    status: StatusCode,
    json: Value,
}

struct Session {
    token: SessionToken,
    csrf: String,
}

/// What the receiver saw: headers and the raw body.
type Received = Arc<Mutex<Vec<(HeaderMap, Vec<u8>)>>>;

struct Receiver {
    url: String,
    received: Received,
    status: Arc<AtomicU16>,
}

impl Receiver {
    async fn start() -> Self {
        let received: Received = Arc::default();
        let status = Arc::new(AtomicU16::new(204));
        let (r, s) = (received.clone(), status.clone());
        let app = Router::new().route(
            "/hook",
            axum::routing::post(move |headers: HeaderMap, body: axum::body::Bytes| {
                let (r, s) = (r.clone(), s.clone());
                async move {
                    r.lock().unwrap().push((headers, body.to_vec()));
                    StatusCode::from_u16(s.load(Ordering::SeqCst)).unwrap()
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        Self {
            url: format!("http://127.0.0.1:{port}/hook"),
            received,
            status,
        }
    }

    fn requests(&self) -> Vec<(HeaderMap, Vec<u8>)> {
        self.received.lock().unwrap().clone()
    }
}

/// The policy the tests run with: the local receiver is a listed private host.
fn local_policy() -> OutboundPolicy {
    OutboundPolicy::new([""; 0], ["127.0.0.1"]).unwrap()
}

struct Demo {
    router: Router,
    pool: PgPool,
}

impl Demo {
    async fn new(pool: PgPool) -> Self {
        sqlx::raw_sql(SCHEMA).execute(&pool).await.unwrap();
        let db: String = sqlx::query_scalar("select current_database()::text")
            .fetch_one(&pool)
            .await
            .unwrap();
        let base = std::env::var("DATABASE_URL").unwrap();
        let url = format!("{}/{db}", base.rsplit_once('/').unwrap().0);
        let secrets = StaticSecrets::new([("RUSTAPEX_DB_PRIMARY", url)]);
        let state = AppState::builder(common::seeded(pool.clone()).await)
            .secrets(Arc::new(secrets))
            .outbound(local_policy())
            .build();
        let demo = Self {
            router: router(state),
            pool,
        };
        let req = Request::post("/api/v1/applications")
            .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
            .header(header::CONTENT_TYPE, "application/yaml")
            .body(Body::from(APP.to_owned()))
            .unwrap();
        assert_eq!(demo.send(req).await.status, StatusCode::CREATED);
        let req = Request::post("/api/v1/applications/purchase-request/publish")
            .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
            .body(Body::empty())
            .unwrap();
        assert_eq!(demo.send(req).await.status, StatusCode::OK);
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

    /// A platform API call with `token` (none: anonymous).
    async fn api(&self, method: Method, uri: &str, token: Option<&str>, body: Value) -> Reply {
        let mut req = Request::builder().method(method).uri(uri);
        if let Some(t) = token {
            req = req.header(header::AUTHORIZATION, format!("Bearer {t}"));
        }
        let body = if body.is_null() {
            Body::empty()
        } else {
            req = req.header(header::CONTENT_TYPE, "application/json");
            Body::from(body.to_string())
        };
        self.send(req.body(body).unwrap()).await
    }

    async fn register(&self, url: &str, events: &[&str], enabled: bool) -> (String, String) {
        let r = self
            .api(
                Method::POST,
                HOOKS,
                Some(TOKEN),
                json!({ "url": url, "events": events, "enabled": enabled }),
            )
            .await;
        assert_eq!(r.status, StatusCode::CREATED, "{}", r.json);
        (
            r.json["webhook"]["id"].as_str().unwrap().to_owned(),
            r.json["secret"].as_str().unwrap().to_owned(),
        )
    }

    async fn deliveries(&self, id: &str) -> Vec<Value> {
        let r = self
            .api(
                Method::GET,
                &format!("{HOOKS}/{id}/deliveries"),
                Some(TOKEN),
                Value::Null,
            )
            .await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.json);
        r.json["deliveries"].as_array().unwrap().clone()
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
            let r = self
                .api(
                    Method::PUT,
                    &format!("/api/v1/applications/purchase-request/roles/{role}/users/{username}"),
                    Some(TOKEN),
                    Value::Null,
                )
                .await;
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

    async fn post(&self, uri: &str, s: &Session, body: Value) -> Reply {
        let req = Request::post(uri)
            .header(header::CONTENT_TYPE, "application/json")
            .header(
                header::COOKIE,
                format!("{SESSION_COOKIE}={}", s.token.expose()),
            )
            .header("x-csrf-token", &s.csrf)
            .body(Body::from(body.to_string()))
            .unwrap();
        self.send(req).await
    }

    async fn request(&self, amount: i64) -> String {
        let id: i64 = sqlx::query_scalar(
            "insert into purchase_requests (department, description, amount)
             values ('IT', 'Confidential laptops', $1) returning id",
        )
        .bind(amount)
        .fetch_one(&self.pool)
        .await
        .unwrap();
        id.to_string()
    }

    async fn submit(&self, s: &Session, key: &str) {
        let r = self
            .post(
                &format!("{API}/workflows/purchase_approval/submit"),
                s,
                json!({ "key": key }),
            )
            .await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.json);
    }

    async fn approve_first(&self, s: &Session) {
        let req = Request::get(format!("{API}/inbox"))
            .header(
                header::COOKIE,
                format!("{SESSION_COOKIE}={}", s.token.expose()),
            )
            .body(Body::empty())
            .unwrap();
        let inbox = self.send(req).await;
        let task = inbox.json["tasks"][0]["task_id"]
            .as_str()
            .unwrap()
            .to_owned();
        let r = self
            .post(
                &format!("{API}/tasks/{task}/decision"),
                s,
                json!({ "decision": "approve", "comment": "ok" }),
            )
            .await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.json);
    }

    async fn queued(&self, kind: &str) -> i64 {
        sqlx::query_scalar("select count(*) from jobs where kind = $1")
            .bind(kind)
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }

    /// Runs every due job with `policy`, until none is left.
    async fn run_jobs(&self, policy: OutboundPolicy) -> Vec<rustapex_jobs::Ran> {
        let state = AppState::builder(self.pool.clone())
            .outbound(policy)
            .build();
        let worker =
            rustapex_server::jobs::worker(&state, &rustapex_server::jobs::JobOptions::default());
        let mut ran = Vec::new();
        loop {
            match worker.run_once().await.unwrap() {
                rustapex_jobs::Ran::Idle => return ran,
                other => ran.push(other),
            }
        }
    }
}

fn header<'a>(h: &'a HeaderMap, name: &str) -> &'a str {
    h.get(name).unwrap().to_str().unwrap()
}

/// Checks the Standard Webhooks headers and signature; returns the parsed body.
fn verified(request: &(HeaderMap, Vec<u8>), secret: &str) -> Value {
    let (h, body) = request;
    assert_eq!(header(h, "content-type"), "application/json");
    assert!(header(h, "user-agent").starts_with("RustAPEX-Webhooks/"));
    let id = header(h, "webhook-id");
    let ts: i64 = header(h, "webhook-timestamp").parse().unwrap();
    assert!((time::OffsetDateTime::now_utc().unix_timestamp() - ts).abs() < 60);
    assert!(
        rustapex_webhooks::verify(secret, id, ts, body, header(h, "webhook-signature")),
        "the signature must verify with the webhook's secret"
    );
    serde_json::from_slice(body).unwrap()
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn workflow_events_reach_subscribed_webhooks_signed(pool: PgPool) {
    let demo = Demo::new(pool).await;
    let receiver = Receiver::start().await;
    let (hook, secret) = demo
        .register(
            &receiver.url,
            &["workflow.submitted", "workflow.approved"],
            true,
        )
        .await;
    let (rejections, _) = demo
        .register(&receiver.url, &["workflow.rejected"], true)
        .await;
    let (disabled, _) = demo
        .register(&receiver.url, &["workflow.submitted"], false)
        .await;
    let agus = demo.user("agus", &["APP_USER"]).await;
    let rina = demo.user("rina", &["APPROVER"]).await;
    let key = demo.request(1_000_000).await;

    demo.submit(&agus, &key).await;
    assert_eq!(demo.queued(rustapex_webhooks::EVENT_JOB).await, 1);
    demo.run_jobs(local_policy()).await;
    let got = receiver.requests();
    assert_eq!(got.len(), 1, "only the enabled subscriber is called");
    let submitted = verified(&got[0], &secret);
    assert_eq!(submitted["type"], "workflow.submitted");
    let data = &submitted["data"];
    assert_eq!(data["application"], "purchase-request");
    assert_eq!(data["workflow"], "purchase_approval");
    assert_eq!(data["key"], key);
    assert_eq!(data["status"], "running");
    assert_eq!(data["actor"], "agus");
    let text = String::from_utf8(got[0].1.clone()).unwrap();
    assert!(
        !text.contains("Confidential") && !text.contains("1000000"),
        "payloads never carry the record's data: {text}"
    );

    demo.approve_first(&rina).await;
    demo.run_jobs(local_policy()).await;
    let got = receiver.requests();
    assert_eq!(got.len(), 2);
    let approved = verified(&got[1], &secret);
    assert_eq!(approved["type"], "workflow.approved");
    assert_eq!(approved["data"]["status"], "approved");
    assert_eq!(approved["data"]["actor"], "rina");
    assert_eq!(approved["data"]["comment"], "ok");
    assert_ne!(
        header(&got[0].0, "webhook-id"),
        header(&got[1].0, "webhook-id")
    );

    let delivered = demo.deliveries(&hook).await;
    assert_eq!(delivered.len(), 2);
    assert!(
        delivered
            .iter()
            .all(|d| d["status"] == "delivered" && d["attempts"] == 1)
    );
    assert!(demo.deliveries(&rejections).await.is_empty());
    assert!(demo.deliveries(&disabled).await.is_empty());

    // Running the jobs again sends nothing twice.
    demo.run_jobs(local_policy()).await;
    assert_eq!(receiver.requests().len(), 2);

    // Above Rp 50,000,000 the department approval moves the request on to finance: the event
    // is an approval of a step, and the request is still running.
    let large = demo.request(75_000_000).await;
    demo.submit(&agus, &large).await;
    demo.approve_first(&rina).await;
    demo.run_jobs(local_policy()).await;
    let got = receiver.requests();
    assert_eq!(got.len(), 4);
    let step = verified(&got[3], &secret);
    assert_eq!(step["type"], "workflow.approved");
    assert_eq!(step["data"]["key"], large);
    assert_eq!(step["data"]["status"], "running");
    assert!(step["data"]["to_step"].is_string(), "{step}");
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn no_job_is_queued_without_an_enabled_subscriber(pool: PgPool) {
    let demo = Demo::new(pool).await;
    let receiver = Receiver::start().await;
    let agus = demo.user("agus", &["APP_USER"]).await;
    let first = demo.request(1_000_000).await;
    demo.submit(&agus, &first).await;
    let (hook, _) = demo
        .register(&receiver.url, &["workflow.rejected"], true)
        .await;
    let second = demo.request(2_000_000).await;
    demo.submit(&agus, &second).await;
    let r = demo
        .api(
            Method::PATCH,
            &format!("{HOOKS}/{hook}"),
            Some(TOKEN),
            json!({ "events": ["workflow.submitted"], "enabled": false }),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.json);
    let third = demo.request(3_000_000).await;
    demo.submit(&agus, &third).await;
    assert_eq!(
        demo.queued(rustapex_webhooks::EVENT_JOB).await,
        0,
        "no webhooks, unsubscribed, or disabled: nothing is queued"
    );
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn failed_deliveries_retry_and_refused_destinations_stop(pool: PgPool) {
    let demo = Demo::new(pool).await;
    let receiver = Receiver::start().await;
    receiver.status.store(500, Ordering::SeqCst);
    let (hook, secret) = demo
        .register(&receiver.url, &["workflow.submitted"], true)
        .await;

    let ping = demo
        .api(
            Method::POST,
            &format!("{HOOKS}/{hook}/ping"),
            Some(TOKEN),
            Value::Null,
        )
        .await;
    assert_eq!(ping.status, StatusCode::ACCEPTED, "{}", ping.json);
    demo.run_jobs(local_policy()).await;
    let got = receiver.requests();
    assert_eq!(got.len(), 1);
    assert_eq!(verified(&got[0], &secret)["type"], "ping");
    let d = &demo.deliveries(&hook).await[0];
    assert_eq!(d["status"], "failed");
    assert_eq!(d["response_status"], 500);
    assert_eq!(d["last_error"], "HTTP 500");
    let (status, attempts): (String, i32) =
        sqlx::query_as("select status, attempts from jobs where kind = $1")
            .bind(rustapex_webhooks::DELIVER_JOB)
            .fetch_one(&demo.pool)
            .await
            .unwrap();
    assert_eq!(
        (status.as_str(), attempts),
        ("queued", 1),
        "the job retries later"
    );

    // The retry is due, but the server now runs with the default policy, which refuses the
    // local address: the attempt is recorded and the job ends without further retries.
    sqlx::query("update jobs set run_at = now()")
        .execute(&demo.pool)
        .await
        .unwrap();
    receiver.status.store(204, Ordering::SeqCst);
    demo.run_jobs(OutboundPolicy::default()).await;
    assert_eq!(receiver.requests().len(), 1, "nothing reached the receiver");
    let d = &demo.deliveries(&hook).await[0];
    assert_eq!(d["status"], "failed");
    assert_eq!(d["attempts"], 2);
    assert!(
        d["last_error"].as_str().unwrap().starts_with("blocked:"),
        "{d}"
    );
    let status: String = sqlx::query_scalar("select status from jobs where kind = $1")
        .bind(rustapex_webhooks::DELIVER_JOB)
        .fetch_one(&demo.pool)
        .await
        .unwrap();
    assert_eq!(status, "succeeded");
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn only_webhook_managers_administer_webhooks(pool: PgPool) {
    let demo = Demo::new(pool.clone()).await;
    let dev = common::new_token();
    let auditor = common::new_token();
    let scopes = ["apps:read", "apps:write", "roles:manage", "webhooks:manage"];
    common::seed_user(&pool, "dev", &["DEVELOPER"], Some((&dev, &scopes))).await;
    common::seed_user(&pool, "auditor", &["AUDITOR"], Some((&auditor, &scopes))).await;
    let narrow = common::new_token();
    let admin_id: uuid::Uuid =
        sqlx::query_scalar("select id from platform_users where username = $1")
            .bind(common::ADMIN_USER)
            .fetch_one(&pool)
            .await
            .unwrap();
    common::add_token(&pool, admin_id, &narrow, &["apps:read", "apps:write"], None).await;
    let body = json!({ "url": "https://hooks.example.com/rx", "events": ["workflow.approved"] });

    assert_eq!(
        demo.api(Method::GET, HOOKS, None, Value::Null).await.status,
        StatusCode::UNAUTHORIZED
    );
    for token in [&dev, &auditor, &narrow] {
        let r = demo.api(Method::GET, HOOKS, Some(token), Value::Null).await;
        assert_eq!(r.status, StatusCode::FORBIDDEN, "{}", r.json);
        let r = demo
            .api(Method::POST, HOOKS, Some(token), body.clone())
            .await;
        assert_eq!(r.status, StatusCode::FORBIDDEN, "{}", r.json);
    }
    let r = demo.api(Method::POST, HOOKS, Some(TOKEN), body).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.json);
    let id = r.json["webhook"]["id"].as_str().unwrap().to_owned();
    let secret = r.json["secret"].as_str().unwrap().to_owned();
    for token in [&dev, &auditor, &narrow] {
        for (method, uri) in [
            (Method::GET, format!("{HOOKS}/{id}")),
            (Method::PATCH, format!("{HOOKS}/{id}")),
            (Method::DELETE, format!("{HOOKS}/{id}")),
            (Method::POST, format!("{HOOKS}/{id}/rotate-secret")),
            (Method::POST, format!("{HOOKS}/{id}/ping")),
            (Method::GET, format!("{HOOKS}/{id}/deliveries")),
        ] {
            let payload = if method == Method::PATCH {
                json!({ "enabled": false })
            } else {
                Value::Null
            };
            let r = demo.api(method.clone(), &uri, Some(token), payload).await;
            assert!(
                r.status == StatusCode::FORBIDDEN,
                "{method} {uri}: {} {}",
                r.status,
                r.json
            );
        }
    }

    let listed = demo.api(Method::GET, HOOKS, Some(TOKEN), Value::Null).await;
    assert_eq!(listed.status, StatusCode::OK);
    assert_eq!(listed.json["webhooks"].as_array().unwrap().len(), 1);
    assert!(listed.json["events"].as_array().unwrap().len() == 6);
    assert!(
        !listed.json.to_string().contains(&secret),
        "the secret is shown only when created"
    );
    let rotated = demo
        .api(
            Method::POST,
            &format!("{HOOKS}/{id}/rotate-secret"),
            Some(TOKEN),
            Value::Null,
        )
        .await;
    assert_eq!(rotated.status, StatusCode::OK);
    assert_ne!(rotated.json["secret"], secret);

    // Unsafe destinations and unknown events are refused when registered or changed.
    for url in [
        "https://169.254.169.254/latest/meta-data/",
        "https://10.1.2.3/hook",
        "http://hooks.example.com/rx",
        "https://[::1]/hook",
    ] {
        let r = demo
            .api(
                Method::POST,
                HOOKS,
                Some(TOKEN),
                json!({ "url": url, "events": ["workflow.approved"] }),
            )
            .await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{url}: {}", r.json);
    }
    let r = demo
        .api(
            Method::PATCH,
            &format!("{HOOKS}/{id}"),
            Some(TOKEN),
            json!({ "url": "https://192.168.0.10/" }),
        )
        .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.json);
    let r = demo
        .api(
            Method::POST,
            HOOKS,
            Some(TOKEN),
            json!({ "url": "https://hooks.example.com/rx", "events": ["record.deleted"] }),
        )
        .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.json);

    // Unknown applications and webhooks are 404.
    for uri in [
        "/api/v1/applications/nope/webhooks".to_owned(),
        format!("{HOOKS}/not-a-uuid"),
        format!("{HOOKS}/{}", uuid::Uuid::now_v7()),
    ] {
        let r = demo.api(Method::GET, &uri, Some(TOKEN), Value::Null).await;
        assert_eq!(r.status, StatusCode::NOT_FOUND, "{uri}: {}", r.json);
    }

    let r = demo
        .api(
            Method::DELETE,
            &format!("{HOOKS}/{id}"),
            Some(TOKEN),
            Value::Null,
        )
        .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    let actions: Vec<String> = sqlx::query_scalar(
        "select action from audit_logs where object_type = 'webhook' order by created_at, id",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        actions,
        [
            "webhook_created",
            "webhook_secret_rotated",
            "webhook_deleted"
        ]
    );
    let actor: String =
        sqlx::query_scalar("select actor from audit_logs where object_type = 'webhook' limit 1")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(actor, common::ADMIN_USER);
}

/// Moves every waiting delivery and due job `seconds` into the past, as if that time passed.
async fn let_time_pass(pool: &PgPool, seconds: i32) {
    sqlx::query(
        "update webhook_deliveries
            set deferred_until = deferred_until - make_interval(secs => $1)
          where deferred_until is not null",
    )
    .bind(seconds)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "update jobs set run_at = run_at - make_interval(secs => $1) where status = 'queued'",
    )
    .bind(seconds)
    .execute(pool)
    .await
    .unwrap();
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn a_burst_over_the_rate_limit_is_delivered_later_not_dropped(pool: PgPool) {
    let demo = Demo::new(pool).await;
    let receiver = Receiver::start().await;
    for bad in [json!(0), json!(601), json!("fast")] {
        let r = demo
            .api(
                Method::POST,
                HOOKS,
                Some(TOKEN),
                json!({ "url": receiver.url, "events": ["workflow.submitted"],
                        "rate_limit_per_minute": bad }),
            )
            .await;
        assert!(r.status.is_client_error(), "{bad}: {}", r.status);
    }
    let (hook, secret) = demo
        .register(&receiver.url, &["workflow.submitted"], true)
        .await;
    let r = demo
        .api(
            Method::PATCH,
            &format!("{HOOKS}/{hook}"),
            Some(TOKEN),
            json!({ "rate_limit_per_minute": 1 }),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.json);
    assert_eq!(r.json["webhook"]["rate_limit_per_minute"], 1);

    let agus = demo.user("agus", &["APP_USER"]).await;
    let mut keys = Vec::new();
    for amount in [1_000_000, 2_000_000, 3_000_000] {
        let key = demo.request(amount).await;
        demo.submit(&agus, &key).await;
        keys.push(key);
    }
    let ran = demo.run_jobs(local_policy()).await;
    let deferred = ran
        .iter()
        .filter(|r| matches!(r, rustapex_jobs::Ran::Deferred(_)))
        .count();
    assert_eq!(deferred, 2, "{ran:?}");
    assert_eq!(receiver.requests().len(), 1, "one request per minute");
    let waiting: Vec<Value> = demo
        .deliveries(&hook)
        .await
        .into_iter()
        .filter(|d| d["status"] == "pending")
        .collect();
    assert_eq!(waiting.len(), 2);
    assert!(
        waiting
            .iter()
            .all(|d| d["attempts"] == 0 && d["deferred_until"].is_string()),
        "{waiting:?}"
    );
    let jobs: Vec<(String, i32)> =
        sqlx::query_as("select status, attempts from jobs where kind = $1 and status = 'queued'")
            .bind(rustapex_webhooks::DELIVER_JOB)
            .fetch_all(&demo.pool)
            .await
            .unwrap();
    assert_eq!(jobs, [("queued".to_owned(), 0), ("queued".to_owned(), 0)]);
    let trail: i64 = sqlx::query_scalar("select count(*) from job_events where event = 'deferred'")
        .fetch_one(&demo.pool)
        .await
        .unwrap();
    assert_eq!(trail, 2);

    // A ping tests the endpoint at once: the rate limit does not apply to it.
    let ping = demo
        .api(
            Method::POST,
            &format!("{HOOKS}/{hook}/ping"),
            Some(TOKEN),
            Value::Null,
        )
        .await;
    assert_eq!(ping.status, StatusCode::ACCEPTED, "{}", ping.json);
    demo.run_jobs(local_policy()).await;
    assert_eq!(receiver.requests().len(), 2);

    // A minute later the next delivery goes, another minute later the last.
    let_time_pass(&demo.pool, 61).await;
    demo.run_jobs(local_policy()).await;
    assert_eq!(receiver.requests().len(), 3);
    let_time_pass(&demo.pool, 61).await;
    demo.run_jobs(local_policy()).await;
    let got = receiver.requests();
    assert_eq!(got.len(), 4);
    let sent: Vec<String> = got
        .iter()
        .map(|r| verified(r, &secret))
        .filter(|b| b["type"] == "workflow.submitted")
        .map(|b| b["data"]["key"].as_str().unwrap().to_owned())
        .collect();
    let mut expected = keys.clone();
    let mut actual = sent.clone();
    expected.sort();
    actual.sort();
    assert_eq!(actual, expected, "every event arrives once");
    let delivered = demo.deliveries(&hook).await;
    assert!(
        delivered.iter().all(|d| d["status"] == "delivered"
            && d["attempts"] == 1
            && d["deferred_until"].is_null()),
        "{delivered:?}"
    );
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn the_daily_clean_up_deletes_old_deliveries(pool: PgPool) {
    let demo = Demo::new(pool).await;
    let receiver = Receiver::start().await;
    let (hook, _) = demo
        .register(&receiver.url, &["workflow.submitted"], true)
        .await;
    for _ in 0..2 {
        let r = demo
            .api(
                Method::POST,
                &format!("{HOOKS}/{hook}/ping"),
                Some(TOKEN),
                Value::Null,
            )
            .await;
        assert_eq!(r.status, StatusCode::ACCEPTED, "{}", r.json);
    }
    demo.run_jobs(local_policy()).await;
    assert_eq!(demo.deliveries(&hook).await.len(), 2);
    sqlx::query(
        "update webhook_deliveries set updated_at = now() - interval '31 days'
          where id = (select id from webhook_deliveries order by created_at limit 1)",
    )
    .execute(&demo.pool)
    .await
    .unwrap();

    let state = AppState::builder(demo.pool.clone())
        .outbound(local_policy())
        .build();
    let worker =
        rustapex_server::jobs::worker(&state, &rustapex_server::jobs::JobOptions::default());
    assert!(
        worker
            .kinds()
            .contains(&rustapex_webhooks::PRUNE_JOB.to_owned())
    );
    worker
        .tick_schedules(time::OffsetDateTime::now_utc())
        .await
        .unwrap();
    assert_eq!(
        demo.queued(rustapex_webhooks::PRUNE_JOB).await,
        1,
        "the clean-up is scheduled"
    );
    while worker.run_once().await.unwrap() != rustapex_jobs::Ran::Idle {}
    let left = demo.deliveries(&hook).await;
    assert_eq!(left.len(), 1, "only the recent delivery is kept");
    assert_eq!(left[0]["status"], "delivered");
}
