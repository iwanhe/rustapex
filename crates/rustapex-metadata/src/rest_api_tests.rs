//! REST API resources (schema 1.4, E11-001): positive and negative cases.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use serde_json::{Value, json};

use super::*;
use crate::model::RestOperation;

fn doc() -> Value {
    json!({
        "schema_version": "1.4",
        "application": {
            "id": "app_api", "name": "Api", "slug": "api", "version": "0.1.0",
            "security": { "roles": ["USER", "CLERK"] }
        },
        "datasources": { "primary": { "type": "postgres", "connection_secret": "RUSTAPEX_DB_PRIMARY" } },
        "pages": [ { "id": "home", "page_number": 1, "name": "Home", "path": "/" } ],
        "rest_api": {
            "resources": [ {
                "name": "orders",
                "description": "Sales orders",
                "source": {
                    "datasource": "primary", "table": "orders", "primary_key": "id",
                    "columns": ["id", "order_number", "amount", "created_at"],
                    "order_by": [{ "column": "order_number" }]
                },
                "operations": ["list", "get", "create", "update", "delete"],
                "read_only_columns": ["created_at"],
                "authorization": { "roles": ["USER", "CLERK"] },
                "write_authorization": { "roles": ["CLERK"] }
            } ]
        }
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

const R: &str = "/rest_api/resources[orders]";

#[test]
fn resources_parse_and_round_trip() {
    let v = validate(&doc()).unwrap();
    let r = &v.definition.rest_api.as_ref().unwrap().resources[0];
    assert!(r.allows(RestOperation::Delete));
    assert!(RestOperation::Create.writes() && !RestOperation::Get.writes());
    assert_eq!(
        r.writable_columns().collect::<Vec<_>>(),
        ["order_number", "amount"]
    );
    assert_eq!(serde_json::to_value(&v.definition).unwrap(), doc());
}

#[test]
fn the_rest_api_needs_schema_1_4() {
    let i = issue(|d| d["schema_version"] = json!("1.3"));
    assert!(has(&i, "/rest_api", "1.4"), "{i:?}");
}

#[test]
fn authorization_is_required_and_roles_must_be_declared() {
    let i = issue(|d| {
        d["rest_api"]["resources"][0]
            .as_object_mut()
            .unwrap()
            .remove("authorization");
    });
    assert!(i.iter().any(|x| x.kind == IssueKind::Schema), "{i:?}");
    let i = issue(|d| d["rest_api"]["resources"][0]["authorization"]["roles"] = json!([]));
    assert!(i.iter().any(|x| x.kind == IssueKind::Schema), "{i:?}");
    let i = issue(|d| {
        d["rest_api"]["resources"][0]["write_authorization"]["roles"] = json!(["BOSS"]);
    });
    assert!(i.iter().any(|x| x.message.contains("BOSS")), "{i:?}");
}

#[test]
fn source_needs_a_key_and_columns() {
    let i = issue(|d| {
        d["rest_api"]["resources"][0]["source"]
            .as_object_mut()
            .unwrap()
            .remove("primary_key");
    });
    assert!(has(&i, &format!("{R}/source/primary_key"), "primary_key"));
    let i = issue(|d| d["rest_api"]["resources"][0]["source"]["primary_key"] = json!("code"));
    assert!(has(&i, &format!("{R}/source/primary_key"), "code"));
    let i = issue(|d| d["rest_api"]["resources"][0]["source"]["columns"] = json!([]));
    assert!(has(&i, &format!("{R}/source/columns"), "list the columns"));
    let i = issue(|d| d["rest_api"]["resources"][0]["source"]["datasource"] = json!("other"));
    assert!(has(&i, &format!("{R}/source/datasource"), "other"));
    let i = issue(|d| {
        d["rest_api"]["resources"][0]["source"]["order_by"] = json!([{ "column": "secret" }]);
    });
    assert!(has(&i, &format!("{R}/source/order_by/0/column"), "secret"));
    let i = issue(|d| d["rest_api"]["resources"][0]["read_only_columns"] = json!(["secret"]));
    assert!(has(&i, &format!("{R}/read_only_columns"), "secret"));
}

#[test]
fn names_operations_and_write_roles_are_checked() {
    let i = issue(|d| {
        let copy = d["rest_api"]["resources"][0].clone();
        d["rest_api"]["resources"]
            .as_array_mut()
            .unwrap()
            .push(copy);
    });
    assert!(has(&i, R, "duplicate"));
    for bad in [json!([]), json!(["list", "list"]), json!(["upsert"])] {
        let i = issue(|d| d["rest_api"]["resources"][0]["operations"] = bad.clone());
        assert!(
            i.iter().any(|x| x.kind == IssueKind::Schema),
            "{bad}: {i:?}"
        );
    }
    let i = issue(|d| d["rest_api"]["resources"][0]["operations"] = json!(["list", "get"]));
    assert!(has(&i, &format!("{R}/write_authorization"), "no create"));
    let i = issue(|d| d["rest_api"]["resources"][0]["name"] = json!("Bad-Name"));
    assert!(i.iter().any(|x| x.kind == IssueKind::Schema));
}
