//! The importer on the synthetic sample export (E13-003): the draft always validates, SQL uses
//! RustAPEX binds, and what is left out or changed is listed.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::{Path, PathBuf};

use rustapex_apex::{
    DatasourceKind, Error, ImportError, ImportOptions, Note, import_files, import_path,
};
use serde_json::{Value, json};

fn sample() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/apex/f100.sql")
}

fn page<'a>(doc: &'a Value, id: &str) -> &'a Value {
    doc["pages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == id)
        .unwrap_or_else(|| panic!("no page {id}"))
}

fn region<'a>(page: &'a Value, id: &str) -> Option<&'a Value> {
    page["regions"].as_array()?.iter().find(|r| r["id"] == id)
}

fn note<'a>(notes: &'a [Note], object: &str, name: &str) -> &'a Note {
    notes
        .iter()
        .find(|n| n.object == object && n.name == name)
        .unwrap_or_else(|| panic!("no note on {object} {name}: {notes:#?}"))
}

#[test]
fn the_sample_imports_into_a_valid_oracle_draft() {
    let (report, imported) = import_path(&sample(), &ImportOptions::default()).unwrap();
    assert_eq!(report.summary.total, 45);
    let doc = &imported.document;
    let def = &imported.validated.definition;
    assert_eq!(def.application.slug, "assets");
    assert_eq!(def.application.name, "Asset Register");
    assert_eq!(
        doc["datasources"],
        json!({ "apex": { "type": "oracle", "connection_secret": "RUSTAPEX_DB_APEX" } })
    );
    assert_eq!(doc["application"]["home_page"], "home");
    assert_eq!(
        doc["application"]["security"]["roles"],
        json!(["ASSET_ADMIN", "IS_ASSET_ADMIN"])
    );
    assert_eq!(
        doc["application"]["navigation"]["items"],
        json!([ { "label": "Assets", "page": "assets" } ])
    );
    let pages: Vec<_> = def
        .pages
        .iter()
        .map(|p| (p.page_number, p.path.as_str()))
        .collect();
    assert_eq!(
        pages,
        [(1, "/"), (10, "/assets"), (11, "/asset"), (20, "/status")]
    );

    // The chart's series query runs on the Oracle datasource, its columns read from the SELECT.
    let chart = region(page(doc, "home"), "assets_by_status").unwrap();
    assert_eq!(chart["source"]["query"]["dialect"], "oracle");
    assert_eq!(
        chart["chart"],
        json!({ "type": "bar", "label_column": "status", "value_columns": ["n"] })
    );
    // A shared table LOV.
    let filters = region(page(doc, "assets"), "filters").unwrap();
    assert_eq!(
        filters["items"][0],
        json!({ "name": "location", "type": "select", "label": "Location",
                "lov": { "datasource": "apex", "table": "locations", "value_column": "code", "label_column": "name" } })
    );
    // The authorization scheme guards the page as a role.
    assert_eq!(
        page(doc, "asset")["authorization"],
        json!({ "roles": ["IS_ASSET_ADMIN"] })
    );
    assert_eq!(page(doc, "asset")["type"], "modal");

    let notes = &imported.notes;
    assert!(
        note(notes, "region", "Assets")
            .message
            .contains(":G_DEPARTMENT")
    );
    assert!(note(notes, "region", "Asset").message.contains("read-only"));
    assert_eq!(note(notes, "process", "Log change").action, "left_out");
    assert!(
        note(notes, "process", "Log change")
            .message
            .contains("PL/SQL")
    );
    assert_eq!(note(notes, "page", "Public status").action, "changed");
    assert_eq!(note(notes, "item", "P11_COLOUR").action, "left_out");
    // No PL/SQL reaches the draft.
    let text = doc.to_string().to_ascii_lowercase();
    for word in [
        "begin",
        "execute immediate",
        "htp.p",
        "apex_acl",
        "apex_escape",
        "&p11_",
        "javascript",
    ] {
        assert!(!text.contains(word), "{word} in the draft");
    }
}

#[test]
fn on_postgres_the_form_is_kept() {
    let options = ImportOptions {
        kind: DatasourceKind::Postgres,
        connection_secret: "RUSTAPEX_DB_ASSETS".to_owned(),
        datasource: "primary".to_owned(),
        slug: Some("asset-register".to_owned()),
    };
    let (_, imported) = import_path(&sample(), &options).unwrap();
    let doc = &imported.document;
    assert_eq!(doc["application"]["slug"], "asset-register");
    let form = region(page(doc, "asset"), "asset").unwrap();
    assert_eq!(form["type"], "form");
    assert_eq!(
        form["source"],
        json!({ "datasource": "primary", "table": "assets", "primary_key": "asset_no" })
    );
    let items: Vec<_> = form["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["name"].as_str().unwrap())
        .collect();
    assert_eq!(items, ["asset_no", "name", "purchased"]);
    assert_eq!(form["items"][1]["required"], true);
    let buttons: Vec<_> = form["buttons"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| (b["name"].as_str().unwrap(), b["action"].as_str().unwrap()))
        .collect();
    assert_eq!(buttons, [("SAVE", "save"), ("DELETE", "delete")]);
    let chart = region(page(doc, "home"), "assets_by_status").unwrap();
    assert_eq!(chart["source"]["query"]["dialect"], "postgres");
}

#[test]
fn sql_is_rewritten_to_binds_and_what_does_not_validate_is_left_out() {
    let text = r#"
begin
wwv_flow_imp.create_flow(p_id=>wwv_flow.g_flow_id, p_name=>'Orders', p_alias=>'ORDERS');
wwv_flow_imp_page.create_page(p_id=>5, p_name=>'Orders', p_alias=>'ORDERS');
wwv_flow_imp_page.create_page_plug(p_id=>wwv_flow_imp.id(1), p_plug_name=>'Search', p_plug_display_sequence=>1);
wwv_flow_imp_page.create_page_item(p_id=>wwv_flow_imp.id(2), p_name=>'P5_STATUS', p_item_plug_id=>wwv_flow_imp.id(1), p_display_as=>'NATIVE_SELECT_LIST', p_lov=>'STATIC:Open;O,Closed;C');
wwv_flow_imp_page.create_page_item(p_id=>wwv_flow_imp.id(3), p_name=>'P5_TEXT', p_item_plug_id=>wwv_flow_imp.id(1), p_prompt=>'Text');
wwv_flow_imp_page.create_page_plug(p_id=>wwv_flow_imp.id(4), p_plug_name=>'Orders', p_plug_display_sequence=>2, p_plug_source_type=>'NATIVE_SQL_REPORT',
  p_plug_source=>'select order_no, status from #OWNER#.orders where status = nvl(:P5_STATUS, status) and note like ''%''||&P5_TEXT.||''%'' and owner = v(''APP_USER'')');
wwv_flow_imp_page.create_page_plug(p_id=>wwv_flow_imp.id(5), p_plug_name=>'Purge', p_plug_display_sequence=>3, p_plug_source_type=>'NATIVE_SQL_REPORT',
  p_plug_source=>'delete from orders');
wwv_flow_imp_page.create_page_validation(p_id=>wwv_flow_imp.id(6), p_validation_name=>'Code', p_validation=>'P5_TEXT', p_validation_type=>'REGULAR_EXPRESSION', p_validation2=>'^[A-Z]+$', p_error_message=>'#LABEL# is letters.');
end;
"#;
    let (_, imported) = import_files(
        &[("f9.sql".to_owned(), text.to_owned())],
        &ImportOptions::default(),
    )
    .unwrap();
    let doc = &imported.document;
    let p = page(doc, "orders");
    let report = region(p, "orders").unwrap();
    assert_eq!(
        report["source"]["query"]["statement"],
        "select order_no, status from orders where status = nvl(:P5_STATUS, status) and note like '%'||:P5_TEXT||'%' and owner = :APP_USER"
    );
    assert_eq!(
        region(p, "search").unwrap()["items"][0]["lov"],
        json!({ "static": [ { "value": "O", "label": "Open" }, { "value": "C", "label": "Closed" } ] })
    );
    assert_eq!(
        p["validations"][0],
        json!({ "id": "code", "type": "pattern", "item": "text", "value": "^[A-Z]+$", "message": "The value is letters." })
    );
    // `delete from orders` does not validate as a report query, so the region is left out.
    assert!(region(p, "purge").is_none());
    let purge = note(&imported.notes, "region", "purge");
    assert!(
        purge.message.starts_with("it did not validate"),
        "{purge:?}"
    );
    assert_eq!(note(&imported.notes, "region", "Orders").action, "changed");
}

#[test]
fn bad_options_and_empty_exports_are_refused() {
    let bad = ImportOptions {
        connection_secret: "DATABASE_URL".to_owned(),
        ..ImportOptions::default()
    };
    assert!(matches!(
        import_path(&sample(), &bad),
        Err(Error::Import(ImportError::Option(_)))
    ));
    let bad = ImportOptions {
        datasource: "Bad Name".to_owned(),
        ..ImportOptions::default()
    };
    assert!(matches!(
        import_path(&sample(), &bad),
        Err(Error::Import(ImportError::Option(_)))
    ));
    let shared_only =
        "wwv_flow_imp_shared.create_list_of_values(p_id=>wwv_flow_imp.id(1), p_lov_name=>'X');";
    assert!(matches!(
        import_files(
            &[("x.sql".to_owned(), shared_only.to_owned())],
            &ImportOptions::default()
        ),
        Err(Error::Import(ImportError::NoPages))
    ));
    let global_only = "wwv_flow_imp_page.create_page(p_id=>0, p_name=>'Global Page');";
    assert!(matches!(
        import_files(
            &[("x.sql".to_owned(), global_only.to_owned())],
            &ImportOptions::default()
        ),
        Err(Error::Import(ImportError::NoPages))
    ));
}
