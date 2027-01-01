//! Writing and process REST endpoints (schema 1.10, E11-007, ADR-0048): positive and negative
//! cases.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use serde_json::{Value, json};

use super::*;
use crate::model::{RestMethod, RestProcess, RestWorkflowAction};

fn doc() -> Value {
    json!({
        "schema_version": "1.10",
        "application": {
            "id": "app_api", "name": "Api", "slug": "api", "version": "0.1.0",
            "security": { "roles": ["USER"] }
        },
        "datasources": { "primary": { "type": "postgres", "connection_secret": "RUSTAPEX_DB_PRIMARY" } },
        "pages": [ { "id": "home", "page_number": 1, "name": "Home", "path": "/" } ],
        "workflows": [ {
            "id": "approval",
            "name": "Approval",
            "subject": { "datasource": "primary", "table": "orders", "primary_key": "id", "status_column": "status" },
            "start": { "step": "review" },
            "steps": [
                { "id": "review", "type": "approval", "status": "SUBMITTED", "assignee": { "role": "USER" },
                  "on_approve": "done", "on_reject": "done" },
                { "id": "done", "type": "terminal", "outcome": "approved", "status": "DONE" }
            ]
        } ],
        "rest_api": { "endpoints": [
            {
                "name": "new_order", "version": 1, "method": "post",
                "parameters": [
                    { "name": "customer", "type": "string", "required": true },
                    { "name": "amount", "type": "number", "required": true }
                ],
                "validations": [ { "id": "amount_positive", "type": "greater_than", "item": "amount", "value": 0 } ],
                "process": {
                    "type": "write", "datasource": "primary", "table": "orders", "primary_key": "id",
                    "values": {
                        "customer": { "parameter": "customer" },
                        "amount": { "parameter": "amount" },
                        "status": { "value": "OPEN" },
                        "owner": { "username": true }
                    }
                },
                "authorization": { "roles": ["USER"] }
            },
            {
                "name": "change_order", "version": 1, "method": "put",
                "parameters": [ { "name": "id", "type": "integer", "required": true },
                                { "name": "amount", "type": "number" } ],
                "process": { "type": "write", "datasource": "primary", "table": "orders", "primary_key": "id",
                             "key": "id", "values": { "amount": { "parameter": "amount" } } },
                "authorization": { "roles": ["USER"] }
            },
            {
                "name": "drop_order", "version": 1, "method": "delete",
                "parameters": [ { "name": "id", "type": "integer", "required": true } ],
                "process": { "type": "write", "datasource": "primary", "table": "orders", "primary_key": "id", "key": "id" },
                "authorization": { "roles": ["USER"] }
            },
            {
                "name": "submit_order", "version": 1, "method": "post",
                "parameters": [ { "name": "id", "type": "integer", "required": true },
                                { "name": "note", "type": "string" } ],
                "process": { "type": "workflow", "workflow": "approval", "action": "submit", "key": "id", "comment": "note" },
                "authorization": { "roles": ["USER"] }
            }
        ] }
    })
}

fn issue(edit: impl FnOnce(&mut Value)) -> Vec<Issue> {
    let mut d = doc();
    edit(&mut d);
    validate(&d).expect_err("expected an issue").issues
}

fn has(issues: &[Issue], path: &str, needle: &str) -> bool {
    issues
        .iter()
        .any(|i| i.path == path && i.message.contains(needle))
}

const NEW: &str = "/rest_api/endpoints[new_order/v1]";

#[test]
fn writing_endpoints_parse_and_round_trip() {
    let v = validate(&doc()).unwrap();
    let endpoints = &v.definition.rest_api.as_ref().unwrap().endpoints;
    assert_eq!(endpoints[0].method, RestMethod::Post);
    assert!(endpoints[0].source.is_none());
    let Some(RestProcess::Write { values, key, .. }) = &endpoints[0].process else {
        panic!("a write process")
    };
    assert_eq!(key, &None);
    assert_eq!(values["owner"].username, Some(true));
    assert!(matches!(
        &endpoints[3].process,
        Some(RestProcess::Workflow {
            action: RestWorkflowAction::Submit,
            ..
        })
    ));
    assert_eq!(serde_json::to_value(&v.definition).unwrap(), doc());
}

#[test]
fn writing_endpoints_need_schema_1_10() {
    let i = issue(|d| d["schema_version"] = json!("1.9"));
    assert!(has(&i, NEW, "1.10"), "{i:?}");
}

#[test]
fn the_method_fits_the_process() {
    let i = issue(|d| d["rest_api"]["endpoints"][0]["method"] = json!("get"));
    assert!(has(&i, &format!("{NEW}/process"), "only reads"), "{i:?}");
    let i = issue(|d| {
        d["rest_api"]["endpoints"][0]
            .as_object_mut()
            .unwrap()
            .remove("process");
    });
    assert!(
        has(&i, &format!("{NEW}/process"), "needs a `process`"),
        "{i:?}"
    );
    let i = issue(|d| {
        d["rest_api"]["endpoints"][0]["source"] = json!({
            "datasource": "primary",
            "query": { "type": "sql", "dialect": "postgres", "statement": "select 1 as one" }
        });
    });
    assert!(has(&i, &format!("{NEW}/source"), "no query"), "{i:?}");
    let i = issue(|d| d["rest_api"]["endpoints"][3]["method"] = json!("put"));
    assert!(
        has(&i, "/rest_api/endpoints[submit_order/v1]/method", "`post`"),
        "{i:?}"
    );
}

#[test]
fn keys_values_and_parameters_resolve() {
    let change = "/rest_api/endpoints[change_order/v1]";
    let i = issue(|d| {
        d["rest_api"]["endpoints"][1]["process"]
            .as_object_mut()
            .unwrap()
            .remove("key");
    });
    assert!(
        has(&i, &format!("{change}/process/key"), "needs the parameter"),
        "{i:?}"
    );
    let i = issue(|d| d["rest_api"]["endpoints"][0]["process"]["key"] = json!("customer"));
    assert!(
        has(&i, &format!("{NEW}/process/key"), "takes no key"),
        "{i:?}"
    );
    let i = issue(|d| d["rest_api"]["endpoints"][1]["process"]["key"] = json!("nope"));
    assert!(
        has(&i, &format!("{change}/process/key"), "not a parameter"),
        "{i:?}"
    );
    let i = issue(|d| {
        d["rest_api"]["endpoints"][0]["process"]["values"]["amount"] =
            json!({ "parameter": "total" });
    });
    assert!(
        has(
            &i,
            &format!("{NEW}/process/values/amount/parameter"),
            "total"
        ),
        "{i:?}"
    );
    let i = issue(|d| {
        d["rest_api"]["endpoints"][0]["process"]["values"]["amount"] =
            json!({ "parameter": "amount", "value": 1 });
    });
    assert!(
        has(&i, &format!("{NEW}/process/values/amount"), "exactly one"),
        "{i:?}"
    );
    let i = issue(|d| {
        d["rest_api"]["endpoints"][0]["process"]["values"]["id"] = json!({ "value": 1 });
    });
    assert!(
        has(&i, &format!("{NEW}/process/values/id"), "never written"),
        "{i:?}"
    );
    let i = issue(|d| {
        d["rest_api"]["endpoints"][2]["process"]["values"] = json!({ "amount": { "value": 0 } });
    });
    assert!(
        has(
            &i,
            "/rest_api/endpoints[drop_order/v1]/process/values",
            "no values"
        ),
        "{i:?}"
    );
    let i = issue(|d| d["rest_api"]["endpoints"][1]["process"]["values"] = json!({}));
    assert!(
        has(&i, &format!("{change}/process/values"), "which columns"),
        "{i:?}"
    );
    let i = issue(|d| d["rest_api"]["endpoints"][3]["process"]["workflow"] = json!("other"));
    assert!(
        has(
            &i,
            "/rest_api/endpoints[submit_order/v1]/process/workflow",
            "unknown workflow"
        ),
        "{i:?}"
    );
    let i = issue(|d| d["rest_api"]["endpoints"][0]["process"]["datasource"] = json!("other"));
    assert!(
        has(&i, &format!("{NEW}/process/datasource"), "unknown"),
        "{i:?}"
    );
}

#[test]
fn validations_check_parameters() {
    let i = issue(|d| d["rest_api"]["endpoints"][0]["validations"][0]["item"] = json!("total"));
    assert!(
        has(&i, &format!("{NEW}/validations/0/item"), "total"),
        "{i:?}"
    );
    let i = issue(|d| {
        d["rest_api"]["endpoints"][0]["validations"][0] =
            json!({ "id": "short", "type": "max_length", "item": "customer", "value": "ten" });
    });
    assert!(
        has(&i, &format!("{NEW}/validations/0/value"), "whole number"),
        "{i:?}"
    );
    // Refused by the schema: an unknown process type, a `username: false`.
    for edit in [
        json!({ "type": "script" }),
        json!({ "type": "write", "datasource": "primary", "table": "orders", "primary_key": "id",
                "values": { "owner": { "username": false } } }),
    ] {
        let i = issue(|d| d["rest_api"]["endpoints"][0]["process"] = edit);
        assert!(i.iter().any(|i| i.kind == IssueKind::Schema), "{i:?}");
    }
}

#[test]
fn writing_endpoints_cannot_use_a_read_only_datasource() {
    let i = issue(|d| {
        d["datasources"]["ebs"] =
            json!({ "type": "oracle", "connection_secret": "RUSTAPEX_DB_EBS" });
        d["rest_api"]["endpoints"][0]["process"]["datasource"] = json!("ebs");
    });
    assert!(
        has(&i, &format!("{NEW}/process/datasource"), "read-only"),
        "{i:?}"
    );
}
