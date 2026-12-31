//! `rustapex apex analyze` on the synthetic sample export (E13-002).
#![allow(clippy::unwrap_used)]

use std::path::Path;
use std::process::Command;

fn rustapex(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_rustapex"))
        .args(args)
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))
        .output()
        .unwrap()
}

#[test]
fn analyze_writes_the_json_report_and_fails_on_request() {
    let out_file =
        std::env::temp_dir().join(format!("rustapex-apex-report-{}.json", std::process::id()));
    let out_path = out_file.to_string_lossy().into_owned();
    let out = rustapex(&[
        "apex",
        "analyze",
        "examples/apex/f100.sql",
        "--format",
        "json",
        "-o",
        &out_path,
    ]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(String::from_utf8_lossy(&out.stderr).contains("45 findings"));
    let report: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&out_file).unwrap()).unwrap();
    assert_eq!(report["format"], "rustapex-apex-analysis");
    assert_eq!(report["version"], 1);
    let _ = std::fs::remove_file(&out_file);

    let out = rustapex(&["apex", "analyze", "examples/apex/f100.sql"]);
    assert!(out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stdout).starts_with("# Migration report: `Asset Register`")
    );

    let out = rustapex(&[
        "apex",
        "analyze",
        "examples/apex/f100.sql",
        "--fail-on",
        "unsupported",
    ]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("Unsupported"));

    let out = rustapex(&["apex", "analyze", "examples/hello-world/app.yaml"]);
    assert!(!out.status.success());
}

#[test]
fn import_writes_a_draft_that_validates() {
    let draft =
        std::env::temp_dir().join(format!("rustapex-apex-import-{}.yaml", std::process::id()));
    let notes =
        std::env::temp_dir().join(format!("rustapex-apex-notes-{}.json", std::process::id()));
    let (draft_path, notes_path) = (
        draft.to_string_lossy().into_owned(),
        notes.to_string_lossy().into_owned(),
    );
    let out = rustapex(&[
        "apex",
        "import",
        "examples/apex/f100.sql",
        "-o",
        &draft_path,
        "--notes",
        &notes_path,
    ]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("✔ assets v1.0.0: 4 page(s), valid"),
        "{stderr}"
    );
    assert!(
        stderr.contains("✘ page 11 · process Log change"),
        "{stderr}"
    );
    let listed: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&notes).unwrap()).unwrap();
    assert!(
        listed
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n["action"] == "left_out" && n["object"] == "region")
    );

    // The written draft passes `app validate`.
    let out = rustapex(&["app", "validate", &draft_path]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    let _ = std::fs::remove_file(&draft);
    let _ = std::fs::remove_file(&notes);

    let out = rustapex(&[
        "apex",
        "import",
        "examples/apex/f100.sql",
        "--connection-secret",
        "DATABASE_URL",
    ]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("RUSTAPEX_DB_"));
}

#[test]
fn check_accepts_the_example_report_and_lists_what_breaks_the_contract() {
    let out = rustapex(&["apex", "check", "examples/apex/f100.report.json"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(String::from_utf8_lossy(&out.stderr).contains("meets the migration report contract"));

    let mut report: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/apex/f100.report.json"),
        )
        .unwrap(),
    )
    .unwrap();
    report["version"] = serde_json::json!(2);
    report["summary"]["manual"] = serde_json::json!(0);
    let bad = std::env::temp_dir().join(format!("rustapex-apex-bad-{}.json", std::process::id()));
    std::fs::write(&bad, report.to_string()).unwrap();
    let out = rustapex(&["apex", "check", &bad.to_string_lossy()]);
    let _ = std::fs::remove_file(&bad);
    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("/version"), "{stderr}");

    let out = rustapex(&["apex", "check", "examples/apex/f100.sql"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("is not JSON"));

    let out = rustapex(&["apex", "schema"]);
    assert!(out.status.success());
    let schema: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        schema["properties"]["format"]["const"],
        "rustapex-apex-analysis"
    );
}
