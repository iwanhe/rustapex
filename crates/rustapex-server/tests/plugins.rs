//! Action plugins (E12-001): the example notification plugin installed from its manifest,
//! called from a plugin step after a page submit with the declared data only, publish refusing
//! steps the server cannot run, permissions taken back before a request is sent, and who may
//! manage plugins.
#![allow(clippy::unwrap_used, clippy::expect_used)]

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

const MANIFEST: &str = include_str!("../../../examples/plugins/notify/plugin.yaml");
const PASSWORD: &str = "kata-sandi-yang-panjang-sekali";
const PLUGINS: &str = "/api/v1/plugins";
const PLUGIN: &str = "/api/v1/plugins/example.notify";
const EDIT: &str = "/contacts/edit";

type Received = Arc<Mutex<Vec<(HeaderMap, Vec<u8>)>>>;

struct Receiver {
    url: String,
    received: Received,
}

impl Receiver {
    async fn start() -> Self {
        let received: Received = Arc::default();
        let r = received.clone();
        let app = Router::new().route(
            "/rustapex",
            axum::routing::post(move |headers: HeaderMap, body: axum::body::Bytes| {
                let r = r.clone();
                async move {
                    r.lock().unwrap().push((headers, body.to_vec()));
                    StatusCode::ACCEPTED
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        Self {
            url: format!("http://127.0.0.1:{port}/rustapex"),
            received,
        }
    }

    fn requests(&self) -> Vec<(HeaderMap, Vec<u8>)> {
        self.received.lock().unwrap().clone()
    }
}

fn local_policy() -> OutboundPolicy {
    OutboundPolicy::new([""; 0], ["127.0.0.1"]).unwrap()
}

/// The example manifest as JSON, as `rustapex plugin install` sends it.
fn manifest() -> Value {
    rustapex_metadata::parse(MANIFEST, rustapex_metadata::Format::Yaml).unwrap()
}

/// A contact page whose submit sends a WhatsApp message through the example plugin.
fn definition(inputs: Value) -> Value {
    json!({
        "schema_version": "1.7",
        "application": {
            "id": "app_contacts", "name": "Contacts", "slug": "contacts", "version": "0.1.0",
            "security": { "authentication": true, "roles": ["APP_USER"] }
        },
        "datasources": { "primary": { "type": "postgres", "connection_secret": "RUSTAPEX_DB_PRIMARY" } },
        "pages": [
            { "id": "home", "page_number": 1, "name": "Home", "path": "/", "regions": [
                { "id": "intro", "type": "region", "text": "Contacts" }
            ] },
            { "id": "contact_edit", "page_number": 10, "name": "Contact", "path": EDIT,
              "authorization": { "roles": ["APP_USER"] },
              "regions": [ {
                  "id": "contact", "type": "form",
                  "source": { "datasource": "primary", "table": "contacts", "primary_key": "id" },
                  "items": [
                      { "name": "name", "type": "text", "source": "name", "required": true },
                      { "name": "phone", "type": "text", "source": "phone" },
                      { "name": "secret_note", "type": "text", "source": "secret_note" }
                  ],
                  "buttons": [ { "name": "SAVE", "action": "save" } ]
              } ],
              "actions": [ {
                  "id": "welcome", "event": "submit",
                  "condition": { "operator": "is_not_null" }, "target": "phone",
                  "execute": [ {
                      "type": "plugin", "plugin": "example.notify", "action": "send_whatsapp",
                      "inputs": inputs
                  } ]
              } ] }
        ]
    })
}

fn welcome() -> Value {
    json!({ "to": { "bind": "P10_PHONE" }, "text": { "value": "Welcome to Contacts!" } })
}

struct Reply {
    status: StatusCode,
    json: Value,
}

struct Session {
    token: SessionToken,
    csrf: String,
}

struct App {
    router: Router,
    pool: PgPool,
}

impl App {
    async fn new(pool: PgPool) -> Self {
        sqlx::raw_sql(
            "create table contacts (
                id           bigint generated always as identity primary key,
                name         text not null,
                phone        text,
                secret_note  text);",
        )
        .execute(&pool)
        .await
        .unwrap();
        let db: String = sqlx::query_scalar("select current_database()::text")
            .fetch_one(&pool)
            .await
            .unwrap();
        let base = std::env::var("DATABASE_URL").unwrap();
        let url = format!("{}/{db}", base.rsplit_once('/').unwrap().0);
        let state = AppState::builder(common::seeded(pool.clone()).await)
            .secrets(Arc::new(StaticSecrets::new([("RUSTAPEX_DB_PRIMARY", url)])))
            .outbound(local_policy())
            .build();
        Self {
            router: router(state),
            pool,
        }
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

    async fn install(&self, endpoint: &str, grant: &[&str]) -> Reply {
        self.api(
            Method::POST,
            PLUGINS,
            Some(TOKEN),
            json!({ "manifest": manifest(), "endpoint": endpoint, "grant": grant }),
        )
        .await
    }

    /// Creates the application with `doc` and tries to publish it.
    async fn publish(&self, doc: Value) -> Reply {
        let created = self
            .api(Method::POST, "/api/v1/applications", Some(TOKEN), doc)
            .await;
        assert_eq!(created.status, StatusCode::CREATED, "{}", created.json);
        self.api(
            Method::POST,
            "/api/v1/applications/contacts/publish",
            Some(TOKEN),
            Value::Null,
        )
        .await
    }

    async fn user(&self, username: &str) -> Session {
        UserStore::new(self.pool.clone())
            .create(
                &NewUser {
                    username: username.into(),
                    email: Some(format!("{username}@example.com")),
                    display_name: None,
                    password: Password::new(PASSWORD),
                },
                "test",
            )
            .await
            .unwrap();
        let r = self
            .api(
                Method::PUT,
                &format!("/api/v1/applications/contacts/roles/APP_USER/users/{username}"),
                Some(TOKEN),
                Value::Null,
            )
            .await;
        assert!(r.status.is_success(), "{}", r.json);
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

    async fn save(&self, s: &Session, items: Value) -> Reply {
        let req = Request::post("/api/v1/runtime/apps/contacts/page/submit")
            .header(header::CONTENT_TYPE, "application/json")
            .header(
                header::COOKIE,
                format!("{SESSION_COOKIE}={}", s.token.expose()),
            )
            .header("x-csrf-token", &s.csrf)
            .body(Body::from(
                json!({ "path": EDIT, "button": "SAVE", "items": items }).to_string(),
            ))
            .unwrap();
        self.send(req).await
    }

    async fn invocations(&self) -> Vec<Value> {
        let r = self
            .api(
                Method::GET,
                &format!("{PLUGIN}/invocations"),
                Some(TOKEN),
                Value::Null,
            )
            .await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.json);
        r.json["invocations"].as_array().unwrap().clone()
    }

    /// Runs every due job until none is left.
    async fn run_jobs(&self) {
        let state = AppState::builder(self.pool.clone())
            .outbound(local_policy())
            .build();
        let worker =
            rustapex_server::jobs::worker(&state, &rustapex_server::jobs::JobOptions::default());
        while !matches!(worker.run_once().await.unwrap(), rustapex_jobs::Ran::Idle) {}
    }
}

fn header<'a>(h: &'a HeaderMap, name: &str) -> &'a str {
    h.get(name).unwrap().to_str().unwrap()
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn the_example_plugin_receives_the_declared_data_only(pool: PgPool) {
    let app = App::new(pool).await;
    let receiver = Receiver::start().await;
    let installed = app
        .install(&receiver.url, &["outbound_http", "item_values"])
        .await;
    assert_eq!(installed.status, StatusCode::CREATED, "{}", installed.json);
    let secret = installed.json["secret"].as_str().unwrap().to_owned();
    assert_eq!(installed.json["plugin"]["version"], "1.0.0");
    let published = app.publish(definition(welcome())).await;
    assert_eq!(published.status, StatusCode::OK, "{}", published.json);

    let ana = app.user("ana").await;
    let saved = app
        .save(
            &ana,
            json!({ "P10_NAME": "Budi", "P10_PHONE": "+62811000111", "P10_SECRET_NOTE": "VIP" }),
        )
        .await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.json);
    // Without a phone, the action's condition does not hold: nothing is queued.
    let saved = app.save(&ana, json!({ "P10_PHONE": null })).await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.json);
    app.run_jobs().await;

    let requests = receiver.requests();
    assert_eq!(requests.len(), 1, "one submit with a phone, one request");
    let (h, body) = &requests[0];
    assert!(header(h, "user-agent").starts_with("RustAPEX-Plugins/"));
    let id = header(h, "webhook-id");
    let ts: i64 = header(h, "webhook-timestamp").parse().unwrap();
    assert!(
        rustapex_webhooks::verify(&secret, id, ts, body, header(h, "webhook-signature")),
        "the request is signed with the plugin's secret"
    );
    let sent: Value = serde_json::from_slice(body).unwrap();
    assert_eq!(sent["type"], "plugin.action");
    let data = &sent["data"];
    assert_eq!(data["plugin"], "example.notify");
    assert_eq!(data["action"], "send_whatsapp");
    assert_eq!(data["invocation_id"], id);
    assert_eq!(
        data["inputs"],
        json!({ "to": "+62811000111", "text": "Welcome to Contacts!" })
    );
    assert_eq!(data["application"], "contacts");
    assert_eq!(data["operation"], "create");
    // Only what the step binds, and no user: `user_identity` is not declared.
    let text = String::from_utf8_lossy(body);
    assert!(!text.contains("VIP") && !text.contains("Budi"), "{text}");
    assert!(data.get("user").is_none(), "{data}");
    assert!(!text.contains("ana"), "{text}");

    let invocations = app.invocations().await;
    assert_eq!(invocations.len(), 1);
    assert_eq!(invocations[0]["status"], "delivered");
    assert_eq!(invocations[0]["response_status"], 202);
    assert_eq!(invocations[0]["created_by"], "ana");
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn publish_refuses_plugin_steps_this_server_cannot_run(pool: PgPool) {
    let app = App::new(pool).await;
    let receiver = Receiver::start().await;
    let refused = |r: &Reply, path: &str, needle: &str| {
        assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY, "{}", r.json);
        let issues = r.json["error"]["issues"].as_array().unwrap();
        assert!(
            issues.iter().any(|i| i["path"] == path
                && i["kind"] == "plugin"
                && i["message"].as_str().unwrap().contains(needle)),
            "{path} / {needle}: {}",
            r.json
        );
    };
    let step = "/pages/1/actions/0/execute/0";

    // Not installed.
    let r = app.publish(definition(welcome())).await;
    refused(&r, &format!("{step}/plugin"), "not installed");

    // Installed without `item_values`: the bound phone cannot be sent.
    let r = app.install(&receiver.url, &["outbound_http"]).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.json);
    let publish = || {
        app.api(
            Method::POST,
            "/api/v1/applications/contacts/publish",
            Some(TOKEN),
            Value::Null,
        )
    };
    refused(
        &publish().await,
        &format!("{step}/inputs/to/bind"),
        "not granted `item_values`",
    );

    // Wrong action, unknown input, missing required input, a constant of the wrong type,
    // and APP_USER without `user_identity`.
    let save_draft = |doc: Value| {
        app.api(
            Method::PUT,
            "/api/v1/applications/contacts/draft",
            Some(TOKEN),
            doc,
        )
    };
    let mut doc = definition(welcome());
    doc["pages"][1]["actions"][0]["execute"][0]["action"] = json!("send_sms");
    let r = save_draft(doc).await;
    assert!(r.status.is_success(), "{}", r.json);
    refused(
        &publish().await,
        &format!("{step}/action"),
        "has no action `send_sms`",
    );

    let mut doc = definition(json!({
        "to": { "value": "+62811" },
        "body": { "value": "Hello" },
        "urgent": { "value": "yes" },
        "subject": { "bind": "APP_USER" }
    }));
    doc["pages"][1]["actions"][0]["execute"][0]["action"] = json!("send_email");
    let r = save_draft(doc).await;
    assert!(r.status.is_success(), "{}", r.json);
    let r = publish().await;
    refused(&r, &format!("{step}/inputs/urgent/value"), "true or false");
    refused(
        &r,
        &format!("{step}/inputs/subject/bind"),
        "not granted `user_identity`",
    );

    let mut doc = definition(json!({ "to": { "value": "+62811" }, "cc": { "value": "x" } }));
    doc["pages"][1]["actions"][0]["execute"][0]["action"] = json!("send_whatsapp");
    let r = save_draft(doc).await;
    assert!(r.status.is_success(), "{}", r.json);
    let r = publish().await;
    refused(&r, &format!("{step}/inputs/cc"), "takes no input `cc`");
    refused(&r, &format!("{step}/inputs"), "needs input `text`");

    // Granting `item_values` makes the welcome step publishable.
    let r = app
        .api(
            Method::PATCH,
            PLUGIN,
            Some(TOKEN),
            json!({ "grant": ["outbound_http", "item_values"] }),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.json);
    let r = save_draft(definition(welcome())).await;
    assert!(r.status.is_success(), "{}", r.json);
    let r = publish().await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.json);

    // A disabled plugin is refused too.
    let r = app
        .api(
            Method::PATCH,
            PLUGIN,
            Some(TOKEN),
            json!({ "enabled": false }),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.json);
    let mut doc = definition(welcome());
    doc["application"]["version"] = json!("0.1.1");
    let r = save_draft(doc).await;
    assert!(r.status.is_success(), "{}", r.json);
    refused(&publish().await, &format!("{step}/plugin"), "disabled");
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn permissions_taken_back_stop_queued_requests(pool: PgPool) {
    let app = App::new(pool).await;
    let receiver = Receiver::start().await;
    let r = app
        .install(&receiver.url, &["outbound_http", "item_values"])
        .await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.json);
    let r = app.publish(definition(welcome())).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.json);
    let ana = app.user("ana").await;
    let r = app
        .save(
            &ana,
            json!({ "P10_NAME": "Budi", "P10_PHONE": "+62811000111" }),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.json);

    // The administrator takes `item_values` back before the request goes out.
    let r = app
        .api(
            Method::PATCH,
            PLUGIN,
            Some(TOKEN),
            json!({ "grant": ["outbound_http"] }),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.json);
    app.run_jobs().await;
    assert!(
        receiver.requests().is_empty(),
        "nothing is sent without the permission"
    );
    let invocations = app.invocations().await;
    assert_eq!(invocations[0]["status"], "refused");
    assert!(
        invocations[0]["last_error"]
            .as_str()
            .unwrap()
            .contains("item_values")
    );

    // A submit while the permission is missing queues nothing for that step.
    let r = app.save(&ana, json!({ "P10_PHONE": "+62811000222" })).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.json);
    assert_eq!(app.invocations().await.len(), 1);

    // Disabled: queued invocations are skipped.
    let r = app
        .api(
            Method::PATCH,
            PLUGIN,
            Some(TOKEN),
            json!({ "grant": ["outbound_http", "item_values"] }),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.json);
    let r = app.save(&ana, json!({ "P10_PHONE": "+62811000333" })).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.json);
    let r = app
        .api(
            Method::PATCH,
            PLUGIN,
            Some(TOKEN),
            json!({ "enabled": false }),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.json);
    app.run_jobs().await;
    assert!(receiver.requests().is_empty());
    assert_eq!(app.invocations().await[0]["status"], "skipped");
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn install_checks_the_manifest_the_endpoint_and_the_grant(pool: PgPool) {
    let app = App::new(pool).await;
    let bad = |edit: Value, endpoint: &str, grant: Value| {
        let mut m = manifest();
        for (k, v) in edit.as_object().unwrap() {
            m[k] = v.clone();
        }
        app.api(
            Method::POST,
            PLUGINS,
            Some(TOKEN),
            json!({ "manifest": m, "endpoint": endpoint, "grant": grant }),
        )
    };
    let ok_url = "http://127.0.0.1:9/rustapex";
    let grant = json!(["outbound_http", "item_values"]);
    for (edit, endpoint, grant, needle) in [
        // An endpoint on a host the manifest does not declare.
        (
            json!({}),
            "https://evil.example.com/x",
            grant.clone(),
            "not one of the hosts",
        ),
        // The outbound guard still applies to declared hosts.
        (
            json!({ "hosts": ["169.254.169.254"] }),
            "https://169.254.169.254/x",
            grant.clone(),
            "not a public address",
        ),
        // A permission the manifest does not declare cannot be granted.
        (
            json!({}),
            ok_url,
            json!(["outbound_http", "user_identity"]),
            "does not declare `user_identity`",
        ),
        (
            json!({}),
            ok_url,
            json!(["item_values"]),
            "grant `outbound_http`",
        ),
        (
            json!({ "rustapex": ">=9.0.0" }),
            ok_url,
            grant.clone(),
            "this server is",
        ),
        (
            json!({ "type": "wasm" }),
            ok_url,
            grant.clone(),
            "invalid plugin manifest",
        ),
    ] {
        let r = bad(edit.clone(), endpoint, grant).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{edit}: {}", r.json);
        assert!(r.json.to_string().contains(needle), "{needle}: {}", r.json);
    }
    let r = bad(json!({}), ok_url, grant.clone()).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.json);
    let r = bad(json!({}), ok_url, grant).await;
    assert_eq!(r.status, StatusCode::CONFLICT, "{}", r.json);

    // An upgrade keeps the id; a manifest for another plugin is refused.
    let mut v2 = manifest();
    v2["version"] = json!("1.1.0");
    v2["permissions"] = json!(["outbound_http"]);
    let r = app
        .api(
            Method::PATCH,
            PLUGIN,
            Some(TOKEN),
            json!({ "manifest": v2 }),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.json);
    assert_eq!(r.json["plugin"]["version"], "1.1.0");
    assert_eq!(
        r.json["plugin"]["granted"],
        json!(["outbound_http"]),
        "a permission the new manifest drops is no longer granted"
    );
    let mut other = manifest();
    other["id"] = json!("example.other");
    let r = app
        .api(
            Method::PATCH,
            PLUGIN,
            Some(TOKEN),
            json!({ "manifest": other }),
        )
        .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.json);
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn only_plugin_managers_change_plugins(pool: PgPool) {
    let app = App::new(pool.clone()).await;
    let dev = common::new_token();
    let scopes = ["apps:read", "apps:write", "plugins:manage"];
    common::seed_user(&pool, "dev", &["DEVELOPER"], Some((&dev, &scopes))).await;
    let narrow = common::new_token();
    let admin_id: uuid::Uuid =
        sqlx::query_scalar("select id from platform_users where username = $1")
            .bind(common::ADMIN_USER)
            .fetch_one(&pool)
            .await
            .unwrap();
    common::add_token(&pool, admin_id, &narrow, &["apps:read", "apps:write"], None).await;
    let body = json!({
        "manifest": manifest(), "endpoint": "http://127.0.0.1:9/rustapex",
        "grant": ["outbound_http", "item_values"]
    });

    assert_eq!(
        app.api(Method::GET, PLUGINS, None, Value::Null)
            .await
            .status,
        StatusCode::UNAUTHORIZED
    );
    for token in [&dev, &narrow] {
        let r = app
            .api(Method::POST, PLUGINS, Some(token), body.clone())
            .await;
        assert_eq!(r.status, StatusCode::FORBIDDEN, "{}", r.json);
    }
    let r = app.api(Method::POST, PLUGINS, Some(TOKEN), body).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.json);
    let secret = r.json["secret"].as_str().unwrap().to_owned();
    for token in [&dev, &narrow] {
        // Developers read what is installed, to name it in metadata.
        let r = app
            .api(Method::GET, PLUGINS, Some(token), Value::Null)
            .await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.json);
        assert!(!r.json.to_string().contains(&secret));
        let r = app.api(Method::GET, PLUGIN, Some(token), Value::Null).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.json);
        for (method, uri) in [
            (Method::PATCH, PLUGIN.to_owned()),
            (Method::DELETE, PLUGIN.to_owned()),
            (Method::POST, format!("{PLUGIN}/rotate-secret")),
            (Method::GET, format!("{PLUGIN}/invocations")),
        ] {
            let payload = if method == Method::PATCH {
                json!({ "enabled": false })
            } else {
                Value::Null
            };
            let r = app.api(method.clone(), &uri, Some(token), payload).await;
            assert_eq!(
                r.status,
                StatusCode::FORBIDDEN,
                "{method} {uri}: {}",
                r.json
            );
        }
    }
    let rotated = app
        .api(
            Method::POST,
            &format!("{PLUGIN}/rotate-secret"),
            Some(TOKEN),
            Value::Null,
        )
        .await;
    assert_eq!(rotated.status, StatusCode::OK);
    assert_ne!(rotated.json["secret"], secret);

    // Audited, never with the secret.
    let audit: Vec<(String, Option<Value>)> = sqlx::query_as(
        "select action, new_data from audit_logs where object_type = 'plugin' order by created_at",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    let actions: Vec<&str> = audit.iter().map(|(a, _)| a.as_str()).collect();
    assert_eq!(actions, ["plugin_installed", "plugin_secret_rotated"]);
    assert_eq!(
        audit[0].1.as_ref().unwrap()["granted"],
        json!(["outbound_http", "item_values"])
    );
    let all = serde_json::to_string(&audit.iter().map(|(_, d)| d).collect::<Vec<_>>()).unwrap();
    assert!(!all.contains("whsec_"));

    let r = app
        .api(Method::DELETE, PLUGIN, Some(TOKEN), Value::Null)
        .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    let r = app.api(Method::GET, PLUGIN, Some(TOKEN), Value::Null).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
}

/// The contact page and a weekly plugin job (schema 1.11, ADR-0049) whose `to` input is the
/// job parameter `to` when `bound`, else a constant.
fn with_job(bound: bool) -> Value {
    let mut doc = definition(
        json!({ "to": { "value": "+62811000111" }, "text": { "value": "Welcome to Contacts!" } }),
    );
    doc["schema_version"] = json!("1.11");
    let to = if bound {
        json!({ "parameter": "to" })
    } else {
        json!({ "value": "+62811000999" })
    };
    doc["jobs"] = json!([ {
        "id": "weekly_reminder",
        "schedule": { "every": 604_800 },
        "roles": ["APP_USER"],
        "parameters": [ { "name": "to", "type": "string" } ],
        "process": {
            "type": "plugin", "plugin": "example.notify", "action": "send_whatsapp",
            "inputs": { "to": to, "text": { "value": "Weekly reminder" } }
        }
    } ]);
    doc
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn a_plugin_job_calls_its_action_on_schedule(pool: PgPool) {
    let app = App::new(pool.clone()).await;
    let receiver = Receiver::start().await;
    let installed = app.install(&receiver.url, &["outbound_http"]).await;
    assert_eq!(installed.status, StatusCode::CREATED, "{}", installed.json);
    // A job parameter would go to a plugin not granted `item_values`: refused on publish.
    let refused = app.publish(with_job(true)).await;
    assert_eq!(
        refused.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        refused.json
    );
    assert!(
        refused.json["error"]["issues"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["path"] == "/jobs[weekly_reminder]/process/inputs/to/parameter"),
        "{}",
        refused.json
    );
    let saved = app
        .api(
            Method::PUT,
            "/api/v1/applications/contacts/draft",
            Some(TOKEN),
            with_job(false),
        )
        .await;
    assert!(saved.status.is_success(), "{}", saved.json);
    let published = app
        .api(
            Method::POST,
            "/api/v1/applications/contacts/publish",
            Some(TOKEN),
            Value::Null,
        )
        .await;
    assert_eq!(published.status, StatusCode::OK, "{}", published.json);

    let state = AppState::builder(pool.clone())
        .outbound(local_policy())
        .build();
    let added = rustapex_server::jobs::schedule_app_jobs(&state, time::OffsetDateTime::now_utc())
        .await
        .unwrap();
    assert_eq!(added, 1);
    sqlx::query("update jobs set run_at = now() where kind = 'app.job'")
        .execute(&pool)
        .await
        .unwrap();
    app.run_jobs().await;

    let requests = receiver.requests();
    assert_eq!(requests.len(), 1, "one run, one request");
    let sent: Value = serde_json::from_slice(&requests[0].1).unwrap();
    let data = &sent["data"];
    assert_eq!(data["job"], "weekly_reminder");
    assert_eq!(data["operation"], "job");
    assert_eq!(
        data["inputs"],
        json!({ "to": "+62811000999", "text": "Weekly reminder" })
    );
    let invocations = app.invocations().await;
    assert_eq!(invocations[0]["page_id"], "job:weekly_reminder");
    assert_eq!(invocations[0]["created_by"], "job:weekly_reminder");
    assert_eq!(invocations[0]["status"], "delivered");
}
