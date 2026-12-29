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

fn with_endpoint(endpoint: Value) -> Value {
    let mut d = doc();
    d["rest_api"]["endpoints"] = json!([endpoint]);
    d
}

fn endpoint() -> Value {
    json!({
        "name": "orders_by_customer",
        "version": 2,
        "description": "Orders of one customer",
        "deprecated": true,
        "source": {
            "datasource": "primary",
            "query": { "type": "sql", "dialect": "postgres",
                       "statement": "select order_number, amount from orders where customer = :customer and (:min_amount::numeric is null or amount >= :MIN_AMOUNT) and owner = :APP_USER" },
            "primary_key": "order_number",
            "order_by": [{ "column": "order_number" }]
        },
        "parameters": [
            { "name": "customer", "type": "string", "required": true },
            { "name": "min_amount", "type": "number", "description": "Smallest amount" }
        ],
        "authorization": { "roles": ["USER"] }
    })
}

const E: &str = "/rest_api/endpoints[orders_by_customer/v2]";

#[test]
fn endpoints_parse_round_trip_and_resolve_binds() {
    let d = with_endpoint(endpoint());
    let v = validate(&d).unwrap();
    let e = &v.definition.rest_api.as_ref().unwrap().endpoints[0];
    assert!(e.deprecated);
    assert_eq!(
        e.parameter_for_bind(":MIN_AMOUNT").unwrap().name,
        "min_amount"
    );
    assert!(e.parameter_for_bind("other").is_none());
    assert_eq!(serde_json::to_value(&v.definition).unwrap(), d);
    // An API of endpoints only.
    let mut only = d.clone();
    only["rest_api"]
        .as_object_mut()
        .unwrap()
        .remove("resources");
    validate(&only).unwrap();
    // But not an empty one.
    let mut empty = doc();
    empty["rest_api"] = json!({});
    assert!(validate(&empty).is_err());
}

#[test]
fn endpoint_binds_must_name_parameters() {
    let mut e = endpoint();
    e["source"]["query"]["statement"] =
        json!("select order_number from orders where owner = :someone");
    let i = validate(&with_endpoint(e)).unwrap_err().issues;
    assert!(
        has(&i, &format!("{E}/source/query/statement"), ":someone"),
        "{i:?}"
    );

    let mut builder = endpoint();
    builder["source"]["query"] = json!({ "type": "query_builder",
        "source": { "table": "orders" }, "select": ["order_number", "amount"],
        "filters": [{ "column": "customer", "operator": "equals", "bind": "nobody" }] });
    let i = validate(&with_endpoint(builder)).unwrap_err().issues;
    assert!(
        has(&i, &format!("{E}/source/query/filters/0/bind"), ":nobody"),
        "{i:?}"
    );

    // A page query may not bind an endpoint-style name.
    let mut page = doc();
    page["pages"][0]["regions"] = json!([{ "id": "r", "type": "report", "source": {
        "datasource": "primary",
        "query": { "type": "sql", "dialect": "postgres", "statement": "select 1 as x where :customer::text is null" } } }]);
    let i = validate(&page).unwrap_err().issues;
    assert!(i.iter().any(|x| x.message.contains("CUSTOMER")), "{i:?}");
}

#[test]
fn endpoint_names_versions_parameters_and_roles_are_checked() {
    let mut d = with_endpoint(endpoint());
    let copy = d["rest_api"]["endpoints"][0].clone();
    d["rest_api"]["endpoints"]
        .as_array_mut()
        .unwrap()
        .push(copy);
    let i = validate(&d).unwrap_err().issues;
    assert!(has(&i, E, "duplicate endpoint"), "{i:?}");

    // Another version of the same endpoint is fine.
    let mut d = with_endpoint(endpoint());
    let mut v1 = endpoint();
    v1["version"] = json!(1);
    d["rest_api"]["endpoints"].as_array_mut().unwrap().push(v1);
    validate(&d).unwrap();

    for (name, needle) in [("page", "reserved"), ("app_user", "reserved")] {
        let mut e = endpoint();
        e["parameters"][1]["name"] = json!(name);
        let i = validate(&with_endpoint(e)).unwrap_err().issues;
        assert!(
            has(&i, &format!("{E}/parameters/1/name"), needle),
            "{name}: {i:?}"
        );
    }
    let mut e = endpoint();
    e["parameters"][1]["name"] = json!("customer");
    let i = validate(&with_endpoint(e)).unwrap_err().issues;
    assert!(has(&i, &format!("{E}/parameters/1/name"), "duplicate"));

    let mut e = endpoint();
    e["authorization"]["roles"] = json!(["BOSS"]);
    let i = validate(&with_endpoint(e)).unwrap_err().issues;
    assert!(i.iter().any(|x| x.message.contains("BOSS")));

    for bad in [json!(0), json!("1"), json!(100)] {
        let mut e = endpoint();
        e["version"] = bad.clone();
        let i = validate(&with_endpoint(e)).unwrap_err().issues;
        assert!(i.iter().any(|x| x.kind == IssueKind::Schema), "{bad}");
    }
    let mut e = endpoint();
    e["parameters"][0]["type"] = json!("json");
    assert!(validate(&with_endpoint(e)).is_err());
}

#[test]
fn resource_names_cannot_look_like_versions() {
    let i = issue(|d| d["rest_api"]["resources"][0]["name"] = json!("v2"));
    assert!(has(&i, "/rest_api/resources[v2]/name", "reserved"), "{i:?}");
    validate(&{
        let mut d = doc();
        d["rest_api"]["resources"][0]["name"] = json!("vendors");
        d
    })
    .unwrap();
}
