//! Metadata schema migrations (E03-010).
//!
//! A document written for an older `schema_version` is upgraded to [`SCHEMA_VERSION`] by a
//! chain of steps, one per version (1.0 → 1.1 → … → latest). Each step works on the raw JSON
//! document, so a future step can rename or reshape a property; the typed model only ever sees
//! documents of the version it describes.
//!
//! Rules every step follows:
//!
//! - the document is valid in its own version before the first step, and in the latest version
//!   after the last one ([`migrate`] checks both);
//! - object identifiers (every `id` property) are never changed — [`migrate`] compares them
//!   before and after and refuses a chain that touched one;
//! - a step that changes behaviour, not only the shape, says so in [`Step::breaking`], and the
//!   [`MigrationReport`] lists it so the caller can review the application before publishing.

use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::Value;

use crate::{
    IssueKind, SCHEMA_VERSION, SUPPORTED_SCHEMA_VERSIONS, ValidatedDefinition, ValidationError,
    validate,
};

/// One link of the migration chain.
#[derive(Debug, Clone, Copy)]
pub struct Step {
    pub from: &'static str,
    pub to: &'static str,
    /// What the new version adds or changes, for the report.
    pub summary: &'static str,
    /// Behaviour changes an application author must review; empty for additive versions.
    pub breaking: &'static [&'static str],
    /// Rewrites the document in place. `schema_version` is set by [`migrate`], not here.
    apply: fn(&mut Value) -> Result<(), String>,
}

/// Additive versions: older documents are valid unchanged.
#[allow(clippy::unnecessary_wraps)] // every step has the same signature
const fn unchanged(_: &mut Value) -> Result<(), String> {
    Ok(())
}

/// The chain, oldest first. Its `from`/`to` pairs cover [`SUPPORTED_SCHEMA_VERSIONS`] in order
/// (checked by a test).
pub const STEPS: &[Step] = &[
    Step {
        from: "1.0",
        to: "1.1",
        summary: "adds query sources (SQL and query builder) and lists of values from a query",
        breaking: &[],
        apply: unchanged,
    },
    Step {
        from: "1.1",
        to: "1.2",
        summary: "adds workflows and workflow history regions",
        breaking: &[],
        apply: unchanged,
    },
    Step {
        from: "1.2",
        to: "1.3",
        summary: "adds row policies and user attributes",
        breaking: &[],
        apply: unchanged,
    },
    Step {
        from: "1.3",
        to: "1.4",
        summary: "adds the REST API (resources and custom endpoints)",
        breaking: &[],
        apply: unchanged,
    },
    Step {
        from: "1.4",
        to: "1.5",
        summary: "adds editable grid regions and file items",
        breaking: &[],
        apply: unchanged,
    },
    Step {
        from: "1.5",
        to: "1.6",
        summary: "adds chart, KPI, cards, tabs and modal regions, aggregate queries and themes; a `settings.theme` other than `default` named nothing and is reset to `default` (no change in looks)",
        breaking: &[],
        apply: v1_5_to_v1_6,
    },
    Step {
        from: "1.6",
        to: "1.7",
        summary: "adds plugin steps in dynamic actions",
        breaking: &[],
        apply: unchanged,
    },
    Step {
        from: "1.7",
        to: "1.8",
        summary: "adds read-only Oracle datasources and the `oracle` SQL dialect",
        breaking: &[],
        apply: unchanged,
    },
    Step {
        from: "1.8",
        to: "1.9",
        summary: "adds read-only and write-only row policies (`applies_to`) and row condition operators and fixed values",
        breaking: &[],
        apply: unchanged,
    },
    Step {
        from: "1.9",
        to: "1.10",
        summary: "adds writing REST endpoints (`method`, `process`, `validations`)",
        breaking: &[],
        apply: unchanged,
    },
    Step {
        from: "1.10",
        to: "1.11",
        summary: "adds application jobs (`jobs`) and the `enqueue` endpoint process",
        breaking: &[],
        apply: unchanged,
    },
];

/// 1.6 resolves `application.settings.theme` against `themes`; before 1.6 there were none, so
/// any other value named nothing and the runtime used the default look.
fn v1_5_to_v1_6(doc: &mut Value) -> Result<(), String> {
    if let Some(theme) = doc
        .get_mut("application")
        .and_then(|a| a.get_mut("settings"))
        .and_then(|s| s.get_mut("theme"))
        && theme.as_str() != Some("default")
    {
        *theme = Value::String("default".to_owned());
    }
    Ok(())
}

/// One applied step, as reported.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StepReport {
    pub from: String,
    pub to: String,
    pub summary: String,
    pub breaking: Vec<String>,
}

/// What [`migrate`] did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MigrationReport {
    pub from: String,
    pub to: String,
    /// Steps applied in order; empty when the document was already current.
    pub steps: Vec<StepReport>,
}

impl MigrationReport {
    /// Whether the document changed version.
    #[must_use]
    pub fn upgraded(&self) -> bool {
        !self.steps.is_empty()
    }

    /// Every breaking change of the applied steps, prefixed with the version that brought it.
    #[must_use]
    pub fn breaking_changes(&self) -> Vec<String> {
        self.steps
            .iter()
            .flat_map(|s| s.breaking.iter().map(move |b| format!("{}: {b}", s.to)))
            .collect()
    }
}

/// Upgrades `document` to [`SCHEMA_VERSION`]. The document must be valid in its own version;
/// an already current document comes back validated and unchanged, with an empty report.
pub fn migrate(
    document: &Value,
) -> Result<(ValidatedDefinition, MigrationReport), ValidationError> {
    let from = document
        .get("schema_version")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    if !from.is_empty() && !SUPPORTED_SCHEMA_VERSIONS.contains(&from.as_str()) {
        return Err(ValidationError::single(
            IssueKind::Schema,
            format!(
                "schema_version `{from}` is not supported by this RustAPEX (it reads {}); \
                 a newer document cannot be downgraded",
                SUPPORTED_SCHEMA_VERSIONS.join(", ")
            ),
        ));
    }
    // Valid in its own version first: a step never has to repair a broken document.
    let original = validate(document)?;
    let mut report = MigrationReport {
        from: from.clone(),
        to: SCHEMA_VERSION.to_owned(),
        steps: Vec::new(),
    };
    if from == SCHEMA_VERSION {
        return Ok((original, report));
    }

    let ids_before = object_ids(&original.document);
    let mut doc = original.document;
    let mut current = from;
    while current != SCHEMA_VERSION {
        let step = STEPS.iter().find(|s| s.from == current).ok_or_else(|| {
            ValidationError::single(
                IssueKind::Schema,
                format!("no migration from schema_version `{current}`"),
            )
        })?;
        (step.apply)(&mut doc).map_err(|e| {
            ValidationError::single(
                IssueKind::Schema,
                format!("migration {} → {} failed: {e}", step.from, step.to),
            )
        })?;
        if let Some(obj) = doc.as_object_mut() {
            obj.insert("schema_version".to_owned(), Value::from(step.to));
        }
        report.steps.push(StepReport {
            from: step.from.to_owned(),
            to: step.to.to_owned(),
            summary: step.summary.to_owned(),
            breaking: step.breaking.iter().map(|b| (*b).to_owned()).collect(),
        });
        step.to.clone_into(&mut current);
    }

    let upgraded = validate(&doc)?;
    if object_ids(&upgraded.document) != ids_before {
        return Err(ValidationError::single(
            IssueKind::Schema,
            "the migration changed object identifiers; this is a bug in the migration chain",
        ));
    }
    Ok((upgraded, report))
}

/// Every `id` property of the document by its JSON pointer.
fn object_ids(doc: &Value) -> BTreeMap<String, Value> {
    fn walk(value: &Value, path: &str, out: &mut BTreeMap<String, Value>) {
        match value {
            Value::Object(map) => {
                for (key, child) in map {
                    let child_path =
                        format!("{path}/{}", key.replace('~', "~0").replace('/', "~1"));
                    if key == "id" && !child.is_object() && !child.is_array() {
                        out.insert(child_path.clone(), child.clone());
                    }
                    walk(child, &child_path, out);
                }
            }
            Value::Array(items) => {
                for (i, child) in items.iter().enumerate() {
                    walk(child, &format!("{path}/{i}"), out);
                }
            }
            _ => {}
        }
    }
    let mut out = BTreeMap::new();
    walk(doc, "", &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_chain_covers_every_supported_version_in_order() {
        let mut expected = SUPPORTED_SCHEMA_VERSIONS.windows(2);
        for step in STEPS {
            let pair = expected.next().unwrap();
            assert_eq!((step.from, step.to), (pair[0], pair[1]));
        }
        assert!(expected.next().is_none(), "a supported version has no step");
        assert_eq!(STEPS.last().unwrap().to, SCHEMA_VERSION);
    }

    #[test]
    fn object_ids_are_collected_by_pointer() {
        let doc =
            serde_json::json!({"application": {"id": "a"}, "pages": [{"id": "p", "x": {"id": 1}}]});
        let ids = object_ids(&doc);
        assert_eq!(ids.len(), 3);
        assert_eq!(ids["/pages/0/id"], "p");
    }
}
