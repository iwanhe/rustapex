//! Roles and authorization over HTTP (E07-005 RBAC, E07-006 object authorization, E07-010
//! sign-in + personal API tokens instead of the interim admin token).
#![allow(clippy::unwrap_used)]

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use http_body_util::BodyExt;
use rustapex_auth::{
    AuditActor, AuthError, NewUser, Password, PlatformRole, RoleStore, SESSION_COOKIE,
    SessionToken, UserStatus, UserStore,
};
use rustapex_server::{AppState, router};
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;

mod common;
use common::TOKEN;

const PASSWORD: &str = "kata-sandi-yang-panjang";

struct Reply {
    status: StatusCode,
    headers: axum::http::HeaderMap,
    text: String,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_str(&self.text).unwrap_or(Value::Null)
    }

    fn code(&self) -> String {
        self.json()["error"]["code"]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    }
}

/// A browser session: cookie plus CSRF token.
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
        common::seed_admin(&pool).await;
        Self {
            router: router(AppState::new(pool.clone())),
            pool,
        }
    }

    async fn send(&self, req: Request<Body>) -> Reply {
        let res = self.router.clone().oneshot(req).await.unwrap();
        let status = res.status();
        let headers = res.headers().clone();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        Reply {
            status,
            headers,
            text: String::from_utf8(bytes.to_vec()).unwrap(),
        }
    }

    /// A request with a bearer token (`None` = anonymous).
    async fn bearer(&self, method: Method, uri: &str, token: Option<&str>, body: Value) -> Reply {
        let mut req = Request::builder()
            .method(method)
            .uri(uri)
            .header(header::CONTENT_TYPE, "application/json");
        if let Some(t) = token {
            req = req.header(header::AUTHORIZATION, format!("Bearer {t}"));
        }
        let body = if body.is_null() {
            Body::empty()
        } else {
            Body::from(body.to_string())
        };
        self.send(req.body(body).unwrap()).await
    }

    async fn admin(&self, method: Method, uri: &str, body: Value) -> Reply {
        self.bearer(method, uri, Some(TOKEN), body).await
    }

    /// A request with a session cookie (and its CSRF token when `csrf` is true).
    async fn session(
        &self,
        method: Method,
        uri: &str,
        session: &Session,
        csrf: bool,
        body: Value,
    ) -> Reply {
        let mut req = Request::builder()
            .method(method)
            .uri(uri)
            .header(header::CONTENT_TYPE, "application/json")
            .header(
                header::COOKIE,
                format!("{SESSION_COOKIE}={}", session.token.expose()),
            );
        if csrf {
            req = req.header("x-csrf-token", &session.csrf);
        }
        let body = if body.is_null() {
            Body::empty()
        } else {
            Body::from(body.to_string())
        };
        self.send(req.body(body).unwrap()).await
    }

    async fn login(&self, username: &str) -> Session {
        let res = self
            .send(
                Request::post("/api/v1/auth/login")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        json!({ "username": username, "password": PASSWORD }).to_string(),
                    ))
                    .unwrap(),
            )
            .await;
        assert_eq!(res.status, StatusCode::OK, "{}", res.text);
        let token = res
            .headers
            .get_all(header::SET_COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .find_map(|c| c.strip_prefix(&format!("{SESSION_COOKIE}=")))
            .and_then(|rest| rest.split(';').next())
            .and_then(SessionToken::from_client)
            .unwrap();
        Session {
            token,
            csrf: res.json()["csrf_token"].as_str().unwrap().to_owned(),
        }
    }

    /// A user with a real password and the given platform roles.
    async fn user(&self, username: &str, roles: &[PlatformRole]) -> uuid::Uuid {
        let user = UserStore::new(self.pool.clone())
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
        let store = RoleStore::new(self.pool.clone());
        for role in roles {
            store
                .grant_platform(username, *role, &AuditActor::named("test"))
                .await
                .unwrap();
        }
        user.id
    }

    async fn deploy(&self, doc: &Value) {
        let created = self
            .admin(Method::POST, "/api/v1/applications", doc.clone())
            .await;
        assert_eq!(created.status, StatusCode::CREATED, "{}", created.text);
        let slug = doc["application"]["slug"].as_str().unwrap();
        let published = self
            .admin(
                Method::POST,
                &format!("/api/v1/applications/{slug}/publish"),
                Value::Null,
            )
            .await;
        assert_eq!(published.status, StatusCode::OK, "{}", published.text);
    }

    async fn assign(&self, slug: &str, role: &str, user: &str) -> Reply {
        self.admin(
            Method::PUT,
            &format!("/api/v1/applications/{slug}/roles/{role}/users/{user}"),
            Value::Null,
        )
        .await
    }

    async fn unassign(&self, slug: &str, role: &str, user: &str) -> Reply {
        self.admin(
            Method::DELETE,
            &format!("/api/v1/applications/{slug}/roles/{role}/users/{user}"),
            Value::Null,
        )
        .await
    }
}

/// `(action, actor, actor_id is set, object_id)` of every audit entry with `action`.
async fn audit(pool: &PgPool, action: &str) -> Vec<(String, String, bool, String)> {
    sqlx::query_as(
        "select action, actor, actor_id is not null, object_id from audit_logs
          where action = $1 order by created_at, id",
    )
    .bind(action)
    .fetch_all(pool)
    .await
    .unwrap()
}

/// Orders app: USER may submit, APPROVER may approve and open the approvals page.
fn orders_app(roles: &[&str]) -> Value {
    json!({
        "schema_version": "1.0",
        "application": {
            "id": "app_orders", "name": "Orders", "slug": "orders", "version": "0.1.0",
            "security": { "authentication": true, "roles": roles },
            "navigation": { "items": [
                { "label": "Home", "page": "home" },
                { "label": "Approvals", "page": "approvals" }
            ] }
        },
        "pages": [
            { "id": "home", "page_number": 1, "name": "Home", "path": "/",
              "regions": [
                { "id": "intro", "type": "region", "text": "welcome",
                  "items": [
                    { "name": "p1_note", "type": "text", "label": "Note" },
                    { "name": "p1_limit", "type": "text", "label": "Approval limit",
                      "authorization": { "roles": ["APPROVER"] } }
                  ],
                  "buttons": [
                    { "name": "SUBMIT", "action": "submit", "authorization": { "roles": ["USER"] } },
                    { "name": "APPROVE", "action": "submit", "authorization": { "roles": ["APPROVER"] } }
                  ] },
                { "id": "approver_panel", "type": "container", "text": "pending totals",
                  "authorization": { "roles": ["APPROVER"] },
                  "regions": [ { "id": "approver_inner", "type": "region", "text": "nested" } ] }
              ] },
            { "id": "approvals", "page_number": 2, "name": "Approvals", "path": "/approvals",
              "authorization": { "roles": ["APPROVER"] },
              "regions": [ { "id": "queue", "type": "region", "text": "queue" } ] }
        ]
    })
}

// --- E07-006: pages, regions, items and buttons by role -----------------------------------

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn role_matrix_controls_pages_regions_items_and_buttons(pool: PgPool) {
    let app = App::new(pool.clone()).await;
    app.deploy(&orders_app(&["USER", "APPROVER"])).await;
    for (name, role) in [
        ("alice", Some("USER")),
        ("bob", Some("APPROVER")),
        ("carol", None),
    ] {
        app.user(name, &[]).await;
        if let Some(role) = role {
            assert_eq!(
                app.assign("orders", role, name).await.status,
                StatusCode::CREATED
            );
        }
    }
    let alice = app.login("alice").await;
    let bob = app.login("bob").await;
    let carol = app.login("carol").await;

    // Shell: the approvals page is only listed for APPROVER.
    for (s, sees) in [(&alice, false), (&bob, true), (&carol, false)] {
        let shell = app
            .session(
                Method::GET,
                "/api/v1/runtime/apps/orders",
                s,
                false,
                Value::Null,
            )
            .await;
        assert_eq!(shell.status, StatusCode::OK, "{}", shell.text);
        assert_eq!(shell.text.contains("/approvals"), sees, "{}", shell.text);
    }

    // Home page: objects are removed server-side, not just hidden.
    let home = "/api/v1/runtime/apps/orders/page?path=/";
    let a = app
        .session(Method::GET, home, &alice, false, Value::Null)
        .await
        .text;
    assert!(a.contains("SUBMIT") && a.contains("p1_note"), "{a}");
    assert!(!a.contains("APPROVE\"") && !a.contains("p1_limit"), "{a}");
    assert!(
        !a.contains("approver_panel")
            && !a.contains("pending totals")
            && !a.contains("approver_inner"),
        "{a}"
    );
    let b = app
        .session(Method::GET, home, &bob, false, Value::Null)
        .await
        .text;
    assert!(b.contains("APPROVE") && b.contains("p1_limit"), "{b}");
    assert!(
        b.contains("approver_panel") && b.contains("approver_inner"),
        "{b}"
    );
    assert!(!b.contains("SUBMIT"), "roles are not hierarchical: {b}");
    let c = app
        .session(Method::GET, home, &carol, false, Value::Null)
        .await
        .text;
    assert!(
        !c.contains("SUBMIT") && !c.contains("APPROVE") && !c.contains("p1_limit"),
        "{c}"
    );
    assert!(c.contains("p1_note"), "unprotected objects stay: {c}");

    // A guarded page: 401 anonymous, 403 without the role, 200 with it, 404 when missing.
    let approvals = "/api/v1/runtime/apps/orders/page?path=/approvals";
    let anon = app.bearer(Method::GET, approvals, None, Value::Null).await;
    assert_eq!(anon.status, StatusCode::UNAUTHORIZED);
    assert_eq!(anon.code(), "authentication_required");
    let denied = app
        .session(Method::GET, approvals, &alice, false, Value::Null)
        .await;
    assert_eq!(denied.status, StatusCode::FORBIDDEN);
    assert_eq!(denied.code(), "forbidden");
    assert_eq!(
        app.session(Method::GET, approvals, &carol, false, Value::Null)
            .await
            .status,
        StatusCode::FORBIDDEN
    );
    let allowed = app
        .session(Method::GET, approvals, &bob, false, Value::Null)
        .await;
    assert_eq!(allowed.status, StatusCode::OK, "{}", allowed.text);
    assert!(allowed.text.contains("queue"));
    assert_eq!(
        app.session(
            Method::GET,
            "/api/v1/runtime/apps/orders/page?path=/nowhere",
            &bob,
            false,
            Value::Null
        )
        .await
        .status,
        StatusCode::NOT_FOUND
    );

    // Region data endpoints check the region (and its ancestors) before anything else.
    let rows = |id: &str| format!("/api/v1/runtime/apps/orders/regions/{id}/rows");
    for id in ["approver_panel", "approver_inner", "queue"] {
        let r = app
            .session(Method::GET, &rows(id), &alice, false, Value::Null)
            .await;
        assert_eq!(r.status, StatusCode::FORBIDDEN, "{id}: {}", r.text);
        // Allowed, but not a report: 404 rather than data.
        let r = app
            .session(Method::GET, &rows(id), &bob, false, Value::Null)
            .await;
        assert_eq!(r.status, StatusCode::NOT_FOUND, "{id}: {}", r.text);
    }

    // AC-08: denials are audited with the user who was refused.
    let denials = audit(&pool, "access_denied").await;
    assert!(denials.iter().any(|(_, actor, id, object)| actor == "alice"
        && *id
        && object.starts_with("/api/v1/runtime/apps/orders/page")));
    assert!(
        denials
            .iter()
            .any(|(_, actor, id, _)| actor == "anonymous" && !*id)
    );
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn assignment_and_removal_take_effect_on_the_next_request(pool: PgPool) {
    let app = App::new(pool.clone()).await;
    app.deploy(&orders_app(&["USER", "APPROVER"])).await;
    app.user("dewi", &[]).await;
    let dewi = app.login("dewi").await;
    let approvals = "/api/v1/runtime/apps/orders/page?path=/approvals";
    let open = || app.session(Method::GET, approvals, &dewi, false, Value::Null);

    assert_eq!(open().await.status, StatusCode::FORBIDDEN);
    assert_eq!(
        app.assign("orders", "APPROVER", "dewi").await.status,
        StatusCode::CREATED
    );
    assert_eq!(
        app.assign("orders", "APPROVER", "dewi").await.status,
        StatusCode::OK,
        "idempotent"
    );
    assert_eq!(
        open().await.status,
        StatusCode::OK,
        "same session, no re-login"
    );

    let roles = app
        .admin(
            Method::GET,
            "/api/v1/applications/orders/roles",
            Value::Null,
        )
        .await;
    assert_eq!(roles.status, StatusCode::OK, "{}", roles.text);
    let approver = roles.json()["roles"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["name"] == "APPROVER")
        .cloned()
        .unwrap();
    assert_eq!(approver["users"], json!(["dewi"]));

    assert_eq!(
        app.unassign("orders", "APPROVER", "dewi").await.status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        open().await.status,
        StatusCode::FORBIDDEN,
        "revoked on the next request"
    );
    assert_eq!(
        app.unassign("orders", "APPROVER", "dewi").await.status,
        StatusCode::NO_CONTENT
    );

    // Undeclared roles, unknown users and unknown apps are refused.
    assert_eq!(
        app.assign("orders", "GHOST", "dewi").await.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        app.assign("orders", "USER", "nobody").await.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        app.assign("missing", "USER", "dewi").await.status,
        StatusCode::NOT_FOUND
    );

    // Both changes are audited with the administrator's name and id.
    for action in ["role_assign", "role_unassign"] {
        let entries = audit(&pool, action).await;
        assert_eq!(entries.len(), 1, "{action}: no audit for no-op calls");
        assert_eq!(entries[0].1, common::ADMIN_USER);
        assert!(entries[0].2, "{action}: actor_id recorded");
    }
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn roles_follow_the_published_version(pool: PgPool) {
    let app = App::new(pool.clone()).await;
    app.deploy(&orders_app(&["USER", "APPROVER"])).await;
    app.user("eka", &[]).await;
    assert_eq!(
        app.assign("orders", "APPROVER", "eka").await.status,
        StatusCode::CREATED
    );
    let eka = app.login("eka").await;
    let approvals = "/api/v1/runtime/apps/orders/page?path=/approvals";

    // r2 drops APPROVER (and stops guarding the page with it): the role is retired.
    let mut r2 = orders_app(&["USER"]);
    r2["application"]["version"] = json!("0.2.0");
    r2["pages"][0]["regions"][0]["buttons"][1]["authorization"]["roles"] = json!(["USER"]);
    r2["pages"][0]["regions"][0]["items"][1]["authorization"]["roles"] = json!(["USER"]);
    r2["pages"][0]["regions"][1]["authorization"]["roles"] = json!(["USER"]);
    r2["pages"][1]["authorization"]["roles"] = json!(["USER"]);
    let draft = app
        .admin(Method::PUT, "/api/v1/applications/orders/draft", r2)
        .await;
    assert_eq!(draft.status, StatusCode::CREATED, "{}", draft.text);
    let published = app
        .admin(
            Method::POST,
            "/api/v1/applications/orders/publish",
            Value::Null,
        )
        .await;
    assert_eq!(published.status, StatusCode::OK, "{}", published.text);

    let roles = app
        .admin(
            Method::GET,
            "/api/v1/applications/orders/roles",
            Value::Null,
        )
        .await
        .json();
    let status = |name: &str| {
        roles["roles"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["name"] == name)
            .map(|r| r["status"].clone())
    };
    assert_eq!(status("APPROVER"), Some(json!("retired")));
    assert_eq!(status("USER"), Some(json!("active")));
    assert_eq!(
        app.session(Method::GET, approvals, &eka, false, Value::Null)
            .await
            .status,
        StatusCode::FORBIDDEN
    );
    let retired = app.assign("orders", "APPROVER", "eka").await;
    assert_eq!(retired.status, StatusCode::CONFLICT, "{}", retired.text);

    // Rolling back to r1 brings the role and its existing assignment back.
    let back = app
        .admin(
            Method::POST,
            "/api/v1/applications/orders/rollback",
            json!({ "revision": 1 }),
        )
        .await;
    assert_eq!(back.status, StatusCode::OK, "{}", back.text);
    assert_eq!(
        app.session(Method::GET, approvals, &eka, false, Value::Null)
            .await
            .status,
        StatusCode::OK
    );
    assert_eq!(
        audit(&pool, "roles_sync").await.len(),
        3,
        "publish, publish, rollback"
    );
}

// --- E07-005: platform roles on the platform API ------------------------------------------

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn platform_roles_limit_the_platform_api(pool: PgPool) {
    let app = App::new(pool.clone()).await;
    let dev = common::new_token();
    let auditor = common::new_token();
    let nobody = common::new_token();
    let all = ["apps:read", "apps:write", "roles:manage"];
    common::seed_user(&pool, "dev", &["DEVELOPER"], Some((&dev, &all))).await;
    common::seed_user(&pool, "auditor", &["AUDITOR"], Some((&auditor, &all))).await;
    common::seed_user(&pool, "nobody", &[], Some((&nobody, &all))).await;
    app.user("fajar", &[]).await;
    let list = "/api/v1/applications";

    // DEVELOPER builds applications but cannot hand out roles.
    let created = app
        .bearer(
            Method::POST,
            list,
            Some(&dev),
            orders_app(&["USER", "APPROVER"]),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.text);
    assert_eq!(
        app.bearer(
            Method::POST,
            "/api/v1/applications/orders/publish",
            Some(&dev),
            Value::Null
        )
        .await
        .status,
        StatusCode::OK
    );
    let assign = "/api/v1/applications/orders/roles/USER/users/fajar";
    let refused = app
        .bearer(Method::PUT, assign, Some(&dev), Value::Null)
        .await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.text);
    assert!(refused.text.contains("roles:manage"));
    assert_eq!(
        app.bearer(
            Method::GET,
            "/api/v1/applications/orders/roles",
            Some(&dev),
            Value::Null
        )
        .await
        .status,
        StatusCode::OK
    );

    // AUDITOR reads everything and changes nothing.
    assert_eq!(
        app.bearer(Method::GET, list, Some(&auditor), Value::Null)
            .await
            .status,
        StatusCode::OK
    );
    assert_eq!(
        app.bearer(
            Method::GET,
            "/api/v1/applications/orders/export",
            Some(&auditor),
            Value::Null
        )
        .await
        .status,
        StatusCode::OK
    );
    for (method, uri) in [
        (Method::POST, "/api/v1/applications/orders/publish"),
        (Method::DELETE, "/api/v1/applications/orders"),
        (Method::PUT, assign),
        (Method::POST, "/api/v1/metadata/validate"),
    ] {
        let r = app
            .bearer(method.clone(), uri, Some(&auditor), Value::Null)
            .await;
        assert_eq!(
            r.status,
            StatusCode::FORBIDDEN,
            "{method} {uri}: {}",
            r.text
        );
    }
    // Schema discovery reads application databases: it needs apps:write.
    assert_eq!(
        app.bearer(
            Method::GET,
            "/api/v1/applications/orders/datasources",
            Some(&auditor),
            Value::Null
        )
        .await
        .status,
        StatusCode::FORBIDDEN
    );

    // A user without any platform role gets nothing, even with a valid token.
    let r = app
        .bearer(Method::GET, list, Some(&nobody), Value::Null)
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN, "{}", r.text);

    // ADMIN may assign.
    assert_eq!(
        app.assign("orders", "USER", "fajar").await.status,
        StatusCode::CREATED
    );

    // Denials name the caller (AC-08).
    let denials = audit(&pool, "access_denied").await;
    assert!(denials.iter().any(|(_, a, id, _)| a == "dev" && *id));
    assert!(
        denials
            .iter()
            .any(|(_, a, _, o)| a == "auditor" && o.ends_with("/publish"))
    );
    assert!(denials.iter().any(|(_, a, _, _)| a == "nobody"));
    // The application was created and published by the developer, not a shared admin.
    let (actor, actor_id): (String, bool) = sqlx::query_as(
        "select actor, actor_id is not null from audit_logs where action = 'publish'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!((actor.as_str(), actor_id), ("dev", true));
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn the_last_administrator_cannot_be_removed(pool: PgPool) {
    let roles = RoleStore::new(pool.clone());
    let actor = AuditActor::named("test");
    let admin_id = common::seed_admin(&pool).await;
    let err = roles
        .revoke_platform(common::ADMIN_USER, PlatformRole::Admin, &actor)
        .await
        .unwrap_err();
    assert!(matches!(err, AuthError::LastAdmin), "{err:?}");

    common::seed_user(&pool, "second", &["ADMIN"], None).await;
    assert!(
        roles
            .revoke_platform(common::ADMIN_USER, PlatformRole::Admin, &actor)
            .await
            .unwrap()
    );
    assert!(roles.platform_roles(admin_id).await.unwrap().is_empty());
    // Disabled administrators do not count; with none active left, the start-up bootstrap
    // (`ensure_admin`) is the way back in.
    common::seed_user(&pool, "third", &["ADMIN"], None).await;
    UserStore::new(pool.clone())
        .set_status("third", UserStatus::Disabled, "test")
        .await
        .unwrap();
    let err = roles
        .revoke_platform("second", PlatformRole::Admin, &actor)
        .await
        .unwrap_err();
    assert!(matches!(err, AuthError::LastAdmin), "{err:?}");
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn bootstrap_user_becomes_admin_only_when_none_is_active(pool: PgPool) {
    let roles = RoleStore::new(pool.clone());
    let first = common::seed_user(&pool, "operator", &[], None).await;
    assert!(!roles.ensure_admin("ghost").await.unwrap(), "unknown user");
    assert!(roles.ensure_admin("Operator").await.unwrap());
    assert_eq!(
        roles.platform_roles(first).await.unwrap(),
        [PlatformRole::Admin]
    );
    assert!(
        !roles.ensure_admin("operator").await.unwrap(),
        "already done"
    );

    common::seed_user(&pool, "other", &[], None).await;
    assert!(
        !roles.ensure_admin("other").await.unwrap(),
        "an admin exists"
    );
    let grants = audit(&pool, "platform_role_grant").await;
    assert_eq!(grants.len(), 1);
    assert_eq!(grants[0].1, "bootstrap");
}

// --- E07-010: personal API tokens replace the shared admin token --------------------------

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn tokens_are_bounded_by_scopes_roles_expiry_and_revocation(pool: PgPool) {
    let app = App::new(pool.clone()).await;
    let list = "/api/v1/applications";
    let read_only = common::new_token();
    let id = common::seed_user(
        &pool,
        "gita",
        &["ADMIN"],
        Some((&read_only, &["apps:read"])),
    )
    .await;
    assert_eq!(
        app.bearer(Method::GET, list, Some(&read_only), Value::Null)
            .await
            .status,
        StatusCode::OK
    );
    let r = app
        .bearer(
            Method::POST,
            list,
            Some(&read_only),
            orders_app(&["USER", "APPROVER"]),
        )
        .await;
    assert_eq!(
        r.status,
        StatusCode::FORBIDDEN,
        "scope limits an ADMIN token: {}",
        r.text
    );

    // Roles limit tokens too: losing the role removes the permission on the next request.
    let writer = common::new_token();
    common::add_token(&pool, id, &writer, &["apps:read", "apps:write"], None).await;
    let roles = RoleStore::new(pool.clone());
    roles
        .grant_platform("gita", PlatformRole::Auditor, &AuditActor::named("test"))
        .await
        .unwrap();
    roles
        .revoke_platform("gita", PlatformRole::Admin, &AuditActor::named("test"))
        .await
        .unwrap();
    let r = app
        .bearer(
            Method::POST,
            list,
            Some(&writer),
            orders_app(&["USER", "APPROVER"]),
        )
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN, "{}", r.text);
    assert_eq!(
        app.bearer(Method::GET, list, Some(&writer), Value::Null)
            .await
            .status,
        StatusCode::OK
    );

    // Expired, revoked, unknown, malformed tokens and tokens of disabled users: 401.
    let expired = common::new_token();
    common::add_token(&pool, id, &expired, &["apps:read"], Some(-1)).await;
    let revoked = common::new_token();
    let revoked_id = common::add_token(&pool, id, &revoked, &["apps:read"], None).await;
    sqlx::query("update api_tokens set revoked_at = now() where id = $1")
        .bind(revoked_id)
        .execute(&pool)
        .await
        .unwrap();
    for bad in [
        expired.as_str(),
        revoked.as_str(),
        &common::new_token(),
        "not-a-token",
        &TOKEN.to_uppercase().replace("RPX_", "rpx_x"),
    ] {
        let r = app.bearer(Method::GET, list, Some(bad), Value::Null).await;
        assert_eq!(r.status, StatusCode::UNAUTHORIZED, "{bad}: {}", r.text);
    }
    UserStore::new(pool.clone())
        .set_status("gita", UserStatus::Disabled, "test")
        .await
        .unwrap();
    assert_eq!(
        app.bearer(Method::GET, list, Some(&writer), Value::Null)
            .await
            .status,
        StatusCode::UNAUTHORIZED
    );

    // A bad bearer token never falls back to a valid session cookie.
    app.user("hana", &[PlatformRole::Admin]).await;
    let hana = app.login("hana").await;
    let req = Request::get(list)
        .header(header::AUTHORIZATION, "Bearer rpx_bogus")
        .header(
            header::COOKIE,
            format!("{SESSION_COOKIE}={}", hana.token.expose()),
        )
        .body(Body::empty())
        .unwrap();
    assert_eq!(app.send(req).await.status, StatusCode::UNAUTHORIZED);

    // Only the hash is stored; nothing in the audit trail carries a token value.
    let stored: i64 = sqlx::query_scalar(
        "select count(*) from api_tokens where token_hash = $1 or token_hash like 'rpx_%'",
    )
    .bind(&writer)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(stored, 0);
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn tokens_are_created_from_a_session_and_shown_once(pool: PgPool) {
    let app = App::new(pool.clone()).await;
    app.user("indra", &[PlatformRole::Developer]).await;
    app.user("joko", &[]).await;
    let indra = app.login("indra").await;
    let tokens = "/api/v1/auth/tokens";

    // CSRF applies to cookie-authenticated token creation.
    let no_csrf = app
        .session(Method::POST, tokens, &indra, false, json!({ "name": "ci" }))
        .await;
    assert_eq!(no_csrf.status, StatusCode::FORBIDDEN);
    assert_eq!(no_csrf.code(), "csrf_failed");
    // Scopes may not exceed the user's roles.
    let too_much = app
        .session(
            Method::POST,
            tokens,
            &indra,
            true,
            json!({ "name": "ci", "scopes": ["roles:manage"] }),
        )
        .await;
    assert_eq!(too_much.status, StatusCode::FORBIDDEN, "{}", too_much.text);
    let bad_lifetime = app
        .session(
            Method::POST,
            tokens,
            &indra,
            true,
            json!({ "name": "ci", "expires_in_days": 366 }),
        )
        .await;
    assert_eq!(bad_lifetime.status, StatusCode::BAD_REQUEST);

    let created = app
        .session(
            Method::POST,
            tokens,
            &indra,
            true,
            json!({ "name": "ci-deploy" }),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.text);
    let body = created.json();
    let secret = body["token"].as_str().unwrap().to_owned();
    assert!(secret.starts_with("rpx_") && secret.len() == 68);
    // Everything the roles allow, plus `data:api` (application REST APIs), which every user has.
    assert_eq!(
        body["info"]["scopes"],
        json!(["apps:read", "apps:write", "data:api", "ai:generate"])
    );
    assert!(body["info"]["expires_at"].is_string(), "90 days by default");
    let token_id = body["info"]["id"].as_str().unwrap().to_owned();

    // The new token works for the API, but cannot mint more tokens.
    assert_eq!(
        app.bearer(
            Method::GET,
            "/api/v1/applications",
            Some(&secret),
            Value::Null
        )
        .await
        .status,
        StatusCode::OK
    );
    let minted = app
        .bearer(
            Method::POST,
            tokens,
            Some(&secret),
            json!({ "name": "more" }),
        )
        .await;
    assert_eq!(minted.status, StatusCode::FORBIDDEN);

    // Listing never shows the secret again.
    let listed = app
        .session(Method::GET, tokens, &indra, false, Value::Null)
        .await;
    assert_eq!(listed.status, StatusCode::OK);
    assert!(listed.text.contains("ci-deploy") && !listed.text.contains(&secret));

    // Users without a platform role get `data:api` only; nobody sees others' tokens.
    let joko = app.login("joko").await;
    let r = app
        .session(
            Method::POST,
            tokens,
            &joko,
            true,
            json!({ "name": "x", "scopes": ["apps:read"] }),
        )
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    let r = app
        .session(Method::POST, tokens, &joko, true, json!({ "name": "x" }))
        .await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    assert_eq!(r.json()["info"]["scopes"], json!(["data:api"]));
    let joko_token = r.json()["token"].as_str().unwrap().to_owned();
    let r = app
        .bearer(
            Method::GET,
            "/api/v1/applications",
            Some(&joko_token),
            Value::Null,
        )
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    let r = app
        .session(
            Method::DELETE,
            &format!("{tokens}/{token_id}"),
            &joko,
            true,
            Value::Null,
        )
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);

    // Revocation is immediate.
    let r = app
        .session(
            Method::DELETE,
            &format!("{tokens}/{token_id}"),
            &indra,
            true,
            Value::Null,
        )
        .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    assert_eq!(
        app.bearer(
            Method::GET,
            "/api/v1/applications",
            Some(&secret),
            Value::Null
        )
        .await
        .status,
        StatusCode::UNAUTHORIZED
    );

    let created = audit(&pool, "api_token_create").await;
    assert_eq!(created.len(), 2, "indra's and joko's");
    assert!(
        created
            .iter()
            .any(|c| (c.1.as_str(), c.2) == ("indra", true))
    );
    assert_eq!(audit(&pool, "api_token_revoke").await.len(), 1);
    let leaked: i64 = sqlx::query_scalar(
        "select count(*) from audit_logs where coalesce(old_data::text, '') || coalesce(new_data::text, '') like '%' || $1 || '%'",
    )
    .bind(&secret[4..])
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(leaked, 0, "token value written to the audit trail");
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn the_builder_session_uses_the_platform_api_with_csrf(pool: PgPool) {
    let app = App::new(pool.clone()).await;
    app.user("kirana", &[PlatformRole::Developer]).await;
    app.user("lintang", &[]).await;
    let kirana = app.login("kirana").await;
    let list = "/api/v1/applications";

    let r = app
        .session(Method::GET, list, &kirana, false, Value::Null)
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let r = app
        .session(
            Method::POST,
            list,
            &kirana,
            false,
            orders_app(&["USER", "APPROVER"]),
        )
        .await;
    assert_eq!(r.code(), "csrf_failed");
    let r = app
        .session(
            Method::POST,
            list,
            &kirana,
            true,
            orders_app(&["USER", "APPROVER"]),
        )
        .await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);

    // Signed in without a platform role: 403, and `/auth/session` tells the UI why.
    let lintang = app.login("lintang").await;
    let r = app
        .session(Method::GET, list, &lintang, false, Value::Null)
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    let me = app
        .session(
            Method::GET,
            "/api/v1/auth/session",
            &lintang,
            false,
            Value::Null,
        )
        .await;
    assert_eq!(me.json()["platform_roles"], json!([]));
    let me = app
        .session(
            Method::GET,
            "/api/v1/auth/session",
            &kirana,
            false,
            Value::Null,
        )
        .await;
    assert_eq!(me.json()["platform_roles"], json!(["DEVELOPER"]));
}
