//! Editable grids and file items (schema 1.5, E06-010/E06-015): positive and negative cases.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use serde_json::{Value, json};

use super::*;
use crate::model::RegionType;

fn doc() -> Value {
    json!({
        "schema_version": "1.5",
        "application": { "id": "app_g", "name": "Grid", "slug": "grid", "version": "0.1.0" },
        "datasources": { "primary": { "type": "postgres", "connection_secret": "RUSTAPEX_DB_PRIMARY" } },
        "pages": [ {
            "id": "order", "page_number": 10, "name": "Order", "path": "/order",
            "regions": [
                {
                    "id": "order_form", "type": "form",
                    "source": { "datasource": "primary", "table": "orders", "primary_key": "id" },
                    "items": [
                        { "name": "number", "type": "text", "source": "number", "required": true },
                        { "name": "attachment", "type": "file", "source": "attachment_id",
                          "file": { "max_size_mb": 5, "accept": ["application/pdf", "image/*"] } }
                    ],
                    "buttons": [ { "name": "SAVE", "label": "Save", "action": "submit" } ]
                },
                {
                    "id": "lines", "type": "editable_grid", "title": "Lines",
                    "source": { "datasource": "primary", "table": "order_lines", "primary_key": "id" },
                    "grid": { "parent_column": "order_id", "max_rows": 50 },
                    "items": [
                        { "name": "number", "type": "text", "source": "item", "required": true },
                        { "name": "quantity", "type": "number", "source": "quantity", "format_mask": "999G990" },
                        { "name": "unit", "type": "select", "source": "unit",
                          "lov": { "static": [ { "value": "pcs", "label": "Pieces" } ] } }
                    ]
                }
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

const G: &str = "/pages/0/regions[lines]";
const F: &str = "/pages/0/regions[order_form]/items[attachment]";

#[test]
fn grids_and_files_parse_and_round_trip() {
    let v = validate(&doc()).unwrap();
    let page = &v.definition.pages[0];
    // Grid columns are not page items: `number` is both a page item and a grid column.
    assert_eq!(
        page.all_items()
            .map(|i| i.name.as_str())
            .collect::<Vec<_>>(),
        ["number", "attachment"]
    );
    let grid = page.grids().next().unwrap();
    assert_eq!(grid.kind, RegionType::EditableGrid);
    let options = grid.grid.as_ref().unwrap();
    assert!(options.allows_insert() && options.allows_delete());
    assert_eq!(options.row_limit(), 50);
    assert_eq!(serde_json::to_value(&v.definition).unwrap(), doc());
}

#[test]
fn grids_and_files_need_schema_1_5() {
    let i = issue(|d| d["schema_version"] = json!("1.4"));
    assert!(has(&i, &format!("{G}/type"), "1.5"), "{i:?}");
    assert!(has(&i, &format!("{F}/type"), "1.5"), "{i:?}");
}

#[test]
fn a_grid_edits_a_table_with_bound_columns() {
    let i = issue(|d| {
        d["pages"][0]["regions"][1]
            .as_object_mut()
            .unwrap()
            .remove("source")
            .map(|_| ())
            .unwrap()
    });
    assert!(
        has(&i, &format!("{G}/source"), "requires a source"),
        "{i:?}"
    );
    let i = issue(|d| {
        d["pages"][0]["regions"][1]["items"][1]
            .as_object_mut()
            .unwrap()
            .remove("source");
    });
    assert!(
        has(
            &i,
            &format!("{G}/items[quantity]/source"),
            "needs the table column"
        ),
        "{i:?}"
    );
    let i = issue(|d| d["pages"][0]["regions"][1]["items"][1]["source"] = json!("item"));
    assert!(
        has(
            &i,
            &format!("{G}/items[quantity]/source"),
            "two grid columns"
        ),
        "{i:?}"
    );
    let i = issue(|d| d["pages"][0]["regions"][1]["items"][1]["source"] = json!("order_id"));
    assert!(
        has(&i, &format!("{G}/items[quantity]/source"), "parent column"),
        "{i:?}"
    );
    let i = issue(|d| d["pages"][0]["regions"][1]["items"][1]["name"] = json!("number"));
    assert!(
        has(&i, &format!("{G}/items[number]"), "duplicate column"),
        "{i:?}"
    );
    let i = issue(|d| d["pages"][0]["regions"][1]["items"] = json!([]));
    assert!(
        has(&i, &format!("{G}/items"), "at least one column"),
        "{i:?}"
    );
}

#[test]
fn a_grid_takes_no_buttons_queries_or_file_columns() {
    let i = issue(|d| {
        d["pages"][0]["regions"][1]["buttons"] =
            json!([{ "name": "GO", "label": "Go", "action": "submit" }]);
    });
    assert!(has(&i, &format!("{G}/buttons"), "own button"), "{i:?}");
    let i = issue(|d| d["pages"][0]["regions"][1]["items"][1]["type"] = json!("file"));
    assert!(
        has(&i, &format!("{G}/items[quantity]/type"), "cannot be a file"),
        "{i:?}"
    );
    let i = issue(|d| {
        d["pages"][0]["regions"][1]["items"][2]["lov"] = json!({
            "datasource": "primary", "table": "units", "value_column": "code", "label_column": "name",
            "parents": [ { "item": "number", "column": "kind" } ]
        });
    });
    assert!(
        has(&i, &format!("{G}/items[unit]/lov/parents"), "cannot follow"),
        "{i:?}"
    );
}

#[test]
fn a_parent_column_needs_a_master_form() {
    let i = issue(|d| {
        d["pages"][0]["regions"].as_array_mut().unwrap().remove(0);
    });
    assert!(
        has(&i, &format!("{G}/grid/parent_column"), "form region"),
        "{i:?}"
    );
}

#[test]
fn grid_options_belong_to_grids_and_must_allow_something() {
    let i = issue(|d| d["pages"][0]["regions"][0]["grid"] = json!({ "insert": false }));
    assert!(
        has(
            &i,
            "/pages/0/regions[order_form]/grid",
            "only editable grid"
        ),
        "{i:?}"
    );
    let i = issue(|d| {
        d["pages"][0]["regions"][1]["grid"] =
            json!({ "insert": false, "update": false, "delete": false });
    });
    assert!(has(&i, &format!("{G}/grid"), "is a report"), "{i:?}");
}

#[test]
fn file_items_live_in_forms_and_never_accept_active_content() {
    let i = issue(|d| {
        d["pages"][0]["regions"][0]["items"][1]["file"]["accept"] = json!(["text/html"]);
    });
    assert!(
        has(&i, &format!("{F}/file/accept/0"), "never accepted"),
        "{i:?}"
    );
    let i = issue(|d| {
        d["pages"][0]["regions"][0]["items"][1]["file"]["accept"] = json!(["image/svg+xml"]);
    });
    assert!(
        has(&i, &format!("{F}/file/accept/0"), "never accepted"),
        "{i:?}"
    );
    let i = issue(|d| {
        d["pages"][0]["regions"][0]["items"][1]
            .as_object_mut()
            .unwrap()
            .remove("source");
    });
    assert!(has(&i, &format!("{F}/source"), "file reference"), "{i:?}");
    let i =
        issue(|d| d["pages"][0]["regions"][0]["items"][0]["file"] = json!({ "max_size_mb": 1 }));
    assert!(
        has(
            &i,
            "/pages/0/regions[order_form]/items[number]/file",
            "only file items"
        ),
        "{i:?}"
    );
    let i = issue(|d| d["pages"][0]["regions"][0]["items"][1]["default"] = json!("x"));
    assert!(has(&i, F, "no list of values, default"), "{i:?}");
}

#[test]
fn page_validations_and_actions_cannot_name_grid_columns() {
    let i = issue(|d| {
        d["pages"][0]["validations"] = json!([{ "id": "qty_required", "item": "quantity", "type": "required", "message": "Needed" }]);
    });
    assert!(
        has(&i, "/pages/0/validations/0/item", "unknown item"),
        "{i:?}"
    );
}
