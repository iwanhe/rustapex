//! Oracle datasources (schema 1.8, E05-010, ADR-0041): positive and negative cases.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use serde_json::{Value, json};

use super::*;
use crate::model::{DatasourceType, SqlDialect};

const R: &str = "/pages/0/regions";

fn doc() -> Value {
    json!({
        "schema_version": "1.8",
        "application": {
            "id": "app_ebs", "name": "EBS reports", "slug": "ebs-reports", "version": "0.1.0",
            "security": { "roles": ["USER"] }
        },
        "datasources": {
            "primary": { "type": "postgres", "connection_secret": "RUSTAPEX_DB_PRIMARY" },
            "ebs": { "type": "oracle", "connection_secret": "RUSTAPEX_DB_EBS" }
        },
        "pages": [ {
            "id": "invoices", "page_number": 10, "name": "Invoices", "path": "/invoices",
            "regions": [
                { "id": "filters", "type": "region", "items": [
                    { "name": "vendor", "type": "select", "lov": { "datasource": "ebs", "query": {
                        "type": "sql", "dialect": "oracle",
                        "statement": "select vendor_name, vendor_id from ap_suppliers order by 1" } } }
                ] },
                { "id": "invoice_list", "type": "report",
                  "source": { "datasource": "ebs", "query": { "type": "sql", "dialect": "oracle",
                      "statement": "select invoice_num, invoice_amount, invoice_date from ap_invoices_all where vendor_id = :P10_VENDOR or :P10_VENDOR is null" } } },
                { "id": "by_vendor", "type": "chart", "title": "By vendor",
                  "source": { "datasource": "ebs", "query": {
                      "type": "query_builder", "source": { "schema": "ap", "table": "ap_invoices_all" },
                      "select": ["vendor_id"], "group_by": ["vendor_id"],
                      "aggregates": [ { "function": "sum", "column": "invoice_amount", "as": "total" } ] } },
                  "chart": { "type": "bar", "label_column": "vendor_id", "value_columns": ["total"] } },
                { "id": "suppliers", "type": "report",
                  "source": { "datasource": "ebs", "schema": "ap", "table": "ap_suppliers",
                              "columns": ["vendor_id", "vendor_name"] } }
            ]
        } ]
    })
}

fn issues(edit: impl FnOnce(&mut Value)) -> Vec<Issue> {
    let mut d = doc();
    edit(&mut d);
    validate(&d).expect_err("expected an issue").issues
}

fn has(issues: &[Issue], path: &str, needle: &str) -> bool {
    issues
        .iter()
        .any(|i| i.path == path && i.message.contains(needle))
}

#[test]
fn oracle_reports_lists_and_charts_are_valid() {
    let v = validate(&doc()).unwrap();
    assert_eq!(v.definition.datasources["ebs"].kind, DatasourceType::Oracle);
    assert!(!DatasourceType::Oracle.writable());
    assert!(DatasourceType::Postgres.writable());
    assert!(SqlDialect::Oracle.runs_on(DatasourceType::Oracle));
    assert!(!SqlDialect::Oracle.runs_on(DatasourceType::Postgres));
    assert!(!SqlDialect::Postgres.runs_on(DatasourceType::Oracle));
    assert_eq!(serde_json::to_value(&v.definition).unwrap(), doc());
}

#[test]
fn oracle_needs_schema_1_8() {
    let i = issues(|d| d["schema_version"] = json!("1.7"));
    assert!(has(&i, "/datasources/ebs/type", "1.8"), "{i:?}");
}

#[test]
fn dialects_must_match_the_datasource() {
    let i =
        issues(|d| d["pages"][0]["regions"][1]["source"]["query"]["dialect"] = json!("postgres"));
    assert!(
        has(
            &i,
            &format!("{R}[invoice_list]/source/query/dialect"),
            "does not match"
        ),
        "{i:?}"
    );
    let i = issues(|d| d["pages"][0]["regions"][1]["source"]["datasource"] = json!("primary"));
    assert!(
        has(
            &i,
            &format!("{R}[invoice_list]/source/query/dialect"),
            "does not match"
        ),
        "{i:?}"
    );
}

#[test]
fn oracle_sql_is_checked_with_oracle_rules() {
    let i = issues(|d| {
        d["pages"][0]["regions"][1]["source"]["query"]["statement"] =
            json!("select * from v$session");
    });
    assert!(
        has(
            &i,
            &format!("{R}[invoice_list]/source/query/statement"),
            "v$session"
        ),
        "{i:?}"
    );
}

#[test]
fn nothing_may_write_to_an_oracle_datasource() {
    let i = issues(|d| {
        d["pages"][0]["regions"].as_array_mut().unwrap().push(json!({
            "id": "edit_supplier", "type": "form",
            "source": { "datasource": "ebs", "table": "ap_suppliers", "primary_key": "vendor_id" },
            "items": [ { "name": "name", "type": "text", "source": "vendor_name" } ],
            "buttons": [ { "name": "SAVE", "label": "Save", "action": "submit" } ]
        }));
        d["pages"][0]["regions"].as_array_mut().unwrap().push(json!({
            "id": "lines", "type": "editable_grid",
            "source": { "datasource": "ebs", "table": "ap_invoice_lines_all", "primary_key": "line_id" },
            "grid": { "parent_column": "invoice_id" },
            "items": [ { "name": "amount", "type": "number", "source": "amount" } ]
        }));
    });
    assert!(
        has(
            &i,
            &format!("{R}[edit_supplier]/source/datasource"),
            "read-only"
        ),
        "{i:?}"
    );
    assert!(
        has(&i, &format!("{R}[lines]/source/datasource"), "read-only"),
        "{i:?}"
    );

    let i = issues(|d| {
        d["rest_api"] = json!({ "resources": [ {
            "name": "suppliers",
            "source": { "datasource": "ebs", "table": "ap_suppliers", "primary_key": "vendor_id",
                        "columns": ["vendor_id", "vendor_name"] },
            "operations": ["list", "get"],
            "authorization": { "roles": ["USER"] }
        } ] });
    });
    assert!(
        has(
            &i,
            "/rest_api/resources[suppliers]/source/datasource",
            "read-only"
        ),
        "{i:?}"
    );

    let i = issues(|d| {
        d["workflows"] = json!([ {
            "id": "approval", "name": "Approval",
            "subject": { "datasource": "ebs", "table": "ap_invoices_all", "primary_key": "invoice_id", "status_column": "status" },
            "start": { "step": "manager", "roles": ["USER"] },
            "steps": [
                { "id": "manager", "type": "approval", "status": "PENDING", "assignee": { "role": "USER" },
                  "on_approve": [ { "next": "approved" } ], "on_reject": [ { "next": "rejected" } ] },
                { "id": "approved", "type": "terminal", "status": "APPROVED" },
                { "id": "rejected", "type": "terminal", "status": "REJECTED" }
            ]
        } ]);
    });
    assert!(
        has(&i, "/workflows[approval]/subject/datasource", "read-only"),
        "{i:?}"
    );
}
