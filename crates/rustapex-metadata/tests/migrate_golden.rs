//! Golden tests of the metadata migration chain (E03-010): every `tests/golden/v*.yaml` input
//! upgrades to the latest schema version and matches its `*.expected.yaml` file, losslessly.
//!
//! Regenerate the expected files with
//! `UPDATE_GOLDEN=1 cargo test -p rustapex-metadata --test migrate_golden`.

#![allow(clippy::unwrap_used)]

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use rustapex_metadata::migrate::migrate;
use rustapex_metadata::{Format, SCHEMA_VERSION, SUPPORTED_SCHEMA_VERSIONS, parse, to_string};

fn golden_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden")
}

fn inputs() -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = fs::read_dir(golden_dir())
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| {
            let name = p.file_name().unwrap().to_string_lossy().into_owned();
            name.starts_with('v') && name.ends_with(".yaml") && !name.ends_with(".expected.yaml")
        })
        .collect();
    files.sort();
    files
}

#[test]
fn every_older_version_has_a_golden_input() {
    let covered: BTreeSet<String> = inputs()
        .iter()
        .map(|p| {
            let doc = parse(&fs::read_to_string(p).unwrap(), Format::Yaml).unwrap();
            doc["schema_version"].as_str().unwrap().to_owned()
        })
        .collect();
    for version in SUPPORTED_SCHEMA_VERSIONS {
        if *version != SCHEMA_VERSION {
            assert!(covered.contains(*version), "no golden input for {version}");
        }
    }
}

#[test]
fn golden_inputs_upgrade_losslessly_to_the_expected_documents() {
    let update = std::env::var_os("UPDATE_GOLDEN").is_some();
    for input in inputs() {
        let text = fs::read_to_string(&input).unwrap();
        let doc = parse(&text, Format::Yaml).unwrap();
        let (upgraded, report) = migrate(&doc).unwrap();
        let name = input.display();

        assert_eq!(upgraded.definition.schema_version, SCHEMA_VERSION, "{name}");
        assert!(report.upgraded(), "{name}: nothing was applied");
        assert_eq!(report.from, doc["schema_version"].as_str().unwrap());
        assert!(report.breaking_changes().is_empty(), "{name}");

        // Lossless: everything but `schema_version` is the original, object IDs included.
        let original = rustapex_metadata::validate(&doc).unwrap();
        let mut expected_definition = original.definition.clone();
        expected_definition.schema_version = SCHEMA_VERSION.to_owned();
        assert_eq!(upgraded.definition, expected_definition, "{name}");

        let out = to_string(&upgraded.definition, Format::Yaml).unwrap();
        let golden = input.with_extension("expected.yaml");
        if update {
            fs::write(&golden, &out).unwrap();
        }
        assert_eq!(
            fs::read_to_string(&golden).unwrap(),
            out,
            "{} differs; regenerate with UPDATE_GOLDEN=1 if the change is intended",
            golden.display()
        );

        // Migrating the result again changes nothing.
        let (again, report) = migrate(&upgraded.document).unwrap();
        assert!(!report.upgraded());
        assert_eq!(again.checksum, upgraded.checksum);
    }
}

#[test]
fn a_newer_or_unknown_version_is_refused() {
    let mut doc = parse(
        &fs::read_to_string(golden_dir().join("v1.0-hello-world.yaml")).unwrap(),
        Format::Yaml,
    )
    .unwrap();
    doc["schema_version"] = "9.9".into();
    let err = migrate(&doc).unwrap_err();
    assert!(err.issues[0].message.contains("not supported"), "{err:?}");
}

#[test]
fn an_invalid_document_is_not_migrated() {
    let mut doc = parse(
        &fs::read_to_string(golden_dir().join("v1.0-hello-world.yaml")).unwrap(),
        Format::Yaml,
    )
    .unwrap();
    // A 1.0 document may not use a 1.1 feature: it is invalid in its own version.
    doc["pages"][0]["regions"][0]["source"] = serde_json::json!({ "sql": "select 1 as x" });
    assert!(migrate(&doc).is_err());
}
