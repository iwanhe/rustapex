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
    assert_eq!(
        page.all_items().count(),
        7,
        "grid columns are not page items"
    );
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

// ---- Schema 1.1: query sources (E03-011) ----------------------------------------------------

/// A 1.1 document with a `department` item on page 10 and a report region using `source`.
fn with_query_source(source: serde_json::Value) -> serde_json::Value {
    serde_json::json!({
        "schema_version": "1.1",
        "application": { "id": "app_q", "name": "Q", "slug": "q", "version": "0.1.0" },
        "datasources": { "primary": { "type": "postgres", "connection_secret": "RUSTAPEX_DB_PRIMARY" } },
        "pages": [ {
            "id": "requests", "page_number": 10, "name": "Requests", "path": "/",
            "regions": [
                { "id": "filters", "type": "region",
                  "items": [ { "name": "department", "type": "text" }, { "name": "min_amount", "type": "number" } ] },
                { "id": "list", "type": "report", "source": source }
            ]
        } ]
    })
}

fn sql_source(statement: &str) -> serde_json::Value {
    serde_json::json!({
        "datasource": "primary",
        "query": { "type": "sql", "dialect": "postgres", "statement": statement }
    })
}

fn builder_source(filters: serde_json::Value) -> serde_json::Value {
    serde_json::json!({
        "datasource": "primary",
        "query": {
            "type": "query_builder",
            "source": { "table": "purchase_requests" },
            "select": ["id", "request_number", "amount"],
            "filters": filters
        }
    })
}

#[test]
fn sql_query_source_with_page_item_binds_validates() {
    let doc = with_query_source(sql_source(
        "select id, request_number, amount from purchase_requests \
         where dept = :P10_DEPARTMENT and amount >= :p10_min_amount",
    ));
    let v = validate(&doc).unwrap();
    let region = v.definition.pages[0].all_regions().nth(1).unwrap();
    assert!(region.query_source().is_some());
    assert!(region.table_source().is_none());
    // Canonical round trip keeps the tagged query shape.
    assert_eq!(
        v.document["pages"][0]["regions"][1]["source"]["query"]["type"],
        "sql"
    );
}

#[test]
fn sql_injection_and_multiple_statements_are_rejected() {
    for statement in [
        "select * from purchase_requests; drop table purchase_requests",
        "select * from purchase_requests where dept = :P10_DEPARTMENT; DROP TABLE users",
        "drop table purchase_requests",
        "with d as (delete from purchase_requests returning *) select * from d",
    ] {
        let found = issues(&with_query_source(sql_source(statement)));
        assert!(
            has_issue(
                &found,
                IssueKind::Semantic,
                "/regions[list]/source/query/statement"
            ),
            "{statement}: {found:?}"
        );
    }
}

#[test]
fn unknown_bind_variable_is_reported_with_its_path() {
    let found = issues(&with_query_source(sql_source(
        "select * from purchase_requests where dept = :P10_DEPT and x = :P20_DEPARTMENT",
    )));
    let binds: Vec<&Issue> = found
        .iter()
        .filter(|i| i.message.contains("unknown bind variable"))
        .collect();
    assert_eq!(binds.len(), 2, "{found:?}");
    assert!(binds.iter().all(|i| i.kind == IssueKind::Semantic
        && i.path == "/pages/0/regions[list]/source/query/statement"));
    assert!(binds[0].message.contains(":P10_DEPT"));
    assert!(binds[1].message.contains(":P20_DEPARTMENT")); // another page's item

    let found = issues(&with_query_source(builder_source(serde_json::json!([
        { "column": "department", "operator": "equals", "bind": "P10_NOPE" }
    ]))));
    assert!(has_issue(
        &found,
        IssueKind::Semantic,
        "/pages/0/regions[list]/source/query/filters/0/bind"
    ));
}

#[test]
fn query_builder_source_validates_and_checks_operands() {
    let ok = with_query_source(builder_source(serde_json::json!([
        { "column": "department", "operator": "equals", "bind": "P10_DEPARTMENT" },
        { "column": "status", "operator": "not_equals", "value": "CANCELLED" },
        { "column": "approved_at", "operator": "is_not_null" }
    ])));
    validate(&ok).unwrap();

    let found = issues(&with_query_source(builder_source(serde_json::json!([
        { "column": "a", "operator": "equals" },
        { "column": "b", "operator": "equals", "bind": "P10_DEPARTMENT", "value": 1 },
        { "column": "c", "operator": "is_null", "value": 1 }
    ]))));
    assert!(has_issue(&found, IssueKind::Semantic, "filters/0"));
    assert!(has_issue(&found, IssueKind::Semantic, "filters/1"));
    assert!(has_issue(&found, IssueKind::Semantic, "filters/2"));

    // Builder identifiers follow the column-name rules.
    let mut bad = builder_source(serde_json::json!([]));
    bad["query"]["select"] = serde_json::json!(["id; drop table x"]);
    assert!(has_issue(
        &issues(&with_query_source(bad)),
        IssueKind::Schema,
        "/source/query/select/0"
    ));
}

#[test]
fn query_source_order_and_key_must_be_selected_by_a_builder() {
    let mut source = builder_source(serde_json::json!([]));
    source["primary_key"] = "uuid".into();
    source["order_by"] = serde_json::json!([{ "column": "created_at", "direction": "desc" }]);
    let found = issues(&with_query_source(source));
    assert!(has_issue(
        &found,
        IssueKind::Semantic,
        "/source/primary_key"
    ));
    assert!(has_issue(
        &found,
        IssueKind::Semantic,
        "/source/order_by/0/column"
    ));
}

#[test]
fn query_sources_need_schema_1_1_a_report_and_a_matching_datasource() {
    let mut doc = with_query_source(sql_source("select 1 as id"));
    doc["schema_version"] = "1.0".into();
    assert!(has_issue(
        &issues(&doc),
        IssueKind::Semantic,
        "schema_version"
    ));

    let mut doc = with_query_source(sql_source("select 1 as id"));
    doc["pages"][0]["regions"][1]["type"] = "form".into();
    assert!(has_issue(
        &issues(&doc),
        IssueKind::Semantic,
        "only report, chart, KPI and cards regions"
    ));

    let mut doc = with_query_source(sql_source("select 1 as id"));
    doc["pages"][0]["regions"][1]["source"]["datasource"] = "other".into();
    assert!(has_issue(
        &issues(&doc),
        IssueKind::Semantic,
        "unknown datasource"
    ));

    let mut doc = with_query_source(sql_source("select 1 as id"));
    doc["pages"][0]["regions"][1]["source"]["query"]["dialect"] = "sqlite".into();
    assert!(has_issue(
        &issues(&doc),
        IssueKind::Schema,
        "/query/dialect"
    ));
    // `oracle` is a dialect since 1.8, but not one a PostgreSQL datasource runs.
    let mut doc = with_query_source(sql_source("select 1 as id from dual"));
    doc["pages"][0]["regions"][1]["source"]["query"]["dialect"] = "oracle".into();
    assert!(has_issue(
        &issues(&doc),
        IssueKind::Semantic,
        "does not match datasource"
    ));
}

#[test]
fn row_link_on_a_query_report_needs_a_primary_key() {
    let mut doc = with_query_source(sql_source("select id from purchase_requests"));
    doc["pages"][0]["regions"][1]["row_link"] = serde_json::json!({ "page": "edit" });
    doc["pages"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({
            "id": "edit", "page_number": 11, "name": "Edit", "path": "/edit",
            "regions": [ { "id": "f", "type": "form",
                           "source": { "datasource": "primary", "table": "purchase_requests" } } ]
        }));
    assert!(has_issue(
        &issues(&doc),
        IssueKind::Semantic,
        "/source/primary_key"
    ));
    doc["pages"][0]["regions"][1]["source"]["primary_key"] = "id".into();
    validate(&doc).unwrap();
}

#[test]
fn table_and_query_shapes_cannot_be_mixed() {
    let mut source = sql_source("select 1");
    source["table"] = "t".into();
    assert!(has_issue(
        &issues(&with_query_source(source)),
        IssueKind::Schema,
        "/source"
    ));
}

#[test]
fn version_1_0_documents_stay_valid_and_upgrade_as_a_no_op() {
    for src in [HELLO, PURCHASE_REQUEST] {
        let doc = parse(src, Format::Yaml).unwrap();
        let before = validate(&doc).unwrap();
        let after = upgrade(&doc).unwrap();
        assert_eq!(after.definition.schema_version, SCHEMA_VERSION);
        let mut expected = before.definition.clone();
        expected.schema_version = SCHEMA_VERSION.to_owned();
        assert_eq!(after.definition, expected, "only the version changes");
        // Upgrading a current document changes nothing.
        assert_eq!(upgrade(&after.document).unwrap(), after);
    }
    // An invalid document is not upgraded.
    let mut bad = minimal();
    bad["application"]["slug"] = "Bad".into();
    assert!(upgrade(&bad).is_err());
}

#[test]
fn unknown_schema_version_is_rejected() {
    let mut doc = minimal();
    doc["schema_version"] = "2.0".into();
    assert!(has_issue(
        &issues(&doc),
        IssueKind::Schema,
        "/schema_version"
    ));
}

// ---- Publish checks (#129) --------------------------------------------------------------------

#[test]
fn table_report_may_only_sort_by_its_columns() {
    let doc = |order: &str| {
        serde_json::json!({
            "schema_version": "1.0",
            "application": { "id": "app_s", "name": "S", "slug": "sorts", "version": "0.1.0" },
            "datasources": { "primary": { "type": "postgres", "connection_secret": "RUSTAPEX_DB_PRIMARY" } },
            "pages": [ { "id": "list", "page_number": 1, "name": "List", "path": "/", "regions": [
                { "id": "requests", "type": "report",
                  "source": { "datasource": "primary", "table": "t", "columns": ["id", "title"],
                              "order_by": [ { "column": "title" }, { "column": order, "direction": "desc" } ] } } ] } ]
        })
    };
    validate(&doc("id")).unwrap();
    let found = issues(&doc("created_at"));
    assert!(found.iter().any(|i| i.kind == IssueKind::Semantic
        && i.path == "/pages/0/regions[requests]/source/order_by/1/column"
        && i.message.contains("`created_at`")));
    // Without a column list the table's own columns decide at run time.
    let mut open = doc("created_at");
    open["pages"][0]["regions"][0]["source"]
        .as_object_mut()
        .unwrap()
        .remove("columns");
    validate(&open).unwrap();
}

#[test]
fn application_time_zone_must_be_an_iana_name() {
    let with_tz = |tz: &str| {
        let mut doc = minimal();
        doc["application"]["settings"] = serde_json::json!({ "timezone": tz });
        doc
    };
    for good in [
        "Asia/Jakarta",
        "UTC",
        "Europe/Amsterdam",
        "America/Argentina/Buenos_Aires",
    ] {
        validate(&with_tz(good)).unwrap_or_else(|e| panic!("{good}: {e:?}"));
    }
    for bad in ["Mars/Olympus", "asia/jakarta", "+07:00", "WIB", ""] {
        let found = issues(&with_tz(bad));
        assert!(
            found
                .iter()
                .any(|i| i.path == "/application/settings/timezone"),
            "{bad} was accepted"
        );
    }
}

// ---- Dynamic actions (#49, ADR-0021) --------------------------------------------------------

fn with_actions(actions: serde_json::Value) -> serde_json::Value {
    let mut doc = minimal();
    doc["pages"][0]["regions"] = serde_json::json!([
        { "id": "main", "type": "region",
          "items": [ { "name": "amount", "type": "number" }, { "name": "level", "type": "hidden" } ],
          "buttons": [ { "name": "SAVE", "action": "save" }, { "name": "BACK", "action": "navigate", "target_page": "home" } ] }
    ]);
    doc["pages"][0]["actions"] = actions;
    doc
}

#[test]
fn dynamic_actions_that_the_runtime_runs_validate() {
    validate(&with_actions(serde_json::json!([
        { "id": "threshold", "event": "change", "target": "amount",
          "condition": { "operator": "greater_than", "value": 100 },
          "execute": [ { "type": "show", "target": "level" }, { "type": "hide", "target": "main" },
                       { "type": "set_value", "target": "level", "value": "HIGH" },
                       { "type": "enable", "target": "amount" }, { "type": "alert", "value": "High." } ] },
        { "id": "start", "event": "load", "execute": [ { "type": "disable", "target": "level" } ] },
        { "id": "go", "event": "click", "target": "main",
          "execute": [ { "type": "navigate", "target": "home" }, { "type": "submit", "value": "SAVE" },
                       { "type": "refresh", "target": "main" } ] },
        { "id": "stamp", "event": "before_save", "target": "amount",
          "condition": { "operator": "is_not_null" },
          "execute": [ { "type": "set_value", "target": "level", "value": null } ] }
    ])))
    .unwrap();
}

#[test]
fn dynamic_actions_are_checked_against_what_the_runtime_can_run() {
    let cases = [
        (
            serde_json::json!({ "id": "a", "event": "click", "target": "amount",
                "execute": [ { "type": "show", "target": "level" } ] }),
            "/pages/0/actions/0/execute/0/type",
            "cannot run `show`",
        ),
        (
            serde_json::json!({ "id": "a", "event": "submit",
                "execute": [ { "type": "alert", "value": "x" } ] }),
            "/pages/0/actions/0/execute/0/type",
            "allowed: set_value",
        ),
        (
            serde_json::json!({ "id": "a", "event": "change", "target": "amount",
                "execute": [ { "type": "execute_query", "target": "main" } ] }),
            "/pages/0/actions/0/execute/0/type",
            "is not supported",
        ),
        (
            serde_json::json!({ "id": "a", "event": "change", "target": "main",
                "execute": [ { "type": "alert", "value": "x" } ] }),
            "/pages/0/actions/0/target",
            "listens to an item",
        ),
        (
            serde_json::json!({ "id": "a", "event": "click",
                "execute": [ { "type": "alert", "value": "x" } ] }),
            "/pages/0/actions/0/target",
            "needs a target",
        ),
        (
            serde_json::json!({ "id": "a", "event": "load",
                "condition": { "operator": "is_null" },
                "execute": [ { "type": "show", "target": "level" } ] }),
            "/pages/0/actions/0/condition",
            "set `target`",
        ),
        (
            serde_json::json!({ "id": "a", "event": "load", "target": "main",
                "condition": { "operator": "is_null" },
                "execute": [ { "type": "show", "target": "level" } ] }),
            "/pages/0/actions/0/condition",
            "must be an item",
        ),
        (
            serde_json::json!({ "id": "a", "event": "change", "target": "amount",
                "condition": { "operator": "equals" },
                "execute": [ { "type": "show", "target": "level" } ] }),
            "/pages/0/actions/0/condition/value",
            "needs a value",
        ),
        (
            serde_json::json!({ "id": "a", "event": "change", "target": "amount",
                "condition": { "operator": "is_null", "value": 1 },
                "execute": [ { "type": "show", "target": "level" } ] }),
            "/pages/0/actions/0/condition/value",
            "takes no value",
        ),
        (
            serde_json::json!({ "id": "a", "event": "change", "target": "amount",
                "execute": [ { "type": "set_value", "target": "main", "value": 1 } ] }),
            "/pages/0/actions/0/execute/0/target",
            "targets an item",
        ),
        (
            serde_json::json!({ "id": "a", "event": "change", "target": "amount",
                "execute": [ { "type": "refresh", "target": "main" } ] }),
            "/pages/0/actions/0/execute/0/type",
            "cannot run `refresh`",
        ),
        (
            serde_json::json!({ "id": "a", "event": "click", "target": "amount",
                "execute": [ { "type": "refresh", "target": "amount" } ] }),
            "/pages/0/actions/0/execute/0/target",
            "targets a region",
        ),
        (
            serde_json::json!({ "id": "a", "event": "change", "target": "amount",
                "execute": [ { "type": "alert" } ] }),
            "/pages/0/actions/0/execute/0/value",
            "message text",
        ),
        (
            serde_json::json!({ "id": "a", "event": "click", "target": "main",
                "execute": [ { "type": "submit", "value": "BACK" } ] }),
            "/pages/0/actions/0/execute/0/value",
            "does not submit",
        ),
        (
            serde_json::json!({ "id": "a", "event": "click", "target": "main",
                "execute": [ { "type": "submit", "value": "LAUNCH" } ] }),
            "/pages/0/actions/0/execute/0/value",
            "unknown button",
        ),
        (
            serde_json::json!({ "id": "a", "event": "change", "target": "amount",
                "execute": [ { "type": "show", "target": "level", "value": "x" } ] }),
            "/pages/0/actions/0/execute/0/value",
            "takes no value",
        ),
    ];
    for (action, path, needle) in cases {
        let found = issues(&with_actions(serde_json::json!([action])));
        assert!(
            found
                .iter()
                .any(|i| i.path == path && i.message.contains(needle)),
            "missing `{needle}` at {path} in {found:?}"
        );
    }
}

// ---- Session 15: APP_USER, query lists of values (#124), cascading lists (#122) -------------

#[test]
fn app_user_is_a_valid_bind_in_sql_and_builder_queries() {
    validate(&with_query_source(sql_source(
        "select id from purchase_requests where requested_by = :APP_USER",
    )))
    .unwrap();
    validate(&with_query_source(builder_source(serde_json::json!([
        { "column": "requested_by", "operator": "equals", "bind": "APP_USER" }
    ]))))
    .unwrap();
    assert!(is_application_bind(":app_user"));
    assert!(!is_application_bind("P10_APP_USER"));
}

/// Page 10 with `department` (text), `cost_center` (select with `lov`) and `city`.
fn with_lov(lov: serde_json::Value) -> serde_json::Value {
    serde_json::json!({
        "schema_version": "1.1",
        "application": { "id": "app_l", "name": "L", "slug": "l", "version": "0.1.0" },
        "datasources": { "primary": { "type": "postgres", "connection_secret": "RUSTAPEX_DB_PRIMARY" } },
        "pages": [ {
            "id": "edit", "page_number": 10, "name": "Edit", "path": "/",
            "regions": [ { "id": "main", "type": "region", "items": [
                { "name": "department", "type": "text" },
                { "name": "cost_center", "type": "select", "lov": lov }
            ] } ]
        } ]
    })
}

fn sql_lov(statement: &str) -> serde_json::Value {
    serde_json::json!({
        "datasource": "primary",
        "query": { "type": "sql", "dialect": "postgres", "statement": statement }
    })
}

#[test]
fn query_lov_parses_and_lists_its_item_dependencies() {
    let v = validate(&with_lov(sql_lov(
        "select name, code from cost_centers where department = :P10_DEPARTMENT and owner = :APP_USER",
    )))
    .unwrap();
    let page = &v.definition.pages[0];
    let lov = page.all_items().nth(1).unwrap().lov.as_ref().unwrap();
    assert!(matches!(lov, model::Lov::Query { .. }));
    assert_eq!(lov.datasource(), Some("primary"));
    assert_eq!(lov.depends_on(page), ["department"]);
}

#[test]
fn query_lov_rejects_bad_sql_unknown_binds_its_own_item_and_schema_1_0() {
    for (statement, needle) in [
        ("delete from cost_centers", "/lov/query/statement"),
        (
            "select name, code from t where d = :P10_NOPE",
            "unknown bind variable",
        ),
        (
            "select name, code from t where code = :P10_COST_CENTER",
            "cannot depend on its own item",
        ),
    ] {
        let found = issues(&with_lov(sql_lov(statement)));
        assert!(
            has_issue(&found, IssueKind::Semantic, needle),
            "{statement}: {found:?}"
        );
    }
    let mut doc = with_lov(sql_lov("select name, code from cost_centers"));
    doc["schema_version"] = "1.0".into();
    assert!(has_issue(
        &issues(&doc),
        IssueKind::Semantic,
        "need `schema_version: \"1.1\"`"
    ));
    let mut doc = with_lov(sql_lov("select name, code from cost_centers"));
    doc["pages"][0]["regions"][0]["items"][1]["lov"]["datasource"] = "other".into();
    assert!(has_issue(
        &issues(&doc),
        IssueKind::Semantic,
        "unknown datasource `other`"
    ));
}

#[test]
fn builder_lov_selects_exactly_two_columns() {
    let lov = |select: serde_json::Value| {
        serde_json::json!({
            "datasource": "primary",
            "query": { "type": "query_builder", "source": { "table": "cost_centers" }, "select": select }
        })
    };
    validate(&with_lov(lov(serde_json::json!(["name", "code"])))).unwrap();
    for select in [
        serde_json::json!(["name"]),
        serde_json::json!(["name", "code", "x"]),
    ] {
        let found = issues(&with_lov(lov(select.clone())));
        assert!(
            has_issue(&found, IssueKind::Semantic, "exactly two columns"),
            "{select}: {found:?}"
        );
    }
}

fn table_lov(parents: serde_json::Value) -> serde_json::Value {
    serde_json::json!({
        "datasource": "primary", "table": "cost_centers",
        "value_column": "code", "label_column": "name", "parents": parents
    })
}

#[test]
fn cascading_table_lov_parents_must_be_other_items_on_the_page() {
    let v = validate(&with_lov(table_lov(serde_json::json!([
        { "item": "department", "column": "department_code" }
    ]))))
    .unwrap();
    let page = &v.definition.pages[0];
    assert_eq!(
        page.all_items()
            .nth(1)
            .unwrap()
            .lov
            .as_ref()
            .unwrap()
            .depends_on(page),
        ["department"]
    );
    for (parents, needle) in [
        (
            serde_json::json!([{ "item": "nope", "column": "x" }]),
            "unknown item `nope`",
        ),
        (
            serde_json::json!([{ "item": "cost_center", "column": "x" }]),
            "cannot depend on its own item",
        ),
        (
            serde_json::json!([{ "item": "department", "column": "a" }, { "item": "department", "column": "b" }]),
            "listed twice",
        ),
    ] {
        let found = issues(&with_lov(table_lov(parents.clone())));
        assert!(
            has_issue(&found, IssueKind::Semantic, needle),
            "{parents}: {found:?}"
        );
    }
    // Unknown keys in a parent are schema errors.
    let found = issues(&with_lov(table_lov(serde_json::json!([
        { "item": "department", "column": "x", "where": "1=1" }
    ]))));
    assert!(
        found.iter().any(|i| i.kind == IssueKind::Schema),
        "{found:?}"
    );
}

#[test]
fn lists_of_values_that_depend_on_each_other_in_a_circle_are_rejected() {
    let mut doc = with_lov(table_lov(serde_json::json!([
        { "item": "department", "column": "department_code" }
    ])));
    // department's list depends on cost_center (through a bind) → circle.
    doc["pages"][0]["regions"][0]["items"][0] = serde_json::json!({
        "name": "department", "type": "select",
        "lov": sql_lov("select name, code from departments where code in (select department_code from cost_centers where code = :P10_COST_CENTER)")
    });
    let found = issues(&doc);
    let circles: Vec<&Issue> = found
        .iter()
        .filter(|i| i.message.contains("in a circle"))
        .collect();
    assert_eq!(circles.len(), 1, "{found:?}");
    assert!(
        circles[0].path.ends_with("/items[cost_center]/lov"),
        "{found:?}"
    );
}
