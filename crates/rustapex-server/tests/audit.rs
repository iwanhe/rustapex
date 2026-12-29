//! The audit viewer API (E07-013): who may read it, filters, paging and the CSV export.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use http_body_util::BodyExt;
use rustapex_server::{AppState, router};
use serde_json::{Value, json};
use sqlx::PgPool;
use time::OffsetDateTime;
use time::macros::datetime;
use tower::ServiceExt;
use uuid::Uuid;

mod common;
use common::TOKEN;

struct Reply {
    status: StatusCode,
    headers: axum::http::HeaderMap,
    text: String,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_str(&self.text).unwrap_or(Value::Null)
    }
}

struct Api {
    router: Router,
    pool: PgPool,
}

impl Api {
    async fn new(pool: PgPool) -> Self {
        Self {
            router: router(AppState::new(common::seeded(pool.clone()).await)),
            pool,
        }
    }

    async fn get(&self, uri: &str, token: Option<&str>) -> Reply {
        let mut req = Request::get(uri);
        if let Some(t) = token {
            req = req.header(header::AUTHORIZATION, format!("Bearer {t}"));
        }
        let res = self
            .router
            .clone()
            .oneshot(req.body(Body::empty()).unwrap())
            .await
            .unwrap();
        let status = res.status();
        let headers = res.headers().clone();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        Reply {
            status,
            headers,
            text: String::from_utf8(bytes.to_vec()).unwrap(),
        }
    }

    async fn application(&self, slug: &str) -> Uuid {
        let id = Uuid::now_v7();
        sqlx::query(
            "insert into applications (id, workspace_id, app_key, name, slug)
             values ($1, (select id from workspaces where slug = 'default'), $2, $2, $2)",
        )
        .bind(id)
        .bind(slug)
        .execute(&self.pool)
        .await
        .unwrap();
        id
    }

    #[allow(clippy::too_many_arguments)]
    async fn entry(
        &self,
        at: OffsetDateTime,
        app: Option<Uuid>,
        actor: &str,
        action: &str,
        object_type: &str,
        object_id: &str,
        new_data: Value,
    ) -> Uuid {
        let id = Uuid::now_v7();
        sqlx::query(
            "insert into audit_logs
                (id, application_id, actor, action, object_type, object_id, new_data,
                 ip_address, created_at)
             values ($1, $2, $3, $4, $5, $6, $7, '203.0.113.7', $8)",
        )
        .bind(id)
        .bind(app)
        .bind(actor)
        .bind(action)
        .bind(object_type)
        .bind(object_id)
        .bind(new_data)
        .bind(at)
        .execute(&self.pool)
        .await
        .unwrap();
        id
    }
}

/// Seeds three applications' worth of history on two days.
async fn history(api: &Api) {
    let orders = api.application("orders").await;
    let hr = api.application("hr").await;
    api.entry(
        datetime!(2026-12-27 09:00 UTC),
        Some(orders),
        "alice",
        "publish",
        "application",
        "orders",
        json!({ "revision": 1 }),
    )
    .await;
    api.entry(
        datetime!(2026-12-28 08:00 UTC),
        Some(orders),
        "rina",
        "workflow_approve",
        "workflow_instance",
        "PR-1",
        json!({ "comment": "ok" }),
    )
    .await;
    api.entry(
        datetime!(2026-12-28 23:59 UTC),
        Some(hr),
        "alice",
        "update",
        "row",
        "42",
        json!({ "salary": "secret" }),
    )
    .await;
    api.entry(
        datetime!(2026-12-29 00:00 UTC),
        None,
        "bob",
        "login_failed",
        "security",
        "bob",
        json!({ "reason": "invalid_password" }),
    )
    .await;
}

fn actions(r: &Reply) -> Vec<String> {
    r.json()["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["action"].as_str().unwrap().to_owned())
        .collect()
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn auditors_and_admins_read_the_trail_others_cannot(pool: PgPool) {
    let api = Api::new(pool.clone()).await;
    history(&api).await;
    let auditor = common::new_token();
    let dev = common::new_token();
    let app_user = common::new_token();
    let all = [
        "apps:read",
        "apps:write",
        "roles:manage",
        "webhooks:manage",
        "audit:read",
    ];
    common::seed_user(&pool, "auditor", &["AUDITOR"], Some((&auditor, &all))).await;
    common::seed_user(&pool, "dev", &["DEVELOPER"], Some((&dev, &all))).await;
    // An application user has no platform role: no platform permission at all.
    common::seed_user(&pool, "agus", &[], Some((&app_user, &all))).await;
    // An ADMIN token without the scope cannot read either.
    let narrow = common::new_token();
    let admin: Uuid = sqlx::query_scalar("select id from platform_users where username = $1")
        .bind(common::ADMIN_USER)
        .fetch_one(&pool)
        .await
        .unwrap();
    common::add_token(&pool, admin, &narrow, &["apps:read"], None).await;

    for uri in ["/api/v1/audit", "/api/v1/audit/export"] {
        assert_eq!(api.get(uri, None).await.status, StatusCode::UNAUTHORIZED);
        for token in [&dev, &app_user, &narrow] {
            let r = api.get(uri, Some(token)).await;
            assert_eq!(r.status, StatusCode::FORBIDDEN, "{uri}: {}", r.text);
        }
        for token in [auditor.as_str(), TOKEN] {
            assert_eq!(
                api.get(uri, Some(token)).await.status,
                StatusCode::OK,
                "{uri}"
            );
        }
    }
    let r = api.get("/api/v1/audit", Some(&auditor)).await;
    let entries = r.json()["entries"].as_array().unwrap().clone();
    let newest = &entries[0];
    assert!(entries.len() >= 4);
    assert!(
        entries
            .iter()
            .any(|e| e["action"] == "access_denied" && e["actor"] == "dev"),
        "the refusals above are in the trail"
    );
    let seeded: Vec<&Value> = entries
        .iter()
        .filter(|e| e["ip_address"] == "203.0.113.7")
        .collect();
    assert_eq!(seeded[0]["action"], "login_failed");
    assert_eq!(seeded[0]["application"], Value::Null);
    assert_eq!(seeded[1]["application"], "hr");
    assert_eq!(seeded[1]["new_data"]["salary"], "secret");
    assert!(newest["created_at"].as_str().unwrap().ends_with('Z'));
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn filters_narrow_the_trail(pool: PgPool) {
    let api = Api::new(pool).await;
    history(&api).await;
    let q = |s: &str| format!("/api/v1/audit?{s}");
    let get = |s: String| {
        let api = &api;
        async move { api.get(&s, Some(TOKEN)).await }
    };
    assert_eq!(
        actions(&get(q("application=orders")).await),
        ["workflow_approve", "publish"]
    );
    assert_eq!(actions(&get(q("actor=alice")).await), ["update", "publish"]);
    assert_eq!(
        actions(&get(q("action=login_failed")).await),
        ["login_failed"]
    );
    assert_eq!(actions(&get(q("object_type=row")).await), ["update"]);
    // A date is a whole UTC day, `to` included.
    assert_eq!(
        actions(&get(q("from=2026-12-28&to=2026-12-28")).await),
        ["update", "workflow_approve"]
    );
    assert_eq!(
        actions(&get(q("from=2026-12-28T12:00:00Z&to=2026-12-29T00:00:00Z")).await),
        ["update"],
        "an RFC 3339 `to` is excluded"
    );
    assert_eq!(
        actions(&get(q("application=orders&actor=alice")).await),
        ["publish"]
    );
    assert!(actions(&get(q("actor=nobody")).await).is_empty());
    // Blank filters are no filters.
    assert_eq!(
        actions(&get(q("application=&actor=&action=login_failed&from=&to=")).await),
        ["login_failed"]
    );

    for (query, status) in [
        ("from=yesterday", StatusCode::BAD_REQUEST),
        ("to=2026-13-01", StatusCode::BAD_REQUEST),
        ("from=2026-12-29&to=2026-12-27", StatusCode::BAD_REQUEST),
        ("before=not-an-id", StatusCode::BAD_REQUEST),
        ("sort=actor", StatusCode::BAD_REQUEST),
        ("application=nope", StatusCode::NOT_FOUND),
    ] {
        let r = get(q(query)).await;
        assert_eq!(r.status, status, "{query}: {}", r.text);
    }
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn pages_continue_with_next_before(pool: PgPool) {
    let api = Api::new(pool).await;
    history(&api).await;
    let first = api
        .get("/api/v1/audit?object_type=row&limit=1", Some(TOKEN))
        .await;
    assert_eq!(first.json()["next_before"], Value::Null, "one row, no more");
    let mut seen = Vec::new();
    let mut before: Option<String> = None;
    loop {
        let uri = match &before {
            Some(b) => format!("/api/v1/audit?from=2026-12-27&to=2026-12-29&limit=1&before={b}"),
            None => "/api/v1/audit?from=2026-12-27&to=2026-12-29&limit=1".to_owned(),
        };
        let r = api.get(&uri, Some(TOKEN)).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.text);
        seen.extend(actions(&r));
        match r.json()["next_before"].as_str() {
            Some(b) => before = Some(b.to_owned()),
            None => break,
        }
    }
    assert_eq!(
        seen,
        ["login_failed", "update", "workflow_approve", "publish"]
    );
    let r = api.get("/api/v1/audit?limit=100000", Some(TOKEN)).await;
    assert_eq!(r.status, StatusCode::OK, "limits are clamped, not refused");
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn exports_are_csv_formula_safe_and_audited(pool: PgPool) {
    let api = Api::new(pool.clone()).await;
    history(&api).await;
    api.entry(
        datetime!(2026-12-28 10:00 UTC),
        None,
        "=HYPERLINK(\"https://evil.test\",\"x\")",
        "login_failed",
        "security",
        "+cmd|' /C calc'!A0",
        json!({ "reason": "invalid_password" }),
    )
    .await;

    let r = api
        .get(
            "/api/v1/audit/export?action=login_failed&from=2026-12-28",
            Some(TOKEN),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(r.headers[header::CONTENT_TYPE], "text/csv; charset=utf-8");
    let disposition = r.headers[header::CONTENT_DISPOSITION].to_str().unwrap();
    assert!(disposition.starts_with("attachment; filename=\"rustapex-audit-"));
    assert_eq!(r.headers["x-rustapex-truncated"], "false");
    let lines: Vec<&str> = r.text.split("\r\n").filter(|l| !l.is_empty()).collect();
    assert_eq!(
        lines[0],
        "created_at,application,actor,actor_id,action,object_type,object_id,ip_address,correlation_id,old_data,new_data,id"
    );
    assert_eq!(lines.len(), 3, "{}", r.text);
    assert!(
        lines[1].starts_with("2026-12-29T00:00:00Z,,bob,,login_failed,security,bob,203.0.113.7,")
    );
    assert!(
        lines[2].contains("\"'=HYPERLINK(\"\"https://evil.test\"\",\"\"x\"\")\""),
        "{}",
        lines[2]
    );
    assert!(lines[2].contains(",'+cmd|' /C calc'!A0,"), "{}", lines[2]);
    assert!(
        lines[2].contains("\"{\"\"reason\"\":\"\"invalid_password\"\"}\""),
        "{}",
        lines[2]
    );

    let (actor, detail): (String, Value) =
        sqlx::query_as("select actor, new_data from audit_logs where action = 'audit_exported'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(actor, common::ADMIN_USER);
    assert_eq!(detail["rows"], 2);
    assert_eq!(detail["truncated"], false);
    assert_eq!(detail["filters"]["action"], "login_failed");
    assert_eq!(detail["filters"]["from"], "2026-12-28");

    let r = api
        .get(
            "/api/v1/audit/export?before=00000000-0000-0000-0000-000000000000",
            Some(TOKEN),
        )
        .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    let r = api
        .get("/api/v1/audit/export?application=orders", Some(TOKEN))
        .await;
    assert_eq!(
        r.text.split("\r\n").filter(|l| !l.is_empty()).count(),
        3,
        "{}",
        r.text
    );
}
