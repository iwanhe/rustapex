//! Reports, lists of values, aggregates and row rules on a real Oracle Database (E05-010,
//! ADR-0041). Runs when `ORACLE_URL` is set; CI starts Oracle Database Free for it.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use rust_decimal::Decimal;
use rustapex_data::{
    Filter, FilterOp, LovAccess, LovScope, ParamSource, ReportAccess, ReportRequest, RowCondition,
    RowOperator, RowRule, RowScope, SortSpec, bind_values, render_query,
};
use rustapex_db::{DatabaseAdapter, QueryRequest, TableRef, Value};
use rustapex_db_oracle::{OracleAdapter, OracleSettings};
use rustapex_metadata::model::{Page, Query, QuerySource, TableSource};
use serde_json::json;

fn settings() -> Option<OracleSettings> {
    let Ok(url) = std::env::var("ORACLE_URL") else {
        eprintln!("ORACLE_URL is not set; skipping the Oracle tests");
        return None;
    };
    Some(OracleSettings::from_url(&url).expect("ORACLE_URL"))
}

/// Creates `rx_invoices` with 120 rows over three vendors, once per process.
fn setup(s: &OracleSettings) {
    static DONE: std::sync::OnceLock<()> = std::sync::OnceLock::new();
    DONE.get_or_init(|| {
        let config = oracledb::Config::default()
            .set_credentials(&s.user, &s.password)
            .set_connect_string(&s.connect_string)
            .unwrap();
        let conn = oracledb::connect(config).unwrap();
        let _ = conn.execute("drop table rx_invoices purge", &[]);
        let _ = conn.execute("drop table rx_vendors purge", &[]);
        for sql in [
            "create table rx_vendors (vendor_id number(10) primary key, vendor_name varchar2(50) not null, region varchar2(10) not null)",
            "insert into rx_vendors values (1, 'Sumber Makmur', 'JATENG')",
            "insert into rx_vendors values (2, 'Kudus Jaya', 'JATENG')",
            "insert into rx_vendors values (3, 'Batavia Prima', 'DKI')",
            "create table rx_invoices (
                invoice_id   number(10) primary key,
                invoice_num  varchar2(20) not null,
                vendor_id    number(10) not null references rx_vendors,
                amount       number(14,2) not null,
                invoice_date date not null,
                note         clob
             )",
            "insert into rx_invoices
             select level, 'INV-' || lpad(level, 4, '0'), mod(level, 3) + 1, level * 10.5,
                    date '2026-01-01' + level, case when mod(level, 10) = 0 then 'Urgent 100%_done' end
               from dual connect by level <= 120",
        ] {
            conn.execute(sql, &[]).unwrap();
        }
        conn.commit().unwrap();
        // Read-only transactions refuse tables changed in the last seconds (ORA-01466).
        std::thread::sleep(std::time::Duration::from_secs(3));
    });
}

fn page() -> Page {
    serde_json::from_value(json!({
        "id": "invoices", "page_number": 10, "name": "Invoices", "path": "/invoices",
        "regions": [ { "id": "f", "type": "region", "items": [
            { "name": "vendor", "type": "select", "lov": { "static": [ { "value": "1", "label": "1" } ] } },
            { "name": "from", "type": "date" }
        ] } ]
    }))
    .unwrap()
}

async fn adapter() -> Option<OracleAdapter> {
    let s = settings()?;
    setup(&s);
    Some(OracleAdapter::new(s).unwrap())
}

fn decimal(v: &Value) -> Decimal {
    match v {
        Value::Decimal(d) => *d,
        Value::Int(n) => Decimal::from(*n),
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn table_reports_page_sort_filter_and_search() {
    let Some(db) = adapter().await else { return };
    let meta = db
        .describe_table(TableRef {
            schema: None,
            name: "rx_invoices",
        })
        .await
        .unwrap();
    let source: TableSource = serde_json::from_value(json!({
        "datasource": "ebs", "table": "rx_invoices",
        "columns": ["invoice_num", "vendor_id", "amount", "invoice_date", "note"],
        "order_by": [ { "column": "invoice_num" } ], "page_size": 25
    }))
    .unwrap();
    let report = ReportAccess::new(db.dialect(), &source, &meta, &[]).unwrap();

    let first = report
        .fetch(
            &db,
            &ReportRequest {
                page: 1,
                include_total: true,
                ..ReportRequest::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(first.rows.len(), 25);
    assert!(first.has_more);
    assert_eq!(first.total, Some(120));
    assert_eq!(first.rows[0][0], Value::Text("INV-0001".into()));

    let last = report
        .fetch(
            &db,
            &ReportRequest {
                page: 5,
                ..ReportRequest::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(last.rows.len(), 20);
    assert!(!last.has_more);
    assert_eq!(last.rows[19][0], Value::Text("INV-0120".into()));

    let sorted = report
        .fetch(
            &db,
            &ReportRequest {
                page: 1,
                page_size: Some(3),
                sort: vec![SortSpec {
                    column: "amount".into(),
                    descending: true,
                }],
                filters: vec![
                    Filter {
                        column: "vendor_id".into(),
                        op: FilterOp::Eq,
                        value: "2".into(),
                    },
                    Filter {
                        column: "invoice_date".into(),
                        op: FilterOp::Gte,
                        value: "2026-03-01".into(),
                    },
                    Filter {
                        column: "invoice_num".into(),
                        op: FilterOp::Contains,
                        value: "inv-0".into(),
                    },
                ],
                include_total: true,
                ..ReportRequest::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(sorted.rows[0][0], Value::Text("INV-0118".into()));
    assert_eq!(decimal(&sorted.rows[0][2]), Decimal::new(12390, 1));
    assert!(sorted.rows.iter().all(|r| r[1] == Value::Int(2)));
    assert_eq!(sorted.total, Some(20));

    // The search matches CLOB text too, and wildcards in it are literal.
    let found = report
        .fetch(
            &db,
            &ReportRequest {
                page: 1,
                search: Some("100%_D".into()),
                include_total: true,
                ..ReportRequest::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(found.total, Some(12));
    let none = report
        .fetch(
            &db,
            &ReportRequest {
                page: 1,
                search: Some("%_zz".into()),
                ..ReportRequest::default()
            },
        )
        .await
        .unwrap();
    assert!(none.rows.is_empty());

    // A filter value that is not a number of the column's type is refused, never sent as SQL.
    let bad = report
        .fetch(
            &db,
            &ReportRequest {
                page: 1,
                filters: vec![Filter {
                    column: "vendor_id".into(),
                    op: FilterOp::Eq,
                    value: "1 or 1=1".into(),
                }],
                ..ReportRequest::default()
            },
        )
        .await;
    assert!(bad.is_err());
}

#[tokio::test]
async fn query_reports_bind_page_items_per_occurrence() {
    let Some(db) = adapter().await else { return };
    let query: Query = serde_json::from_value(json!({
        "type": "sql", "dialect": "oracle",
        "statement": "select i.invoice_num, v.vendor_name, i.amount from rx_invoices i join rx_vendors v on v.vendor_id = i.vendor_id where (:P10_VENDOR is null or i.vendor_id = :P10_VENDOR) and i.invoice_date >= to_date(:P10_FROM, 'YYYY-MM-DD')"
    }))
    .unwrap();
    let rendered = render_query(db.dialect(), &page(), &query, &[]).unwrap();
    let described = db.describe_query(&rendered.sql).await.unwrap();
    let source: QuerySource = serde_json::from_value(json!({
        "datasource": "ebs", "query": query, "order_by": [ { "column": "invoice_num" } ]
    }))
    .unwrap();
    let report = ReportAccess::for_query(
        db.dialect(),
        &source,
        &rendered.sql,
        rendered.params.len(),
        &described.columns,
    )
    .unwrap();
    let params = bind_values(&rendered, &described.params, |p| match p {
        ParamSource::Item(name) if name == "vendor" => json!("3"),
        ParamSource::Item(name) if name == "from" => json!("2026-04-01"),
        _ => serde_json::Value::Null,
    })
    .unwrap();
    let rows = report
        .fetch_with(
            &db,
            &ReportRequest {
                page: 1,
                include_total: true,
                ..ReportRequest::default()
            },
            params,
        )
        .await
        .unwrap();
    assert_eq!(rows.columns, vec!["invoice_num", "vendor_name", "amount"]);
    assert_eq!(rows.total, Some(10));
    assert!(
        rows.rows
            .iter()
            .all(|r| r[1] == Value::Text("Batavia Prima".into()))
    );
}

#[tokio::test]
async fn aggregates_and_row_rules_render_for_oracle() {
    let Some(db) = adapter().await else { return };
    let chart: Query = serde_json::from_value(json!({
        "type": "query_builder", "source": { "table": "rx_invoices" },
        "select": ["vendor_id"], "group_by": ["vendor_id"],
        "aggregates": [ { "function": "count", "as": "invoices" }, { "function": "sum", "column": "amount", "as": "total" } ]
    }))
    .unwrap();
    // Only vendors 1 and 3 for this viewer.
    let rules = vec![RowRule {
        schema: None,
        table: "rx_invoices".into(),
        scope: RowScope::All,
        conditions: vec![RowCondition::equals(
            "vendor_id",
            vec!["1".into(), "3".into()],
        )],
    }];
    let rendered = render_query(db.dialect(), &page(), &chart, &rules).unwrap();
    let params = bind_values(
        &rendered,
        &vec!["VARCHAR2".to_owned(); rendered.params.len()],
        |p| match p {
            ParamSource::Constant(v) => v.to_json(),
            _ => serde_json::Value::Null,
        },
    )
    .unwrap();
    let result = db
        .query(QueryRequest::new(
            format!("{} order by 1", rendered.sql),
            params,
        ))
        .await
        .unwrap();
    let ids: Vec<Value> = result.rows.iter().map(|r| r[0].clone()).collect();
    assert_eq!(ids, vec![Value::Int(1), Value::Int(3)]);
    assert_eq!(decimal(&result.rows[0][1]), Decimal::from(40));

    // The same rule limits a SQL source, wherever the table is named.
    let sql: Query = serde_json::from_value(json!({
        "type": "sql", "dialect": "oracle",
        "statement": "select count(*) n from rx_invoices i where exists (select 1 from RX_INVOICES j where j.invoice_id = i.invoice_id)"
    }))
    .unwrap();
    let rendered = render_query(db.dialect(), &page(), &sql, &rules).unwrap();
    let params = bind_values(
        &rendered,
        &vec!["VARCHAR2".to_owned(); rendered.params.len()],
        |p| match p {
            ParamSource::Constant(v) => v.to_json(),
            _ => serde_json::Value::Null,
        },
    )
    .unwrap();
    let count = db
        .query(QueryRequest::new(rendered.sql, params))
        .await
        .unwrap();
    assert_eq!(decimal(&count.rows[0][0]), Decimal::from(80));
}

/// `not_in` and the null tests (E07-015, ADR-0047) on Oracle: one bind per condition.
#[tokio::test]
async fn row_rule_operators_render_for_oracle() {
    let Some(db) = adapter().await else { return };
    let chart: Query = serde_json::from_value(json!({
        "type": "query_builder", "source": { "table": "rx_invoices" },
        "select": ["vendor_id"], "group_by": ["vendor_id"],
        "aggregates": [ { "function": "count", "as": "invoices" } ]
    }))
    .unwrap();
    let vendors = |operator: RowOperator, values: &[&str]| {
        let rules = vec![RowRule {
            schema: None,
            table: "rx_invoices".into(),
            scope: RowScope::Read,
            conditions: vec![RowCondition {
                column: "vendor_id".into(),
                operator,
                values: values.iter().map(|v| (*v).to_owned()).collect(),
            }],
        }];
        let rendered = render_query(db.dialect(), &page(), &chart, &rules).unwrap();
        let params = bind_values(
            &rendered,
            &vec!["VARCHAR2".to_owned(); rendered.params.len()],
            |p| match p {
                ParamSource::Constant(v) => v.to_json(),
                _ => serde_json::Value::Null,
            },
        )
        .unwrap();
        let db = &db;
        async move {
            let result = db
                .query(QueryRequest::new(
                    format!("{} order by 1", rendered.sql),
                    params,
                ))
                .await
                .unwrap();
            result
                .rows
                .iter()
                .map(|r| r[0].clone())
                .collect::<Vec<Value>>()
        }
    };
    let others = vendors(RowOperator::NotIn, &["1", "3"]).await;
    assert!(!others.is_empty());
    assert!(
        others
            .iter()
            .all(|v| *v != Value::Int(1) && *v != Value::Int(3)),
        "{others:?}"
    );
    assert!(vendors(RowOperator::NotIn, &[]).await.is_empty());
    assert!(vendors(RowOperator::IsNull, &[]).await.is_empty());
    assert_eq!(
        vendors(RowOperator::IsNotNull, &[]).await.len(),
        others.len() + 2
    );
}

#[tokio::test]
async fn lists_of_values_search_and_look_up() {
    let Some(db) = adapter().await else { return };
    let meta = db
        .describe_table(TableRef {
            schema: None,
            name: "rx_vendors",
        })
        .await
        .unwrap();
    let lov = LovAccess::new(db.dialect(), &meta, "vendor_id", "vendor_name").unwrap();
    let scope = LovScope::default();
    let all = lov.fetch(&db, &scope, None, 10).await.unwrap();
    let labels: Vec<&str> = all.entries.iter().map(|e| e.label.as_str()).collect();
    assert_eq!(labels, vec!["Batavia Prima", "Kudus Jaya", "Sumber Makmur"]);
    let some = lov.fetch(&db, &scope, Some("KUDUS"), 10).await.unwrap();
    assert_eq!(some.entries.len(), 1);
    assert_eq!(some.entries[0].value, json!(2));
    let two = lov.fetch(&db, &scope, None, 2).await.unwrap();
    assert!(two.has_more);
    let hit = lov.lookup(&db, &scope, &json!("3")).await.unwrap().unwrap();
    assert_eq!(hit.label, "Batavia Prima");
    assert!(
        lov.lookup(&db, &scope, &json!("x"))
            .await
            .unwrap()
            .is_none()
    );

    // A query list: two columns, the label then the value.
    let aliased: Query = serde_json::from_value(json!({
        "type": "sql", "dialect": "oracle",
        "statement": "select vendor_name || ' (' || region || ')' as label, vendor_id from rx_vendors where region = 'JATENG'"
    }))
    .unwrap();
    let rendered = render_query(db.dialect(), &page(), &aliased, &[]).unwrap();
    let described = db.describe_query(&rendered.sql).await.unwrap();
    let list = LovAccess::for_query(db.dialect(), &rendered.sql, 0, &described.columns).unwrap();
    let entries = list.fetch(&db, &scope, Some("jateng"), 10).await.unwrap();
    let labels: Vec<&str> = entries.entries.iter().map(|e| e.label.as_str()).collect();
    assert_eq!(
        labels,
        vec!["Kudus Jaya (JATENG)", "Sumber Makmur (JATENG)"]
    );
    assert_eq!(
        list.lookup(&db, &scope, &json!(1))
            .await
            .unwrap()
            .unwrap()
            .label,
        "Sumber Makmur (JATENG)"
    );
}
