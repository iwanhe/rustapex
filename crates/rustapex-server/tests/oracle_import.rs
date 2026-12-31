//! The application imported from the synthetic APEX export (E13-003, Phase 5 acceptance): it
//! validates, publishes against the Oracle catalogue, its pages open, and its chart and list of
//! values read Oracle. Runs when `ORACLE_URL` and `DATABASE_URL` are set.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::Path;
use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use http_body_util::BodyExt;
use rustapex_server::{AppState, StaticSecrets, router};
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;

mod common;
use common::TOKEN;

const API: &str = "/api/v1/runtime/apps/assets";

fn oracle_url() -> Option<String> {
    let url = std::env::var("ORACLE_URL").ok();
    if url.is_none() {
        eprintln!("ORACLE_URL is not set; skipping the APEX import test");
    }
    url
}

/// The sample's `assets` and `locations` tables in the Oracle test schema.
fn oracle_tables(url: &str) {
    let rest = url.strip_prefix("oracle://").unwrap();
    let (credentials, address) = rest.rsplit_once('@').unwrap();
    let (user, password) = credentials.split_once(':').unwrap();
    let config = oracledb::Config::default()
        .set_credentials(user, password)
        .set_connect_string(address)
        .unwrap();
    let conn = oracledb::connect(config).unwrap();
    let _ = conn.execute("drop table assets purge", &[]);
    let _ = conn.execute("drop table locations purge", &[]);
    for sql in [
        "create table locations (code varchar2(10) primary key, name varchar2(100) not null)",
        "insert into locations values ('KDS', 'Kudus')",
        "insert into locations values ('SMG', 'Semarang')",
        "create table assets (asset_no varchar2(20) primary key, name varchar2(100) not null,
            location varchar2(10) references locations, cost number(14,2), status varchar2(20),
            department varchar2(20), purchased date, notes varchar2(400))",
        "insert into assets values ('A-1', 'Forklift', 'KDS', 125000000, 'IN_USE', 'OPS', date '2026-01-10', null)",
        "insert into assets values ('A-2', 'Generator', 'SMG', 80000000, 'IN_USE', 'OPS', date '2026-02-10', null)",
        "insert into assets values ('A-3', 'Laptop', 'KDS', 15000000, 'REPAIR', 'IT', date '2026-03-10', null)",
    ] {
        conn.execute(sql, &[]).unwrap();
    }
    conn.commit().unwrap();
}

struct App {
    router: Router,
}

impl App {
    async fn call(&self, method: Method, uri: &str, body: Value) -> (StatusCode, Value) {
        let req = Request::builder()
            .method(method)
            .uri(uri)
            .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(if body.is_null() {
                Body::empty()
            } else {
                Body::from(body.to_string())
            })
            .unwrap();
        let res = self.router.clone().oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn the_imported_sample_publishes_and_its_pages_open(pool: PgPool) {
    let Some(url) = oracle_url() else { return };
    oracle_tables(&url);
    let sample = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/apex/f100.sql");
    let (_, imported) =
        rustapex_apex::import_path(&sample, &rustapex_apex::ImportOptions::default()).unwrap();
    // The runtime here has no signed-in application user, so the test opens the pages
    // anonymously; the imported draft itself keeps sign-in on.
    let mut document = imported.document.clone();
    assert_eq!(document["application"]["security"]["authentication"], true);
    document["application"]["security"]["authentication"] = json!(false);

    let secrets = StaticSecrets::new([("RUSTAPEX_DB_APEX", url.clone())]);
    let app = App {
        router: router(AppState::with_secrets(
            common::seeded(pool).await,
            Arc::new(secrets),
        )),
    };
    let (s, b) = app
        .call(Method::POST, "/api/v1/applications", document)
        .await;
    assert_eq!(s, StatusCode::CREATED, "{b}");
    let (s, b) = app
        .call(
            Method::POST,
            "/api/v1/applications/assets/publish",
            Value::Null,
        )
        .await;
    assert_eq!(
        s,
        StatusCode::OK,
        "publish checks the imported tables and queries against Oracle: {b}"
    );

    for path in ["/", "/assets", "/status"] {
        let (s, b) = app
            .call(Method::GET, &format!("{API}/page?path={path}"), Value::Null)
            .await;
        assert_eq!(s, StatusCode::OK, "{path}: {b}");
    }
    // The page that an authorization scheme guarded is a role's page now.
    let (s, _) = app
        .call(Method::GET, &format!("{API}/page?path=/asset"), Value::Null)
        .await;
    assert_ne!(s, StatusCode::OK);

    let (s, chart) = app
        .call(
            Method::GET,
            &format!("{API}/regions/assets_by_status/rows?sort=status"),
            Value::Null,
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{chart}");
    assert_eq!(
        chart["rows"],
        json!([["IN_USE", "2"], ["REPAIR", "1"]]),
        "Oracle NUMBER values come as decimal text"
    );
    let (s, lov) = app
        .call(
            Method::GET,
            &format!("{API}/page/lov?path=/assets&item=P10_LOCATION&search=kud"),
            Value::Null,
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{lov}");
    assert_eq!(
        lov["entries"],
        json!([ { "value": "KDS", "label": "Kudus" } ])
    );
}
