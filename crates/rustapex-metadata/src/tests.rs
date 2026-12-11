use super::*;

const HELLO: &str = include_str!("../../../examples/hello-world/app.yaml");
const PURCHASE_REQUEST: &str = include_str!("../../../examples/purchase-request/app.yaml");

fn minimal() -> serde_json::Value {
    serde_json::json!({
        "schema_version": "1.0",
        "application": { "id": "app_min", "name": "Min", "slug": "min", "version": "0.1.0" },
        "pages": [ { "id": "home", "page_number": 1, "name": "Home", "path": "/" } ]
    })
}

fn issues(doc: &serde_json::Value) -> Vec<Issue> {
    validate(doc)
        .expect_err("expected validation to fail")
        .issues
}

fn has_issue(issues: &[Issue], kind: IssueKind, needle: &str) -> bool {
    issues
        .iter()
        .any(|i| i.kind == kind && (i.message.contains(needle) || i.path.contains(needle)))
}

#[test]
fn embedded_schema_compiles() {
    LazyLock::force(&SCHEMA_VALIDATOR);
}

#[test]
fn examples_are_valid() {
    for (name, src) in [
        ("hello-world", HELLO),
        ("purchase-request", PURCHASE_REQUEST),
    ] {
        if let Err(e) = load(src, Format::Yaml) {
            panic!(
                "{name} is invalid:\n{}",
                e.issues
                    .iter()
                    .map(|i| format!("  {i}\n"))
                    .collect::<String>()
            );
        }
    }
}

#[test]
fn minimal_document_is_valid() {
    let v = validate(&minimal()).unwrap();
    assert_eq!(v.definition.application.slug, "min");
    assert_eq!(v.definition.home_page().unwrap().id, "home");
    assert_eq!(v.checksum.len(), 64);
}

#[test]
fn checksum_is_stable_across_formats_and_key_order() {
    let from_yaml = load(HELLO, Format::Yaml).unwrap();
    let json = to_string(&from_yaml.definition, Format::Json).unwrap();
    let from_json = load(&json, Format::Json).unwrap();
    assert_eq!(from_yaml.checksum, from_json.checksum);
    assert_eq!(from_yaml.definition, from_json.definition);

    let yaml = to_string(&from_json.definition, Format::Yaml).unwrap();
    assert_eq!(
        load(&yaml, Format::Yaml).unwrap().checksum,
        from_yaml.checksum
    );
}

#[test]
fn checksum_changes_when_content_changes() {
    let a = validate(&minimal()).unwrap();
    let mut doc = minimal();
    doc["application"]["name"] = "Other".into();
    let b = validate(&doc).unwrap();
    assert_ne!(a.checksum, b.checksum);
}

#[test]
fn rejects_wrong_schema_version() {
    let mut doc = minimal();
    doc["schema_version"] = "2.0".into();
    assert!(has_issue(
        &issues(&doc),
        IssueKind::Schema,
        "/schema_version"
    ));
}

#[test]
fn rejects_unknown_component_type() {
    let mut doc = minimal();
    doc["pages"][0]["regions"] = serde_json::json!([{ "id": "x", "type": "iframe" }]);
    assert!(has_issue(
        &issues(&doc),
        IssueKind::Schema,
        "/pages/0/regions/0/type"
    ));
}

#[test]
fn rejects_executable_code_and_raw_html() {
    for (key, value) in [
        ("script", "alert(1)"),
        ("html", "<img src=x onerror=alert(1)>"),
        ("javascript", "fetch('/x')"),
    ] {
        let mut doc = minimal();
        doc["pages"][0]["regions"] =
            serde_json::json!([{ "id": "x", "type": "region", key: value }]);
        let found = issues(&doc);
        assert!(
            has_issue(&found, IssueKind::Schema, "/pages/0/regions/0"),
            "`{key}` must be rejected, got {found:?}"
        );
    }
}

#[test]
fn rejects_inline_connection_strings() {
    let mut doc = minimal();
    doc["datasources"] = serde_json::json!({
        "primary": { "type": "postgres", "connection_secret": "X", "url": "postgres://u:p@h/db" }
    });
    assert!(has_issue(
        &issues(&doc),
        IssueKind::Schema,
        "/datasources/primary"
    ));
}

#[test]
fn rejects_sql_injection_shaped_identifiers() {
    let mut doc = minimal();
    doc["datasources"] =
        serde_json::json!({ "primary": { "type": "postgres", "connection_secret": "DB" } });
    doc["pages"][0]["regions"] = serde_json::json!([{
        "id": "r", "type": "report",
        "source": { "datasource": "primary", "table": "users; drop table users" }
    }]);
    assert!(has_issue(&issues(&doc), IssueKind::Schema, "/table"));
}

#[test]
fn rejects_bad_slug_and_path() {
    let mut doc = minimal();
    doc["application"]["slug"] = "Bad_Slug".into();
    doc["pages"][0]["path"] = "/../admin".into();
    let found = issues(&doc);
    assert!(has_issue(&found, IssueKind::Schema, "/application/slug"));
    assert!(has_issue(&found, IssueKind::Schema, "/pages/0/path"));
}

#[test]
fn reports_duplicate_identifiers() {
    let mut doc = minimal();
    doc["pages"] = serde_json::json!([
        { "id": "home", "page_number": 1, "name": "A", "path": "/",
          "regions": [ { "id": "r1", "type": "region",
                         "items": [ { "name": "a", "type": "text" }, { "name": "a", "type": "text" } ] } ] },
        { "id": "home", "page_number": 1, "name": "B", "path": "/",
          "regions": [ { "id": "r1", "type": "region" } ] }
    ]);
    let found = issues(&doc);
    for needle in [
        "duplicate page id",
        "duplicate page number",
        "duplicate page path",
        "duplicate region id",
        "duplicate item name",
    ] {
        assert!(
            has_issue(&found, IssueKind::Semantic, needle),
            "missing `{needle}` in {found:?}"
        );
    }
}

#[test]
fn reports_broken_references() {
    let mut doc = minimal();
    doc["application"]["home_page"] = "missing".into();
    doc["application"]["navigation"] =
        serde_json::json!({ "items": [ { "label": "X", "page": "nowhere" } ] });
    doc["pages"][0]["regions"] = serde_json::json!([
        { "id": "f", "type": "form",
          "source": { "datasource": "ghost", "table": "t" },
          "items": [ { "name": "amount", "type": "number" } ],
          "buttons": [ { "name": "GO", "action": "navigate", "target_page": "elsewhere" } ] },
        { "id": "rep", "type": "report" }
    ]);
    doc["pages"][0]["validations"] =
        serde_json::json!([ { "id": "v", "type": "required", "item": "nope" } ]);
    doc["pages"][0]["actions"] = serde_json::json!([
        { "id": "a", "event": "change", "target": "amount",
          "execute": [ { "type": "show", "target": "phantom" }, { "type": "hide" } ] }
    ]);
    let found = issues(&doc);
    for needle in [
        "/application/home_page",
        "/application/navigation/items/0/page",
        "unknown datasource `ghost`",
        "unknown page `elsewhere`",
        "requires a source",
        "unknown item `nope`",
        "unknown item or region `phantom`",
        "requires a target",
    ] {
        assert!(
            has_issue(&found, IssueKind::Semantic, needle),
            "missing `{needle}` in {found:?}"
        );
    }
}

#[test]
fn reports_undeclared_roles() {
    let mut doc = minimal();
    doc["pages"][0]["authorization"] = serde_json::json!({ "roles": ["ADMIN"] });
    assert!(has_issue(
        &issues(&doc),
        IssueKind::Semantic,
        "role `ADMIN`"
    ));
}

#[test]
fn navigate_button_requires_target_page() {
    let mut doc = minimal();
    doc["pages"][0]["regions"] = serde_json::json!([
        { "id": "r", "type": "region", "buttons": [ { "name": "GO", "action": "navigate" } ] }
    ]);
    assert!(has_issue(&issues(&doc), IssueKind::Schema, "target_page"));
}

#[test]
fn parse_errors_are_reported_not_panicked() {
    let err = load("schema_version: [unclosed", Format::Yaml).unwrap_err();
    assert_eq!(err.issues[0].kind, IssueKind::Parse);
    let err = load("{", Format::Json).unwrap_err();
    assert_eq!(err.issues[0].kind, IssueKind::Parse);
}

#[test]
fn qualified_item_names_follow_apex_convention() {
    let v = load(PURCHASE_REQUEST, Format::Yaml).unwrap();
    let page = v.definition.page("request_form").unwrap();
    assert_eq!(page.qualified_item_name("amount"), "P10_AMOUNT");
    assert_eq!(page.all_items().count(), 6);
}

#[test]
fn datasource_secrets_must_use_the_application_prefix() {
    for secret in [
        "DATABASE_URL",
        "RUSTAPEX_ADMIN_TOKEN",
        "AWS_SECRET_ACCESS_KEY",
        "RUSTAPEX_DBX",
    ] {
        let mut doc = minimal();
        doc["datasources"] =
            serde_json::json!({ "primary": { "type": "postgres", "connection_secret": secret } });
        assert!(
            has_issue(
                &issues(&doc),
                IssueKind::Semantic,
                "/datasources/primary/connection_secret"
            ),
            "{secret} must be rejected"
        );
    }
    let mut doc = minimal();
    doc["datasources"] = serde_json::json!({ "primary": { "type": "postgres", "connection_secret": "RUSTAPEX_DB_PRIMARY" } });
    assert!(validate(&doc).is_ok());
}

fn form_page(items: serde_json::Value, validations: serde_json::Value) -> serde_json::Value {
    let mut doc = minimal();
    doc["datasources"] = serde_json::json!({ "primary": { "type": "postgres", "connection_secret": "RUSTAPEX_DB_PRIMARY" } });
    doc["pages"][0]["regions"] = serde_json::json!([
        { "id": "f", "type": "form", "source": { "datasource": "primary", "table": "t" },
          "items": items }
    ]);
    doc["pages"][0]["validations"] = validations;
    doc
}

#[test]
fn validation_parameters_are_checked() {
    let items = serde_json::json!([
        { "name": "code", "type": "text" },
        { "name": "amount", "type": "number" }
    ]);
    let ok = form_page(
        items.clone(),
        serde_json::json!([
            { "id": "a", "type": "min_length", "item": "code", "value": 2 },
            { "id": "b", "type": "max_length", "item": "code", "value": "10" },
            { "id": "c", "type": "greater_than", "item": "amount", "value": 0 },
            { "id": "d", "type": "less_than", "item": "amount", "value": "2026-12-31" },
            { "id": "e", "type": "range", "item": "amount", "min": 1, "max": 1 },
            { "id": "f", "type": "pattern", "item": "code", "value": "[A-Z]{2}-[0-9]+" },
            { "id": "g", "type": "email", "item": "code" }
        ]),
    );
    validate(&ok).unwrap();

    let bad = form_page(
        items,
        serde_json::json!([
            { "id": "a", "type": "min_length", "item": "code", "value": -1 },
            { "id": "b", "type": "max_length", "item": "code", "value": 2.5 },
            { "id": "c", "type": "greater_than", "item": "amount", "value": "lots" },
            { "id": "d", "type": "range", "item": "amount", "min": 10, "max": 1 },
            { "id": "e", "type": "pattern", "item": "code", "value": "(?=x)x" },
            { "id": "f", "type": "pattern", "item": "code", "value": 5 }
        ]),
    );
    let found = issues(&bad);
    for path in [
        "/pages/0/validations/0/value",
        "/pages/0/validations/1/value",
        "/pages/0/validations/2/value",
        "/pages/0/validations/3/min",
        "/pages/0/validations/4/value",
        "/pages/0/validations/5/value",
    ] {
        assert!(
            found
                .iter()
                .any(|i| i.kind == IssueKind::Semantic && i.path == path),
            "missing {path} in {found:?}"
        );
    }
}

#[test]
fn format_masks_must_be_supported_and_fit_the_item() {
    let ok = form_page(
        serde_json::json!([
            { "name": "amount", "type": "number", "format_mask": "999G999G990D00" },
            { "name": "due", "type": "date", "format_mask": "DD-MON-YYYY" },
            { "name": "total", "type": "display_only", "format_mask": "999G990" }
        ]),
        serde_json::json!([]),
    );
    validate(&ok).unwrap();
    let bad = form_page(
        serde_json::json!([
            { "name": "amount", "type": "number", "format_mask": "DD-MM-YYYY" },
            { "name": "due", "type": "date", "format_mask": "999" },
            { "name": "note", "type": "text", "format_mask": "999" },
            { "name": "odd", "type": "number", "format_mask": "$999" }
        ]),
        serde_json::json!([]),
    );
    let found = issues(&bad);
    for item in ["amount", "due", "note", "odd"] {
        let path = format!("/pages/0/regions[f]/items[{item}]/format_mask");
        assert!(
            found.iter().any(|i| i.path == path),
            "missing {path} in {found:?}"
        );
    }
}

#[test]
fn buttons_are_unique_per_page_and_one_form_per_page() {
    let mut doc = form_page(serde_json::json!([]), serde_json::json!([]));
    doc["pages"][0]["regions"] = serde_json::json!([
        { "id": "f1", "type": "form", "source": { "datasource": "primary", "table": "a" },
          "buttons": [ { "name": "SAVE", "action": "save" } ] },
        { "id": "box", "type": "container", "regions": [
            { "id": "f2", "type": "form", "source": { "datasource": "primary", "table": "b" },
              "buttons": [ { "name": "SAVE", "action": "save" } ] }
        ] }
    ]);
    let found = issues(&doc);
    assert!(has_issue(
        &found,
        IssueKind::Semantic,
        "duplicate button name `SAVE` on page"
    ));
    assert!(
        found
            .iter()
            .any(|i| i.path == "/pages/0/regions[f2]" && i.message.contains("at most one form"))
    );
}

#[test]
fn report_row_links_must_open_a_form_page() {
    let doc = |link: serde_json::Value, kind: &str| {
        serde_json::json!({
            "schema_version": "1.0",
            "application": { "id": "app_l", "name": "L", "slug": "links", "version": "0.1.0" },
            "datasources": { "primary": { "type": "postgres", "connection_secret": "RUSTAPEX_DB_PRIMARY" } },
            "pages": [
                { "id": "list", "page_number": 1, "name": "List", "path": "/", "regions": [
                    { "id": "r", "type": kind,
                      "source": { "datasource": "primary", "table": "t" }, "row_link": link } ] },
                { "id": "edit", "page_number": 2, "name": "Edit", "path": "/edit", "regions": [
                    { "id": "f", "type": "form", "source": { "datasource": "primary", "table": "t" } } ] },
                { "id": "about", "page_number": 3, "name": "About", "path": "/about" }
            ]
        })
    };
    validate(&doc(
        serde_json::json!({ "page": "edit", "label": "Open" }),
        "report",
    ))
    .unwrap();
    validate(&doc(
        serde_json::json!({ "page": "edit" }),
        "interactive_report",
    ))
    .unwrap();

    let found = issues(&doc(serde_json::json!({ "page": "ghost" }), "report"));
    assert!(has_issue(
        &found,
        IssueKind::Semantic,
        "unknown page `ghost`"
    ));
    let found = issues(&doc(serde_json::json!({ "page": "about" }), "report"));
    assert!(has_issue(&found, IssueKind::Semantic, "has no form region"));
    let found = issues(&doc(serde_json::json!({ "page": "edit" }), "form"));
    assert!(has_issue(
        &found,
        IssueKind::Semantic,
        "only report regions"
    ));
    // Unknown fields are refused by the schema.
    let found = issues(&doc(
        serde_json::json!({ "page": "edit", "href": "https://x" }),
        "report",
    ));
    assert!(found.iter().any(|i| i.kind == IssueKind::Schema));
}
