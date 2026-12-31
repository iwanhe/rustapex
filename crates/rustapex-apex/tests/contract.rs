//! The report's contract with its readers (E13-004, ADR-0046): the JSON Schema of version 1,
//! the example report next to the sample export, and the checks a reader can run.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::{Path, PathBuf};

use rustapex_apex::{SCHEMA_V1, analyze_path, check_report};
use serde_json::{Value, json};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn report() -> Value {
    serde_json::from_str(
        &analyze_path(&root().join("examples/apex/f100.sql"))
            .unwrap()
            .to_json(),
    )
    .unwrap()
}

type Change = Box<dyn Fn(&mut Value)>;

fn problems(v: &Value) -> Vec<String> {
    check_report(v).err().unwrap_or_default()
}

#[test]
fn the_report_meets_its_schema() {
    let schema: Value = serde_json::from_str(SCHEMA_V1).unwrap();
    assert_eq!(
        schema["properties"]["format"]["const"],
        rustapex_apex::FORMAT
    );
    assert_eq!(
        schema["properties"]["version"]["const"],
        rustapex_apex::VERSION
    );
    assert_eq!(check_report(&report()), Ok(()));
}

/// `examples/apex/f100.report.json` is what the analyzer writes for the sample; set
/// `RUSTAPEX_UPDATE_APEX_EXAMPLE=1` to write it again after a change to the analyzer.
#[test]
fn the_example_report_is_current() {
    let path = root().join("examples/apex/f100.report.json");
    let mut current = report();
    if std::env::var_os("RUSTAPEX_UPDATE_APEX_EXAMPLE").is_some() {
        std::fs::write(
            &path,
            serde_json::to_string_pretty(&current).unwrap() + "\n",
        )
        .unwrap();
    }
    let mut example: Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(
        check_report(&example),
        Ok(()),
        "the example meets the contract"
    );
    // Only the version of RustAPEX that wrote it may differ.
    example["generator"] = json!("");
    current["generator"] = json!("");
    assert_eq!(
        example, current,
        "regenerate with RUSTAPEX_UPDATE_APEX_EXAMPLE=1"
    );
}

#[test]
fn readers_may_meet_fields_they_do_not_know() {
    let mut r = report();
    r["new_section"] = json!({ "x": 1 });
    r["findings"][0]["confidence"] = json!(0.9);
    r["application"]["theme"] = json!("Universal Theme");
    assert_eq!(check_report(&r), Ok(()));
}

#[test]
fn reports_that_break_the_contract_are_refused() {
    let cases: Vec<(&str, Change, &str)> = vec![
        (
            "another format",
            Box::new(|r| r["format"] = json!("apex2next")),
            "/format",
        ),
        (
            "another version",
            Box::new(|r| r["version"] = json!(2)),
            "/version",
        ),
        (
            "no findings",
            Box::new(|r| {
                r.as_object_mut().unwrap().remove("findings");
            }),
            "findings",
        ),
        (
            "an unknown category",
            Box::new(|r| r["findings"][0]["category"] = json!("partial")),
            "/findings/0/category",
        ),
        (
            "a line 0",
            Box::new(|r| r["findings"][0]["line"] = json!(0)),
            "/findings/0/line",
        ),
        (
            "a page as text",
            Box::new(|r| r["findings"][5]["page"] = json!("10")),
            "/findings/5/page",
        ),
        (
            "an upper-case object",
            Box::new(|r| r["findings"][0]["object"] = json!("Page")),
            "/findings/0/object",
        ),
        (
            "a target that is not a name",
            Box::new(|r| r["findings"][0]["target"] = json!("<b>x</b>")),
            "/findings/0/target",
        ),
        (
            "no files read",
            Box::new(|r| r["source"]["files"] = json!([])),
            "/source/files",
        ),
        (
            "a summary that does not add up",
            Box::new(|r| r["summary"]["manual"] = json!(99)),
            "/summary/manual",
        ),
        (
            "a total that does not add up",
            Box::new(|r| r["summary"]["total"] = json!(1)),
            "/summary/total",
        ),
        (
            "counts for a kind with no finding",
            Box::new(|r| r["by_object"]["map"] = r["by_object"]["page"].clone()),
            "/by_object/map",
        ),
        (
            "a kind without counts",
            Box::new(|r| {
                r["by_object"].as_object_mut().unwrap().remove("region");
            }),
            "/by_object",
        ),
        (
            "a finding in a file not read",
            Box::new(|r| r["findings"][3]["file"] = json!("other.sql")),
            "/findings/3/file",
        ),
    ];
    for (what, change, at) in cases {
        let mut r = report();
        change(&mut r);
        let found = problems(&r);
        assert!(
            found.iter().any(|p| p.contains(at)),
            "{what}: expected a problem at {at}, got {found:?}"
        );
    }
    assert!(!problems(&json!([])).is_empty());
    assert!(!problems(&json!(null)).is_empty());
}
