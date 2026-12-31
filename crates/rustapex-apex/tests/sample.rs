//! The synthetic sample export (`examples/apex/f100.sql`) and its migration report (E13-002).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::{Path, PathBuf};

use rustapex_apex::{Category, Error, Finding, Report, analyze_files, analyze_path};

fn sample() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/apex/f100.sql")
}

fn find<'a>(report: &'a Report, object: &str, name: &str) -> Vec<&'a Finding> {
    report
        .findings
        .iter()
        .filter(|f| f.object == object && f.name == name)
        .collect()
}

fn category(report: &Report, object: &str, name: &str) -> Category {
    let found = find(report, object, name);
    let own: Vec<_> = found
        .iter()
        .filter(|f| f.apex_type.is_some() || f.target.is_some())
        .collect();
    assert_eq!(own.len(), 1, "{object} {name}: {found:?}");
    own[0].category
}

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("rustapex-apex-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn the_sample_export_gets_a_report_in_five_categories() {
    let report = analyze_path(&sample()).unwrap();
    assert_eq!(report.format, "rustapex-apex-analysis");
    assert_eq!(report.version, 1);
    let app = &report.application;
    assert_eq!(app.id, Some(100));
    assert_eq!(app.name.as_deref(), Some("Asset Register"));
    assert_eq!(app.alias.as_deref(), Some("ASSETS"));
    assert_eq!(app.apex_release.as_deref(), Some("23.2.0"));
    assert_eq!(app.pages, 4);
    assert_eq!(report.source.files, ["f100.sql"]);

    let s = &report.summary;
    for c in Category::ALL {
        assert!(s.get(c) > 0, "no finding is {c:?}");
    }
    assert_eq!(
        (
            s.supported,
            s.with_changes,
            s.manual,
            s.unsupported,
            s.security_review,
            s.total
        ),
        (18, 9, 6, 5, 7, 45)
    );

    use Category::*;
    for (object, name, expected) in [
        ("page", "Assets", Supported),
        ("page", "Asset", WithChanges),
        ("region", "Assets", WithChanges),
        ("region", "Filters", Supported),
        ("region", "Asset", WithChanges),
        ("region", "Status", Manual),
        ("region", "Locations map", Unsupported),
        ("region", "Gauge", Unsupported),
        ("item", "P10_LOCATION", Supported),
        ("item", "P11_PURCHASED", Manual),
        ("item", "P11_COLOUR", Unsupported),
        ("button", "DELETE", Supported),
        ("validation", "Name is required", Supported),
        ("validation", "Asset number is unique", Manual),
        ("process", "Process form Asset", Supported),
        ("process", "Log change", Manual),
        ("lov", "LOCATIONS", Supported),
        ("lov", "MY_ASSETS", Manual),
        ("lov", "STATUSES", Supported),
        ("authorization", "Is asset admin", SecurityReview),
        ("application_process", "Set department", Manual),
        ("plugin", "COM.EXAMPLE.GAUGE", Unsupported),
    ] {
        assert_eq!(category(&report, object, name), expected, "{object} {name}");
    }

    // The report names the bind that is not an item of the page, with where it is.
    let ir = find(&report, "region", "Assets")[0];
    assert!(ir.message.contains(":G_DEPARTMENT"), "{}", ir.message);
    assert!(!ir.message.contains(":P10_LOCATION"));
    assert_eq!(
        (ir.page, ir.file.as_str(), ir.line),
        (Some(10), "f100.sql", 205)
    );
    assert_eq!(ir.target.as_deref(), Some("region:interactive_report"));

    // Security review comes on top of a component's own category.
    let log: Vec<_> = find(&report, "process", "Log change")
        .iter()
        .map(|f| f.category)
        .collect();
    assert_eq!(log, [Manual, SecurityReview, SecurityReview]);
    assert_eq!(
        find(&report, "page", "Public status")
            .iter()
            .filter(|f| f.category == SecurityReview)
            .count(),
        1
    );
    assert_eq!(find(&report, "column", "NAME")[0].category, SecurityReview);
    assert_eq!(find(&report, "item", "P11_NOTES").len(), 2);
}

#[test]
fn plsql_is_never_reported_as_converted() {
    let report = analyze_path(&sample()).unwrap();
    for f in &report.findings {
        let plsql = matches!(
            f.apex_type.as_deref(),
            Some(
                "NATIVE_PLSQL"
                    | "NATIVE_EXECUTE_PLSQL_CODE"
                    | "FUNC_BODY_RETURN_BOOLEAN"
                    | "FUNC_BODY_RETURNING_SQL"
                    | "NATIVE_FUNCTION_BODY"
            )
        );
        if plsql {
            assert!(
                matches!(f.category, Category::Manual | Category::SecurityReview),
                "{f:?}"
            );
        }
    }
}

#[test]
fn a_split_export_gives_the_same_report() {
    let text = std::fs::read_to_string(sample()).unwrap();
    let dir = temp("split");
    // Split at each `prompt --application/…` the way APEX names the files.
    let mut install = String::new();
    for (i, part) in text.split("prompt --application/").enumerate().skip(1) {
        let name = part.lines().next().unwrap().trim();
        let file = format!("application/{name}.sql");
        let path = dir.join(&file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, format!("prompt --application/{part}")).unwrap();
        install.push_str(&format!("@@{file}\n"));
        assert!(i < 100);
    }
    std::fs::write(dir.join("install.sql"), install).unwrap();
    std::fs::write(dir.join("README.txt"), "not read").unwrap();

    let whole = analyze_path(&sample()).unwrap();
    let split = analyze_path(&dir).unwrap();
    assert_eq!(split.summary, whole.summary);
    assert_eq!(split.application, whole.application);
    assert!(
        split
            .source
            .files
            .contains(&"application/pages/page_00010.sql".to_owned())
    );
    assert!(!split.source.files.iter().any(|f| f.ends_with(".txt")));
    let ir = split
        .findings
        .iter()
        .find(|f| f.object == "region" && f.name == "Assets")
        .unwrap();
    assert_eq!(
        (ir.page, ir.file.as_str()),
        (Some(10), "application/pages/page_00010.sql")
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_report_is_deterministic_json_and_markdown_cannot_be_broken_out_of() {
    let a = analyze_path(&sample()).unwrap().to_json();
    let b = analyze_path(&sample()).unwrap().to_json();
    assert_eq!(a, b);
    let json: serde_json::Value = serde_json::from_str(&a).unwrap();
    assert_eq!(json["format"], "rustapex-apex-analysis");
    assert_eq!(json["summary"]["total"], 45);
    assert_eq!(json["findings"][0]["category"], "supported");
    assert!(json["by_object"]["region"]["unsupported"].as_u64().unwrap() >= 2);

    let tricky = "wwv_flow_imp_page.create_page(p_id=>1, p_name=>'Evil` [x](javascript:alert(1))\n# Heading');";
    let report = analyze_files(&[("x.sql".to_owned(), tricky.to_owned())]).unwrap();
    let md = report.to_markdown();
    assert!(
        md.contains("`Evil  [x](javascript:alert(1)) # Heading`"),
        "{md}"
    );
    assert!(!md.contains("\n# Heading"));
}

#[test]
fn older_exports_name_their_page_on_each_call() {
    let text = "begin\n\
        wwv_flow_api.create_page(p_id=>5, p_flow_id=>wwv_flow.g_flow_id, p_name=>'Orders');\n\
        wwv_flow_api.create_page_item(p_id=>wwv_flow_api.id(9), p_flow_id=>wwv_flow.g_flow_id, p_flow_step_id=>5, p_name=>'P5_ID', p_display_as=>'NATIVE_HIDDEN');\n\
        wwv_flow_api.create_report_region(p_id=>wwv_flow_api.id(10), p_page_id=>5, p_name=>'Orders', p_source=>'select * from orders where id = :P5_ID', p_plug_source_type=>'NATIVE_SQL_REPORT');\n\
        end;";
    let report = analyze_files(&[("f200.sql".to_owned(), text.to_owned())]).unwrap();
    let item = report.findings.iter().find(|f| f.object == "item").unwrap();
    assert_eq!(item.page, Some(5));
    let region = report
        .findings
        .iter()
        .find(|f| f.object == "region")
        .unwrap();
    assert_eq!(
        (region.page, region.category),
        (Some(5), Category::Supported),
        "{region:?}"
    );
}

#[test]
fn what_is_not_an_export_is_refused() {
    let not = analyze_files(&[(
        "x.sql".to_owned(),
        "select 1 from dual;\nbegin null; end;\n/".to_owned(),
    )]);
    assert!(matches!(not, Err(Error::NotAnExport(_))), "{not:?}");

    let dir = temp("empty");
    std::fs::write(dir.join("notes.txt"), "x").unwrap();
    assert!(matches!(analyze_path(&dir), Err(Error::Empty(_))));
    assert!(matches!(
        analyze_path(&dir.join("missing.sql")),
        Err(Error::Io { .. })
    ));

    // Symbolic links are not followed, so an export cannot pull in files from elsewhere.
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(sample(), dir.join("linked.sql")).unwrap();
        assert!(matches!(analyze_path(&dir), Err(Error::Empty(_))));
    }
    let _ = std::fs::remove_dir_all(&dir);
}
