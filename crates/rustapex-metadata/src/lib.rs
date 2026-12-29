//! RustAPEX application metadata.
//!
//! Metadata is the source of truth of every RustAPEX application. This crate turns a
//! YAML or JSON document into a [`ValidatedDefinition`] in three steps:
//!
//! 1. **Parse** YAML/JSON into a generic JSON value.
//! 2. **Schema validation** against the embedded JSON Schema (structure, allowlisted
//!    component types, no unknown keys — therefore no scripts or raw HTML).
//! 3. **Semantic validation** of identifiers and cross references.
//!
//! Only a fully valid document produces a typed [`ApplicationDefinition`] together with a
//! canonical JSON form and its SHA-256 checksum, which the platform stores per version.

pub mod actions;
pub mod generate;
pub mod mask;
pub mod model;
pub mod pattern;
mod semantic;
pub mod sql;
pub mod workflow;

pub use semantic::{Comparable, comparable_param, length_param};

use std::fmt;
use std::sync::LazyLock;

use serde::Serialize;
use sha2::{Digest, Sha256};

pub use model::ApplicationDefinition;

/// The latest metadata schema version; [`upgrade`] produces it.
pub const SCHEMA_VERSION: &str = "1.4";

/// Every schema version this crate accepts. 1.1 only adds query sources, 1.2 only adds
/// workflows, 1.3 only adds row policies and user attributes and 1.4 only adds the REST API, so
/// every older document is also valid in a newer version and upgrading changes nothing but
/// `schema_version`.
pub const SUPPORTED_SCHEMA_VERSIONS: &[&str] = &["1.0", "1.1", "1.2", "1.3", "1.4"];

/// Prefix every datasource `connection_secret` must carry. It separates secrets an application
/// may use from platform secrets (`DATABASE_URL`, `RUSTAPEX_BOOTSTRAP_API_TOKEN`, …).
pub const DATASOURCE_SECRET_PREFIX: &str = "RUSTAPEX_DB_";

/// Runtime path of the workflow inbox (E09-003). Reserved in applications with workflows: no
/// page may use it.
pub const INBOX_PATH: &str = "/inbox";

/// Application bind variable for the signed-in user's name (`null` for anonymous viewers),
/// usable in query sources and query lists of values next to page item binds.
pub const APP_USER_BIND: &str = "APP_USER";

/// Whether a bind variable (with or without its colon) is an application bind such as
/// `:APP_USER` rather than a page item.
#[must_use]
pub fn is_application_bind(bind: &str) -> bool {
    bind.strip_prefix(':')
        .unwrap_or(bind)
        .eq_ignore_ascii_case(APP_USER_BIND)
}

/// Raw text of the embedded JSON Schema for metadata v1.
pub const SCHEMA_V1: &str = include_str!("../../../schema/metadata/v1/application.schema.json");

static SCHEMA_VALIDATOR: LazyLock<jsonschema::Validator> = LazyLock::new(|| {
    #[allow(clippy::expect_used)] // The schema is a compile-time constant covered by tests.
    let schema: serde_json::Value =
        serde_json::from_str(SCHEMA_V1).expect("embedded schema is valid JSON");
    #[allow(clippy::expect_used)]
    jsonschema::draft202012::new(&schema).expect("embedded schema is a valid JSON Schema")
});

/// Serialisation format of a metadata document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Yaml,
    Json,
}

impl Format {
    /// Guesses the format from a file name; anything not ending in `.json` is YAML.
    #[must_use]
    pub fn from_path(path: &str) -> Self {
        if path.to_ascii_lowercase().ends_with(".json") {
            Self::Json
        } else {
            Self::Yaml
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum IssueKind {
    Parse,
    Schema,
    Semantic,
    /// The metadata references a table or column the datasource does not have.
    Catalog,
}

/// A single validation finding, located by a JSON-pointer-like path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Issue {
    pub kind: IssueKind,
    pub path: String,
    pub message: String,
}

impl fmt::Display for Issue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let path = if self.path.is_empty() {
            "/"
        } else {
            &self.path
        };
        write!(f, "[{:?}] {path}: {}", self.kind, self.message)
    }
}

/// Validation failed. Contains every issue found, not only the first one.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, Serialize)]
#[error("metadata is invalid ({} issue(s))", issues.len())]
pub struct ValidationError {
    pub issues: Vec<Issue>,
}

impl ValidationError {
    fn single(kind: IssueKind, message: impl Into<String>) -> Self {
        Self {
            issues: vec![Issue {
                kind,
                path: String::new(),
                message: message.into(),
            }],
        }
    }
}

/// A definition that passed schema and semantic validation.
#[derive(Debug, Clone, PartialEq)]
pub struct ValidatedDefinition {
    pub definition: ApplicationDefinition,
    /// Canonical JSON form (typed round trip), stored as the version's JSONB document.
    pub document: serde_json::Value,
    /// Lowercase hex SHA-256 of the canonical JSON bytes.
    pub checksum: String,
}

/// Parses a document without validating it.
pub fn parse(input: &str, format: Format) -> Result<serde_json::Value, ValidationError> {
    let result = match format {
        Format::Json => serde_json::from_str(input).map_err(|e| e.to_string()),
        Format::Yaml => serde_yaml_ng::from_str(input).map_err(|e| e.to_string()),
    };
    result.map_err(|msg| ValidationError::single(IssueKind::Parse, msg))
}

/// Validates a parsed document and returns its typed, canonical form.
pub fn validate(document: &serde_json::Value) -> Result<ValidatedDefinition, ValidationError> {
    let schema_issues: Vec<Issue> = SCHEMA_VALIDATOR
        .iter_errors(document)
        .map(|e| Issue {
            kind: IssueKind::Schema,
            path: e.instance_path().to_string(),
            message: e.to_string(),
        })
        .collect();
    if !schema_issues.is_empty() {
        return Err(ValidationError {
            issues: schema_issues,
        });
    }

    let definition: ApplicationDefinition = serde_json::from_value(document.clone())
        .map_err(|e| ValidationError::single(IssueKind::Schema, e.to_string()))?;

    let issues = semantic::validate(&definition);
    if !issues.is_empty() {
        return Err(ValidationError { issues });
    }

    canonicalize(definition)
}

/// Migrates a document to [`SCHEMA_VERSION`]. The document must be valid in its own version
/// first; the 1.0 → 1.1 → 1.2 migrations only update `schema_version` (object IDs and everything else
/// are preserved). An already current document is returned validated and unchanged.
pub fn upgrade(document: &serde_json::Value) -> Result<ValidatedDefinition, ValidationError> {
    let current = validate(document)?;
    if current.definition.schema_version == SCHEMA_VERSION {
        return Ok(current);
    }
    let mut definition = current.definition;
    definition.schema_version = SCHEMA_VERSION.to_owned();
    let upgraded = serde_json::to_value(&definition)
        .map_err(|e| ValidationError::single(IssueKind::Schema, e.to_string()))?;
    validate(&upgraded)
}

/// Parses and validates in one step.
pub fn load(input: &str, format: Format) -> Result<ValidatedDefinition, ValidationError> {
    validate(&parse(input, format)?)
}

/// Serialises a definition for export.
pub fn to_string(definition: &ApplicationDefinition, format: Format) -> Result<String, String> {
    match format {
        Format::Json => serde_json::to_string_pretty(definition)
            .map(|mut s| {
                s.push('\n');
                s
            })
            .map_err(|e| e.to_string()),
        Format::Yaml => serde_yaml_ng::to_string(definition).map_err(|e| e.to_string()),
    }
}

fn canonicalize(definition: ApplicationDefinition) -> Result<ValidatedDefinition, ValidationError> {
    let bytes = serde_json::to_vec(&definition)
        .map_err(|e| ValidationError::single(IssueKind::Schema, e.to_string()))?;
    let document = serde_json::from_slice(&bytes)
        .map_err(|e| ValidationError::single(IssueKind::Schema, e.to_string()))?;
    let checksum = hex::encode(Sha256::digest(&bytes));
    Ok(ValidatedDefinition {
        definition,
        document,
        checksum,
    })
}

#[cfg(test)]
mod rest_api_tests;
#[cfg(test)]
mod row_policy_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod workflow_tests;
