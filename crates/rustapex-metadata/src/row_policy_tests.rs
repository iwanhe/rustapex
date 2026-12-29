//! Row policies (schema 1.3, E07-012): positive and negative cases.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use serde_json::{Value, json};

use super::*;

fn doc() -> Value {
    json!({
        "schema_version": "1.3",
        "application": {
            "id": "app_rows", "name": "Rows", "slug": "rows", "version": "0.1.0",
            "security": { "roles": ["USER", "AUDITOR"], "user_attributes": ["department"] }
        },
        "datasources": { "primary": { "type": "postgres", "connection_secret": "RUSTAPEX_DB_PRIMARY" } },
        "pages": [ { "id": "home", "page_number": 1, "name": "Home", "path": "/" } ],
        "row_policies": [ {
            "id": "own_department",
            "datasource": "primary",
            "table": "requests",
            "bypass_roles": ["AUDITOR"],
            "conditions": [
                { "column": "department", "attribute": "department" },
                { "column": "owner", "username": true }
            ]
        } ]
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

#[test]
fn row_policies_parse_and_round_trip() {
    let v = validate(&doc()).unwrap();
    let policy = &v.definition.row_policies[0];
    assert_eq!(policy.table, "requests");
    assert_eq!(policy.conditions[1].username, Some(true));
    assert_eq!(serde_json::to_value(&v.definition).unwrap(), doc());
}

#[test]
fn row_policies_need_schema_1_3() {
    let i = issue(|d| d["schema_version"] = json!("1.2"));
    assert!(has(&i, "/row_policies", "1.3"), "{i:?}");
    assert!(has(&i, "/application/security/user_attributes", "1.3"));
}

#[test]
fn references_must_resolve() {
    let i = issue(|d| d["row_policies"][0]["datasource"] = json!("other"));
    assert!(has(&i, "/row_policies[own_department]/datasource", "other"));
    let i = issue(|d| d["row_policies"][0]["bypass_roles"] = json!(["BOSS"]));
    assert!(has(
        &i,
        "/row_policies[own_department]/bypass_roles",
        "BOSS"
    ));
    let i = issue(|d| d["row_policies"][0]["conditions"][0]["attribute"] = json!("region"));
    assert!(has(
        &i,
        "/row_policies[own_department]/conditions/0/attribute",
        "region"
    ));
    let i = issue(|d| {
        let copy = d["row_policies"][0].clone();
        d["row_policies"].as_array_mut().unwrap().push(copy);
    });
    assert!(has(&i, "/row_policies[own_department]", "duplicate"));
}

#[test]
fn a_condition_compares_with_exactly_one_thing() {
    let path = "/row_policies[own_department]/conditions/0";
    let i = issue(|d| d["row_policies"][0]["conditions"][0] = json!({ "column": "department" }));
    assert!(has(&i, path, "exactly one"));
    let i = issue(|d| d["row_policies"][0]["conditions"][0]["username"] = json!(true));
    assert!(has(&i, path, "exactly one"));
    // `username: false` and an empty list of conditions (which would protect nothing) are
    // refused by the schema.
    for edit in [
        json!([{ "column": "department", "username": false }]),
        json!([]),
    ] {
        let i = issue(|d| d["row_policies"][0]["conditions"] = edit);
        assert!(i.iter().any(|i| i.kind == IssueKind::Schema), "{i:?}");
    }
}
