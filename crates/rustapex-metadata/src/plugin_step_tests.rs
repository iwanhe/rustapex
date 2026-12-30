//! Plugin steps in dynamic actions (schema 1.7, E12-001): positive and negative cases.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use serde_json::{Value, json};

use super::*;
use crate::model::ActionStepType;

fn doc() -> Value {
    json!({
        "schema_version": "1.7",
        "application": { "id": "app_p", "name": "Plugins", "slug": "plugins", "version": "0.1.0" },
        "datasources": { "primary": { "type": "postgres", "connection_secret": "RUSTAPEX_DB_PRIMARY" } },
        "pages": [ {
            "id": "order", "page_number": 10, "name": "Order", "path": "/order",
            "regions": [ {
                "id": "order_form", "type": "form",
                "source": { "datasource": "primary", "table": "orders", "primary_key": "id" },
                "items": [
                    { "name": "phone", "type": "text", "source": "phone" },
                    { "name": "note", "type": "text", "source": "note" }
                ],
                "buttons": [ { "name": "SAVE", "label": "Save", "action": "submit" } ]
            } ],
            "actions": [ {
                "id": "notify", "event": "submit",
                "execute": [ {
                    "type": "plugin", "plugin": "example.notify", "action": "send_whatsapp",
                    "inputs": {
                        "to": { "bind": "P10_PHONE" },
                        "text": { "value": "Your order was saved." },
                        "requested_by": { "bind": "APP_USER" }
                    }
                } ]
            } ]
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

const S: &str = "/pages/0/actions/0/execute/0";

#[test]
fn plugin_steps_parse_and_round_trip() {
    let v = validate(&doc()).unwrap();
    let step = &v.definition.pages[0].actions[0].execute[0];
    assert_eq!(step.kind, ActionStepType::Plugin);
    assert_eq!(step.plugin.as_deref(), Some("example.notify"));
    assert_eq!(step.action.as_deref(), Some("send_whatsapp"));
    assert_eq!(step.inputs["to"].bind.as_deref(), Some("P10_PHONE"));
    assert_eq!(
        step.inputs["text"].value,
        Some(json!("Your order was saved."))
    );
    let again = validate(&serde_json::to_value(&v.definition).unwrap()).unwrap();
    assert_eq!(again.checksum, v.checksum);
}

#[test]
fn plugin_steps_need_schema_1_7() {
    let found = issues(|d| d["schema_version"] = json!("1.6"));
    assert!(has(&found, &format!("{S}/type"), "1.7"), "{found:?}");
}

#[test]
fn plugin_steps_run_on_submit_only() {
    let found = issues(|d| d["pages"][0]["actions"][0]["event"] = json!("before_save"));
    assert!(
        has(&found, &format!("{S}/type"), "cannot run `plugin`"),
        "{found:?}"
    );
    let found = issues(|d| {
        d["pages"][0]["actions"][0]["event"] = json!("change");
        d["pages"][0]["actions"][0]["target"] = json!("phone");
    });
    assert!(
        has(&found, &format!("{S}/type"), "cannot run `plugin`"),
        "{found:?}"
    );
}

#[test]
fn plugin_steps_need_a_plugin_and_an_action_and_no_target_or_value() {
    let found = issues(|d| {
        let step = d["pages"][0]["actions"][0]["execute"][0]
            .as_object_mut()
            .unwrap();
        step.remove("plugin");
        step.remove("action");
        step.insert("target".to_owned(), json!("phone"));
        step.insert("value".to_owned(), json!("x"));
    });
    assert!(
        has(&found, &format!("{S}/plugin"), "id of the plugin"),
        "{found:?}"
    );
    assert!(
        has(&found, &format!("{S}/action"), "plugin action"),
        "{found:?}"
    );
    assert!(
        has(&found, &format!("{S}/target"), "takes no target"),
        "{found:?}"
    );
    assert!(
        has(&found, &format!("{S}/value"), "takes no value"),
        "{found:?}"
    );
}

#[test]
fn inputs_bind_items_of_the_page() {
    let found = issues(|d| {
        d["pages"][0]["actions"][0]["execute"][0]["inputs"]["to"] = json!({ "bind": "P10_MOBILE" });
    });
    assert!(
        has(
            &found,
            &format!("{S}/inputs/to/bind"),
            "unknown bind variable"
        ),
        "{found:?}"
    );
    // Another page's item is not this page's.
    let found = issues(|d| {
        d["pages"][0]["actions"][0]["execute"][0]["inputs"]["to"] = json!({ "bind": "P20_PHONE" });
    });
    assert!(
        has(
            &found,
            &format!("{S}/inputs/to/bind"),
            "unknown bind variable"
        ),
        "{found:?}"
    );
}

#[test]
fn an_input_is_a_bind_or_a_constant_never_both_or_scripts() {
    let invalid = |input: Value| {
        let mut d = doc();
        d["pages"][0]["actions"][0]["execute"][0]["inputs"]["to"] = input;
        validate(&d).is_err()
    };
    assert!(invalid(json!({ "bind": "P10_PHONE", "value": "x" })));
    assert!(invalid(json!({})));
    assert!(invalid(json!({ "value": { "nested": true } })));
    assert!(invalid(json!({ "script": "alert(1)" })));
    // Plugin ids are dotted identifiers, not URLs.
    let mut d = doc();
    d["pages"][0]["actions"][0]["execute"][0]["plugin"] = json!("https://evil.example");
    assert!(validate(&d).is_err());
}

#[test]
fn plugin_fields_belong_to_plugin_steps() {
    let found = issues(|d| {
        d["pages"][0]["actions"][0]["execute"][0] = json!({ "type": "set_value", "target": "note", "value": "x", "plugin": "example.notify" });
    });
    assert!(has(&found, S, "belong to `plugin` steps"), "{found:?}");
}

#[test]
fn a_page_has_at_most_ten_plugin_steps() {
    let found = issues(|d| {
        let step = d["pages"][0]["actions"][0]["execute"][0].clone();
        d["pages"][0]["actions"][0]["execute"] = Value::Array(vec![step; 11]);
    });
    assert!(
        has(&found, "/pages/0/actions", "at most 10 plugin steps"),
        "{found:?}"
    );
}
