//! Oracle datasources end to end (Phase 5 Session 30, E05-010, ADR-0041): an application with a
//! read-only Oracle datasource publishes against the Oracle catalogue and serves report, chart,
//! KPI and list-of-values rows from Oracle; nothing may write to it. Runs when `ORACLE_URL` and
//! `DATABASE_URL` are set; CI starts Oracle Database Free and PostgreSQL for it.
#![allow(clippy::unwrap_used, clippy::expect_used)]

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

const API: &str = "/api/v1/runtime/apps/ebs";

fn oracle_url() -> Option<String> {
    let url = std::env::var("ORACLE_URL").ok();
    if url.is_none() {
        eprintln!("ORACLE_URL is not set; skipping the Oracle datasource tests");
    }
    url
}

/// `rxs_suppliers` and `rxs_invoices` in the Oracle test schema, once per process.
fn oracle_tables(url: &str) {
    static DONE: std::sync::OnceLock<()> = std::sync::OnceLock::new();
    DONE.get_or_init(|| {
        let rest = url.strip_prefix("oracle://").unwrap();
        let (credentials, address) = rest.rsplit_once('@').unwrap();
        let (user, password) = credentials.split_once(':').unwrap();
        let config = oracledb::Config::default()
            .set_credentials(user, password)
            .set_connect_string(address)
            .unwrap();
        let conn = oracledb::connect(config).unwrap();
        let _ = conn.execute("drop table rxs_invoices purge", &[]);
        let _ = conn.execute("drop table rxs_suppliers purge", &[]);
        for sql in [
            "create table rxs_suppliers (vendor_id number(10) primary key, vendor_name varchar2(50) not null)",
            "insert into rxs_suppliers values (1, 'Sumber Makmur')",
            "insert into rxs_suppliers values (2, 'Kudus Jaya')",
            "create table rxs_invoices (invoice_id number(10) primary key, invoice_num varchar2(20) not null,
                vendor_id number(10) not null references rxs_suppliers, amount number(14,2) not null,
                invoice_date date not null)",
            "insert into rxs_invoices values (1, 'INV-001', 1, 100.50, date '2026-12-01')",
            "insert into rxs_invoices values (2, 'INV-002', 2, 200.00, date '2026-12-02')",
            "insert into rxs_invoices values (3, 'INV-003', 1, 300.25, date '2026-12-03')",
        ] {
            conn.execute(sql, &[]).unwrap();
        }
        conn.commit().unwrap();
    });
}

fn definition() -> Value {
    json!({
        "schema_version": "1.8",
        "application": {
            "id": "app_ebs", "name": "EBS", "slug": "ebs", "version": "0.1.0",
            "security": { "authentication": false }
        },
        "datasources": { "ebs": { "type": "oracle", "connection_secret": "RUSTAPEX_DB_EBS" } },
        "pages": [ {
            "id": "invoices", "page_number": 10, "name": "Invoices", "path": "/",
            "regions": [
                { "id": "filters", "type": "region", "items": [
                    { "name": "vendor", "type": "select", "lov": { "datasource": "ebs",
                        "table": "rxs_suppliers", "value_column": "vendor_id", "label_column": "vendor_name" } }
                ] },
                { "id": "invoice_list", "type": "report",
                  "source": { "datasource": "ebs", "table": "rxs_invoices",
                              "columns": ["invoice_num", "vendor_id", "amount", "invoice_date"],
                              "order_by": [ { "column": "invoice_num" } ] } },
                { "id": "with_names", "type": "report",
                  "source": { "datasource": "ebs", "query": { "type": "sql", "dialect": "oracle",
                      "statement": "select i.invoice_num, s.vendor_name, i.amount from rxs_invoices i join rxs_suppliers s on s.vendor_id = i.vendor_id where :P10_VENDOR is null or i.vendor_id = :P10_VENDOR" },
                      "order_by": [ { "column": "invoice_num" } ] } },
                { "id": "by_vendor", "type": "chart", "title": "By vendor",
                  "source": { "datasource": "ebs", "query": { "type": "query_builder",
                      "source": { "table": "rxs_invoices" }, "select": ["vendor_id"], "group_by": ["vendor_id"],
                      "aggregates": [ { "function": "sum", "column": "amount", "as": "total" } ] },
                      "order_by": [ { "column": "vendor_id" } ] },
                  "chart": { "type": "bar", "label_column": "vendor_id", "value_columns": ["total"] } },
                { "id": "count", "type": "kpi", "title": "Invoices",
                  "source": { "datasource": "ebs", "query": { "type": "query_builder",
                      "source": { "table": "rxs_invoices" }, "select": [],
                      "aggregates": [ { "function": "count", "as": "invoices" } ] } },
                  "kpi": { "value_column": "invoices" } }
            ]
        } ]
    })
}

struct App {
    router: Router,
}

impl App {
    async fn new(pool: PgPool, url: &str) -> Self {
        let secrets = StaticSecrets::new([("RUSTAPEX_DB_EBS", url.to_owned())]);
        Self {
            router: router(AppState::with_secrets(
                common::seeded(pool).await,
                Arc::new(secrets),
            )),
        }
    }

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

    async fn get(&self, uri: &str) -> Value {
        let (s, b) = self.call(Method::GET, uri, Value::Null).await;
        assert_eq!(s, StatusCode::OK, "{uri}: {b}");
        b
    }
}

fn cells(reply: &Value) -> Vec<String> {
    reply["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            row.as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_owned))
                .collect::<Vec<_>>()
                .join("|")
        })
        .collect()
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn reports_charts_kpis_and_lists_read_oracle(pool: PgPool) {
    let Some(url) = oracle_url() else { return };
    oracle_tables(&url);
    let app = App::new(pool, &url).await;
    let (s, b) = app
        .call(Method::POST, "/api/v1/applications", definition())
        .await;
    assert_eq!(s, StatusCode::CREATED, "{b}");
    // Publishing checks every table and column against the Oracle catalogue.
    let (s, b) = app
        .call(
            Method::POST,
            "/api/v1/applications/ebs/publish",
            Value::Null,
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{b}");

    let list = app
        .get(&format!(
            "{API}/regions/invoice_list/rows?sort=-amount&total=true"
        ))
        .await;
    assert_eq!(
        list["columns"],
        json!(["invoice_num", "vendor_id", "amount", "invoice_date"])
    );
    assert_eq!(list["total"], json!(3));
    assert_eq!(
        cells(&list),
        [
            "INV-003|1|300.25|2026-12-03T00:00:00.000000000",
            "INV-002|2|200|2026-12-02T00:00:00.000000000",
            "INV-001|1|100.5|2026-12-01T00:00:00.000000000"
        ]
    );
    let filtered = app
        .get(&format!(
            "{API}/regions/invoice_list/rows?filter=vendor_id:eq:1&q=inv-00"
        ))
        .await;
    assert_eq!(cells(&filtered).len(), 2);

    let named = app.get(&format!("{API}/regions/with_names/rows")).await;
    assert_eq!(
        cells(&named),
        [
            "INV-001|Sumber Makmur|100.5",
            "INV-002|Kudus Jaya|200",
            "INV-003|Sumber Makmur|300.25"
        ]
    );

    let chart = app.get(&format!("{API}/regions/by_vendor/rows")).await;
    assert_eq!(cells(&chart), ["1|400.75", "2|200"]);
    let kpi = app.get(&format!("{API}/regions/count/rows")).await;
    assert_eq!(cells(&kpi), ["3"]);

    let lov = app
        .get(&format!(
            "{API}/page/lov?path=/&item=P10_VENDOR&search=kudus"
        ))
        .await;
    assert_eq!(
        lov["entries"],
        json!([ { "value": 2, "label": "Kudus Jaya" } ])
    );
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn nothing_writes_to_oracle(pool: PgPool) {
    let Some(url) = oracle_url() else { return };
    oracle_tables(&url);
    let app = App::new(pool, &url).await;

    let mut with_form = definition();
    with_form["pages"][0]["regions"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "id": "edit", "type": "form",
            "source": { "datasource": "ebs", "table": "rxs_suppliers", "primary_key": "vendor_id" },
            "items": [ { "name": "name", "type": "text", "source": "vendor_name" } ],
            "buttons": [ { "name": "SAVE", "label": "Save", "action": "submit" } ]
        }));
    let (s, b) = app
        .call(Method::POST, "/api/v1/applications", with_form)
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{b}");
    assert!(b.to_string().contains("read-only"), "{b}");

    // A table the Oracle user cannot see fails the publish, like on PostgreSQL.
    let mut missing = definition();
    missing["pages"][0]["regions"][1]["source"]["table"] = json!("no_such_table");
    let (s, b) = app
        .call(Method::POST, "/api/v1/applications", missing)
        .await;
    assert_eq!(s, StatusCode::CREATED, "{b}");
    let (s, b) = app
        .call(
            Method::POST,
            "/api/v1/applications/ebs/publish",
            Value::Null,
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{b}");
    assert!(
        b.to_string().contains("regions[invoice_list]/source/table"),
        "{b}"
    );

    // The generator makes forms, so it refuses an Oracle datasource.
    let (s, b) = app
        .call(
            Method::POST,
            "/api/v1/applications/ebs/generate",
            json!({ "datasource": "ebs", "table": "rxs_suppliers" }),
        )
        .await;
    assert!(
        s == StatusCode::BAD_REQUEST || s == StatusCode::UNPROCESSABLE_ENTITY,
        "{s}: {b}"
    );
    assert!(b.to_string().contains("read-only"), "{b}");
}
