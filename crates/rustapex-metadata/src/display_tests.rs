//! Charts, KPIs, cards, tabs, modals, aggregate queries and themes (schema 1.6, E06-011,
//! E06-014, E12-002): positive and negative cases.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use serde_json::{Value, json};

use super::*;
use crate::model::{ChartType, RegionType};

fn by_status() -> Value {
    json!({ "datasource": "primary", "query": {
        "type": "query_builder", "source": { "table": "requests" },
        "select": ["status"], "group_by": ["status"],
        "aggregates": [ { "function": "count", "as": "requests" },
                        { "function": "sum", "column": "amount", "as": "total" } ] } })
}

fn doc() -> Value {
    json!({
        "schema_version": "1.6",
        "application": { "id": "app_d", "name": "Dash", "slug": "dash", "version": "0.1.0",
            "settings": { "theme": "ocean" } },
        "datasources": { "primary": { "type": "postgres", "connection_secret": "RUSTAPEX_DB_PRIMARY" } },
        "themes": [ { "id": "ocean", "name": "Ocean",
            "colors": { "primary": "#0b5394", "on_primary": "#ffffff", "background": "#f4f8fb",
                        "surface": "#ffffff", "text": "#10202f", "muted": "#4a5a6a",
                        "border": "#c7d3de", "danger": "#b3261e" },
            "font": "serif", "radius": "large" } ],
        "pages": [ {
            "id": "dashboard", "page_number": 30, "name": "Dashboard", "path": "/dashboard",
            "regions": [
                { "id": "by_status", "type": "chart", "title": "By status", "source": by_status(),
                  "chart": { "type": "bar", "label_column": "status", "value_columns": ["requests", "total"] } },
                { "id": "share", "type": "chart", "title": "Share", "source": by_status(),
                  "chart": { "type": "pie", "label_column": "status", "value_columns": ["total"], "max_points": 10 } },
                { "id": "open_total", "type": "kpi", "title": "Open total",
                  "source": { "datasource": "primary", "query": {
                      "type": "query_builder", "source": { "table": "requests" }, "select": [],
                      "filters": [ { "column": "status", "operator": "equals", "value": "OPEN" } ],
                      "aggregates": [ { "function": "sum", "column": "amount", "as": "total" } ] } },
                  "kpi": { "value_column": "total", "format_mask": "999G999G990D00" } },
                { "id": "tabs", "type": "tabs", "regions": [
                    { "id": "recent", "type": "cards", "title": "Recent",
                      "source": { "datasource": "primary", "table": "requests",
                                  "columns": ["number", "title", "status", "amount"] },
                      "cards": { "title_column": "number", "body_column": "title",
                                 "badge_column": "status", "meta_columns": ["amount"] } },
                    { "id": "help", "type": "region", "title": "Help", "text": "Totals in IDR." }
                ] },
                { "id": "about", "type": "modal", "title": "About this dashboard",
                  "modal": { "open_label": "About" },
                  "regions": [ { "id": "about_text", "type": "region", "text": "Updated hourly." } ] }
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

fn region(d: &mut Value, i: usize) -> &mut Value {
    &mut d["pages"][0]["regions"][i]
}

const P: &str = "/pages/0/regions";

#[test]
fn dashboards_layouts_and_themes_parse_and_round_trip() {
    let v = validate(&doc()).unwrap();
    let page = &v.definition.pages[0];
    let kinds: Vec<RegionType> = page.all_regions().map(|r| r.kind).collect();
    assert_eq!(
        kinds,
        [
            RegionType::Chart,
            RegionType::Chart,
            RegionType::Kpi,
            RegionType::Tabs,
            RegionType::Cards,
            RegionType::Region,
            RegionType::Modal,
            RegionType::Region
        ]
    );
    let chart = page.regions[0].chart.as_ref().unwrap();
    assert_eq!(chart.kind, ChartType::Bar);
    assert_eq!(chart.point_limit(), 50);
    assert_eq!(page.regions[1].chart.as_ref().unwrap().point_limit(), 10);
    assert_eq!(v.definition.themes[0].id, "ocean");
    let back = serde_json::to_value(&v.definition).unwrap();
    assert_eq!(validate(&back).unwrap().definition, v.definition);
}

#[test]
fn new_regions_and_themes_need_schema_1_6() {
    let issues = issue(|d| d["schema_version"] = json!("1.5"));
    assert!(has(&issues, &format!("{P}[by_status]/type"), "1.6"));
    assert!(has(&issues, &format!("{P}[tabs]/type"), "1.6"));
    assert!(has(&issues, &format!("{P}[about]/type"), "1.6"));
    assert!(has(&issues, "/themes", "1.6"));
    assert!(has(
        &issues,
        &format!("{P}[by_status]/source/query"),
        "`group_by` and `aggregates`"
    ));
}

#[test]
fn chart_options_must_name_read_columns() {
    let issues = issue(|d| {
        region(d, 0)["chart"]["label_column"] = json!("department");
        region(d, 0)["chart"]["value_columns"] = json!(["requests", "amount"]);
    });
    assert!(has(
        &issues,
        &format!("{P}[by_status]/chart/label_column"),
        "`department`"
    ));
    assert!(has(
        &issues,
        &format!("{P}[by_status]/chart/value_columns/1"),
        "`amount`"
    ));
}

#[test]
fn pie_charts_draw_one_series_and_points_are_bounded() {
    let issues = issue(|d| region(d, 1)["chart"]["value_columns"] = json!(["requests", "total"]));
    assert!(has(
        &issues,
        &format!("{P}[share]/chart/value_columns"),
        "one value column"
    ));
    // The JSON Schema bounds `max_points`; the semantic check repeats it for typed callers.
    for bad in [0, 501] {
        let issues = issue(|d| region(d, 1)["chart"]["max_points"] = json!(bad));
        assert!(
            issues.iter().any(|i| i.path.contains("max_points")),
            "{bad}: {issues:?}"
        );
    }
}

#[test]
fn display_regions_need_their_options_and_take_no_items() {
    let issues = issue(|d| {
        region(d, 0).as_object_mut().unwrap().remove("chart");
        region(d, 2)["items"] = json!([{ "name": "x", "type": "text" }]);
        region(d, 2)["kpi"]["format_mask"] = json!("DD-MON-YYYY");
    });
    assert!(has(
        &issues,
        &format!("{P}[by_status]/chart"),
        "needs `chart` options"
    ));
    assert!(has(
        &issues,
        &format!("{P}[open_total]/items"),
        "takes no items"
    ));
    assert!(has(
        &issues,
        &format!("{P}[open_total]/kpi/format_mask"),
        "number mask"
    ));
}

#[test]
fn options_belong_to_their_region_type_only() {
    let issues = issue(|d| {
        region(d, 2)["chart"] =
            json!({ "type": "line", "label_column": "total", "value_columns": ["total"] });
        region(d, 4)["cards"] = json!({ "title_column": "x" });
    });
    assert!(has(
        &issues,
        &format!("{P}[open_total]/chart"),
        "only chart regions"
    ));
    assert!(has(
        &issues,
        &format!("{P}[about]/cards"),
        "only cards regions"
    ));
}

#[test]
fn display_regions_need_a_source() {
    let issues = issue(|d| {
        region(d, 2).as_object_mut().unwrap().remove("source");
    });
    assert!(has(
        &issues,
        &format!("{P}[open_total]/source"),
        "requires a source"
    ));
}

#[test]
fn cards_columns_are_read_by_the_source_and_shown_once() {
    let issues = issue(|d| {
        region(d, 3)["regions"][0]["cards"]["meta_columns"] = json!(["title", "owner"]);
    });
    assert!(has(
        &issues,
        &format!("{P}[recent]/cards"),
        "`owner` is not read"
    ));
    assert!(has(&issues, &format!("{P}[recent]/cards"), "shown twice"));
}

#[test]
fn aggregate_queries_group_every_selected_column() {
    let issues = issue(|d| {
        let q = &mut region(d, 0)["source"]["query"];
        q["select"] = json!(["status", "department"]);
        q["aggregates"][1] = json!({ "function": "avg", "as": "requests" });
    });
    let q = format!("{P}[by_status]/source/query");
    assert!(has(&issues, &format!("{q}/select/1"), "not in `group_by`"));
    assert!(has(
        &issues,
        &format!("{q}/aggregates/1/column"),
        "`avg` needs a column"
    ));
    assert!(has(&issues, &format!("{q}/aggregates/1/as"), "named twice"));
    let issues = issue(|d| region(d, 2)["source"]["query"]["aggregates"] = json!([]));
    assert!(has(
        &issues,
        &format!("{P}[open_total]/source/query/select"),
        "at least one column"
    ));
}

#[test]
fn tabs_and_modals_hold_titled_regions_only() {
    let issues = issue(|d| {
        region(d, 3)["regions"][1]
            .as_object_mut()
            .unwrap()
            .remove("title");
        region(d, 3)["buttons"] = json!([{ "name": "GO", "label": "Go", "action": "submit" }]);
        region(d, 4).as_object_mut().unwrap().remove("title");
        region(d, 4)["regions"][0]["type"] = json!("modal");
        region(d, 4)["regions"][0]["title"] = json!("Inner");
        region(d, 4)["regions"][0]["regions"] = json!([{ "id": "deep", "type": "region" }]);
    });
    assert!(has(
        &issues,
        &format!("{P}[tabs]/regions[help]/title"),
        "`title`"
    ));
    assert!(has(&issues, &format!("{P}[tabs]/items"), "child region"));
    assert!(has(
        &issues,
        &format!("{P}[about]/title"),
        "accessible name"
    ));
    assert!(has(
        &issues,
        &format!("{P}[about]/regions[about_text]"),
        "another modal"
    ));
    let issues = issue(|d| region(d, 4)["regions"] = json!([]));
    assert!(has(
        &issues,
        &format!("{P}[about]/regions"),
        "at least one child"
    ));
    // Only container, tabs and modal regions hold regions.
    let issues = issue(|d| {
        region(d, 0)["regions"] = json!([{ "id": "inner", "type": "region" }]);
    });
    assert!(has(
        &issues,
        &format!("{P}[by_status]/regions"),
        "only container, tabs and modal"
    ));
}

#[test]
fn themes_must_be_known_unique_and_readable() {
    let issues = issue(|d| d["application"]["settings"]["theme"] = json!("forest"));
    assert!(has(
        &issues,
        "/application/settings/theme",
        "unknown theme `forest`"
    ));
    let issues = issue(|d| {
        let mut copy = d["themes"][0].clone();
        copy["colors"]["muted"] = json!("#9aa5b1");
        copy["colors"]["on_primary"] = json!("#3d6fa5");
        d["themes"].as_array_mut().unwrap().push(copy);
    });
    assert!(has(&issues, "/themes/1/id", "duplicate theme id"));
    assert!(has(&issues, "/themes/1/colors/muted", "WCAG AA"));
    assert!(has(
        &issues,
        "/themes/1/colors/on_primary",
        "`on_primary` on `primary`"
    ));
    let issues = issue(|d| d["themes"][0]["id"] = json!("default"));
    assert!(has(&issues, "/themes/0/id", "built-in"));
}

#[test]
fn theme_tokens_are_closed_no_css_accepted() {
    for bad in [
        json!({ "colors": { "primary": "red" } }),
        json!({ "colors": { "primary": "#0b5394;background:url(x)" } }),
        json!({ "font": "Comic Sans" }),
        json!({ "radius": "9px" }),
        json!({ "css": "body { display: none }" }),
    ] {
        let mut d = doc();
        let theme = d["themes"][0].as_object_mut().unwrap();
        for (k, v) in bad.as_object().unwrap() {
            if k == "colors" {
                for (ck, cv) in v.as_object().unwrap() {
                    theme["colors"][ck] = cv.clone();
                }
            } else {
                theme.insert(k.clone(), v.clone());
            }
        }
        assert!(validate(&d).is_err(), "accepted {bad}");
    }
}

#[test]
fn query_sources_are_allowed_on_data_regions_only() {
    let issues = issue(|d| {
        d["pages"][0]["regions"][3]["regions"][1]["source"] = by_status();
    });
    assert!(has(
        &issues,
        &format!("{P}[help]/source/query"),
        "cannot use a query source"
    ));
}

#[test]
fn migrate_resets_a_theme_that_named_nothing() {
    let mut d = doc();
    d["schema_version"] = json!("1.5");
    d.as_object_mut().unwrap().remove("themes");
    d["pages"] = json!([{ "id": "home", "page_number": 1, "name": "Home", "path": "/" }]);
    d["application"]["settings"]["theme"] = json!("corporate");
    let (upgraded, _) = crate::migrate::migrate(&d).unwrap();
    assert_eq!(upgraded.definition.schema_version, crate::SCHEMA_VERSION);
    let settings = upgraded.definition.application.settings.unwrap();
    assert_eq!(settings.theme.as_deref(), Some("default"));
}

#[test]
fn list_sizes_are_bounded() {
    let issues = issue(|d| {
        region(d, 0)["chart"]["value_columns"] = json!(["requests", "total", "a", "b", "c", "d"]);
        region(d, 3)["regions"][0]["cards"]["meta_columns"] = json!(["amount", "a", "b", "c", "d"]);
        let aggregates: Vec<Value> = (0..11)
            .map(|i| json!({ "function": "count", "as": format!("n{i}") }))
            .collect();
        region(d, 2)["source"]["query"]["aggregates"] = json!(aggregates);
        let theme = d["themes"][0].clone();
        d["themes"] = json!(
            (0..21)
                .map(|i| {
                    let mut t = theme.clone();
                    t["id"] = json!(format!("t{i}"));
                    t
                })
                .collect::<Vec<_>>()
        );
    });
    assert!(has(
        &issues,
        &format!("{P}[by_status]/chart/value_columns"),
        "at most 5"
    ));
    assert!(has(
        &issues,
        &format!("{P}[recent]/cards/meta_columns"),
        "at most 4"
    ));
    assert!(has(
        &issues,
        &format!("{P}[open_total]/source/query/aggregates"),
        "at most 10"
    ));
    assert!(has(&issues, "/themes", "at most 20"));
}
