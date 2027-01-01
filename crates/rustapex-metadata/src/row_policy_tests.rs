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

/// Schema 1.9 (E07-015, ADR-0047): read and write policies, operators and fixed values.
fn doc_1_9() -> Value {
    let mut d = doc();
    d["schema_version"] = json!("1.9");
    d["row_policies"].as_array_mut().unwrap().push(json!({
        "id": "change_drafts",
        "datasource": "primary",
        "table": "requests",
        "applies_to": ["write"],
        "conditions": [
            { "column": "status", "values": ["DRAFT", "RETURNED"] },
            { "column": "locked_at", "operator": "is_null" },
            { "column": "department", "operator": "not_in", "attribute": "department" }
        ]
    }));
    d
}

fn issue_1_9(edit: impl FnOnce(&mut Value)) -> Vec<Issue> {
    let mut d = doc_1_9();
    edit(&mut d);
    validate(&d).expect_err("expected an issue").issues
}

#[test]
fn read_and_write_policies_parse_and_round_trip() {
    use crate::model::{RowAccess, RowOperator};
    let v = validate(&doc_1_9()).unwrap();
    let [both, drafts] = &v.definition.row_policies[..] else {
        panic!("two policies")
    };
    assert!(both.limits_reads() && both.limits_writes());
    assert_eq!(drafts.applies_to, [RowAccess::Write]);
    assert!(!drafts.limits_reads() && drafts.limits_writes());
    assert_eq!(drafts.conditions[0].operator(), RowOperator::In);
    assert_eq!(
        drafts.conditions[0].values.as_deref(),
        Some(&["DRAFT".to_owned(), "RETURNED".to_owned()][..])
    );
    assert_eq!(drafts.conditions[1].operator(), RowOperator::IsNull);
    assert_eq!(drafts.conditions[2].operator(), RowOperator::NotIn);
    assert_eq!(serde_json::to_value(&v.definition).unwrap(), doc_1_9());
}

#[test]
fn read_and_write_policies_need_schema_1_9() {
    let i = issue_1_9(|d| d["schema_version"] = json!("1.8"));
    let base = "/row_policies[change_drafts]";
    assert!(has(&i, &format!("{base}/applies_to"), "1.9"), "{i:?}");
    for n in 0..3 {
        assert!(has(&i, &format!("{base}/conditions/{n}"), "1.9"), "{i:?}");
    }
    // A policy written for 1.3 is still valid in 1.9 and means what it meant.
    let mut d = doc();
    d["schema_version"] = json!("1.9");
    assert!(validate(&d).is_ok());
}

#[test]
fn operators_take_the_right_number_of_things_to_compare_with() {
    let path = "/row_policies[change_drafts]/conditions/1";
    let i = issue_1_9(|d| {
        d["row_policies"][1]["conditions"][1]["values"] = json!(["x"]);
    });
    assert!(has(&i, path, "compare with nothing"), "{i:?}");
    let i = issue_1_9(|d| {
        d["row_policies"][1]["conditions"][1]["operator"] = json!("not_in");
    });
    assert!(has(&i, path, "exactly one"), "{i:?}");
    let i = issue_1_9(|d| {
        d["row_policies"][1]["conditions"][0]["attribute"] = json!("department");
    });
    assert!(
        has(
            &i,
            "/row_policies[change_drafts]/conditions/0",
            "exactly one"
        ),
        "{i:?}"
    );
    // Refused by the schema: an empty list of values, an unknown operator, an empty or
    // repeated `applies_to`.
    for edit in [
        json!({ "column": "status", "values": [] }),
        json!({ "column": "status", "operator": "like", "values": ["D%"] }),
    ] {
        let i = issue_1_9(|d| d["row_policies"][1]["conditions"][0] = edit);
        assert!(i.iter().any(|i| i.kind == IssueKind::Schema), "{i:?}");
    }
    for applies_to in [json!([]), json!(["read", "read"]), json!(["delete"])] {
        let i = issue_1_9(|d| d["row_policies"][1]["applies_to"] = applies_to);
        assert!(i.iter().any(|i| i.kind == IssueKind::Schema), "{i:?}");
    }
}
