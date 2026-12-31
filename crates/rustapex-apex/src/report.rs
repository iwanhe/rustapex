//! The migration report: a versioned JSON document and a Markdown rendering for people.

use serde::Serialize;
use std::collections::BTreeMap;
use std::fmt::Write as _;

use crate::analyze::{ApplicationInfo, Category, Finding};

/// The report's `format`; with `version`, what readers such as APEX2NEXT check.
pub const FORMAT: &str = "rustapex-apex-analysis";
/// Raised when a field changes meaning or goes away; new fields keep the version.
pub const VERSION: u32 = 1;

/// The JSON Schema of version 1 of the report: the contract with readers such as APEX2NEXT
/// (E13-004, ADR-0046).
pub const SCHEMA_V1: &str = include_str!("../../../schema/apex-analysis/v1/report.schema.json");

/// Checks a report a tool wrote or is about to read: its JSON Schema, and that its counts are
/// those of its findings and its findings name the files it read. Returns every problem found.
pub fn check(report: &serde_json::Value) -> Result<(), Vec<String>> {
    let schema: serde_json::Value = match serde_json::from_str(SCHEMA_V1) {
        Ok(s) => s,
        Err(e) => return Err(vec![format!("the embedded schema is not JSON: {e}")]),
    };
    let validator = match jsonschema::draft202012::new(&schema) {
        Ok(v) => v,
        Err(e) => return Err(vec![format!("the embedded schema is not valid: {e}")]),
    };
    let mut problems: Vec<String> = validator
        .iter_errors(report)
        .map(|e| {
            let at = e.instance_path().to_string();
            format!("{}: {e}", if at.is_empty() { "/" } else { at.as_str() })
        })
        .collect();
    if !problems.is_empty() {
        return Err(problems);
    }
    let keys = [
        "supported",
        "with_changes",
        "manual",
        "unsupported",
        "security_review",
    ];
    let empty = Vec::new();
    let findings = report["findings"].as_array().unwrap_or(&empty);
    let files: Vec<&str> = report["source"]["files"]
        .as_array()
        .map(|f| f.iter().filter_map(serde_json::Value::as_str).collect())
        .unwrap_or_default();
    let count = |filter: &dyn Fn(&serde_json::Value) -> bool, key: &str| {
        findings
            .iter()
            .filter(|f| filter(f) && f["category"] == key)
            .count() as u64
    };
    let check_counts = |counts: &serde_json::Value,
                        filter: &dyn Fn(&serde_json::Value) -> bool,
                        at: &str,
                        problems: &mut Vec<String>| {
        let mut total = 0;
        for key in keys {
            let n = count(filter, key);
            total += n;
            if counts[key].as_u64() != Some(n) {
                problems.push(format!(
                    "{at}/{key}: {} but the findings have {n}",
                    counts[key]
                ));
            }
        }
        if counts["total"].as_u64() != Some(total) {
            problems.push(format!(
                "{at}/total: {} but the findings have {total}",
                counts["total"]
            ));
        }
    };
    check_counts(&report["summary"], &|_| true, "/summary", &mut problems);
    let mut objects: Vec<String> = findings
        .iter()
        .filter_map(|f| f["object"].as_str().map(str::to_owned))
        .collect();
    objects.sort();
    objects.dedup();
    if let Some(by_object) = report["by_object"].as_object() {
        for object in &objects {
            match by_object.get(object) {
                Some(counts) => check_counts(
                    counts,
                    &|f| f["object"] == object.as_str(),
                    &format!("/by_object/{object}"),
                    &mut problems,
                ),
                None => problems.push(format!("/by_object: no counts for `{object}`")),
            }
        }
        for object in by_object.keys().filter(|k| !objects.contains(k)) {
            problems.push(format!("/by_object/{object}: no finding is of this kind"));
        }
    }
    for (i, f) in findings.iter().enumerate() {
        if let Some(file) = f["file"].as_str()
            && !files.contains(&file)
        {
            problems.push(format!(
                "/findings/{i}/file: `{file}` is not in source.files"
            ));
        }
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems)
    }
}

/// Counts per category.
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct Counts {
    pub supported: usize,
    pub with_changes: usize,
    pub manual: usize,
    pub unsupported: usize,
    pub security_review: usize,
    pub total: usize,
}

impl Counts {
    fn add(&mut self, category: Category) {
        match category {
            Category::Supported => self.supported += 1,
            Category::WithChanges => self.with_changes += 1,
            Category::Manual => self.manual += 1,
            Category::Unsupported => self.unsupported += 1,
            Category::SecurityReview => self.security_review += 1,
        }
        self.total += 1;
    }

    pub fn get(&self, category: Category) -> usize {
        match category {
            Category::Supported => self.supported,
            Category::WithChanges => self.with_changes,
            Category::Manual => self.manual,
            Category::Unsupported => self.unsupported,
            Category::SecurityReview => self.security_review,
        }
    }
}

/// What was read.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Source {
    /// The files read, relative to the path given.
    pub files: Vec<String>,
    /// `create_*` calls found.
    pub calls: usize,
}

/// The migration report.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Report {
    pub format: &'static str,
    pub version: u32,
    /// The RustAPEX version that wrote it.
    pub generator: String,
    pub application: ApplicationInfo,
    pub source: Source,
    pub summary: Counts,
    /// Counts per kind of component.
    pub by_object: BTreeMap<String, Counts>,
    /// Ordered by file and line.
    pub findings: Vec<Finding>,
}

impl Report {
    pub fn new(application: ApplicationInfo, source: Source, mut findings: Vec<Finding>) -> Self {
        findings.sort_by(|a, b| {
            (a.file.as_str(), a.line, a.category).cmp(&(b.file.as_str(), b.line, b.category))
        });
        let mut summary = Counts::default();
        let mut by_object: BTreeMap<String, Counts> = BTreeMap::new();
        for f in &findings {
            summary.add(f.category);
            by_object
                .entry(f.object.clone())
                .or_default()
                .add(f.category);
        }
        Report {
            format: FORMAT,
            version: VERSION,
            generator: format!("rustapex {}", env!("CARGO_PKG_VERSION")),
            application,
            source,
            summary,
            by_object,
            findings,
        }
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_else(|_| "{}".to_owned())
    }

    /// For people. Names from the export are untrusted text, so they are put in code spans.
    pub fn to_markdown(&self) -> String {
        let mut out = String::new();
        let app = &self.application;
        let title = app
            .name
            .as_deref()
            .map(code)
            .unwrap_or_else(|| "APEX application".to_owned());
        let _ = writeln!(out, "# Migration report: {title}\n");
        let mut facts = Vec::new();
        if let Some(id) = app.id {
            facts.push(format!("application {id}"));
        }
        if let Some(alias) = &app.alias {
            facts.push(format!("alias {}", code(alias)));
        }
        if let Some(release) = &app.apex_release {
            facts.push(format!("exported by APEX {}", code(release)));
        }
        facts.push(format!("{} page(s)", app.pages));
        facts.push(format!(
            "{} file(s), {} component call(s)",
            self.source.files.len(),
            self.source.calls
        ));
        let _ = writeln!(
            out,
            "{}. Written by {} (report format {} v{}).\n",
            facts.join(", "),
            self.generator,
            FORMAT,
            VERSION
        );
        let _ = writeln!(out, "| Category | Findings |\n| --- | ---: |");
        for c in Category::ALL {
            let _ = writeln!(out, "| {} | {} |", c.label(), self.summary.get(c));
        }
        let _ = writeln!(out, "| **Total** | **{}** |\n", self.summary.total);
        for c in Category::ALL {
            let items: Vec<&Finding> = self.findings.iter().filter(|f| f.category == c).collect();
            if items.is_empty() {
                continue;
            }
            let _ = writeln!(out, "## {} ({})\n", c.label(), items.len());
            for f in items {
                let mut line = String::from("- ");
                if let Some(page) = f.page {
                    let _ = write!(line, "page {page} · ");
                }
                let _ = write!(line, "{} {}", f.object.replace('_', " "), code(&f.name));
                if let Some(t) = &f.apex_type {
                    let _ = write!(line, " ({})", code(t));
                }
                if let Some(t) = &f.target {
                    let _ = write!(line, " → {}", code(t));
                }
                let _ = write!(line, ": {} ({}:{})", f.message, f.file, f.line);
                let _ = writeln!(out, "{line}");
            }
            out.push('\n');
        }
        out
    }
}

/// A Markdown code span that the text cannot break out of.
fn code(text: &str) -> String {
    let clean: String = text
        .chars()
        .map(|c| if c == '`' || c.is_control() { ' ' } else { c })
        .collect();
    format!("`{}`", clean.trim())
}
