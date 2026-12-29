//! Application deployment packages (E10-006, ADR-0033).
//!
//! A package bundles everything one application version needs in an environment:
//!
//! - the metadata document (YAML or JSON, any supported `schema_version`);
//! - data-model **migrations** for the application's datasources: plain SQL scripts, forward
//!   only, applied once each in the order of their number;
//! - **seed** scripts: plain SQL run once each, after the migrations of the same datasource.
//!
//! A package is a single JSON document (`<slug>-<version>.rpx.json`) so it can be read, diffed
//! and attached to a release as it is. Every file carries its SHA-256, and the package digest
//! covers the application identity and every file hash; [`Package::verify`] recomputes both, so
//! a package changed after it was built is refused. The digest proves integrity, not origin:
//! signing releases is E01-008.
//!
//! Script names are `<number>_<words>.sql` (`0001_create_requests.sql`). In a project
//! directory, scripts directly under `migrations/` or `seed/` belong to the application's only
//! datasource; with several datasources each has its own subdirectory
//! (`migrations/<datasource>/…`).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::LazyLock;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{Format, ValidatedDefinition, ValidationError};

/// Value of [`Package::format`] this crate writes and reads.
pub const PACKAGE_FORMAT: &str = "rustapex-package/1";

/// File name suffix of a package.
pub const PACKAGE_EXTENSION: &str = ".rpx.json";

static SCRIPT_NAME: LazyLock<regex::Regex> = LazyLock::new(|| {
    #[allow(clippy::expect_used)] // constant pattern covered by tests
    regex::Regex::new(r"^([0-9]{1,9})_[a-z0-9][a-z0-9_]*\.sql$").expect("valid pattern")
});

/// Kind of a script in a package.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScriptKind {
    Migration,
    Seed,
}

impl ScriptKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Migration => "migration",
            Self::Seed => "seed",
        }
    }

    /// Directory of the scripts of this kind in a project.
    #[must_use]
    pub const fn directory(self) -> &'static str {
        match self {
            Self::Migration => "migrations",
            Self::Seed => "seed",
        }
    }
}

impl fmt::Display for ScriptKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Identity of the packaged application version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PackageApplication {
    pub slug: String,
    pub version: String,
    pub schema_version: String,
}

/// The metadata document of a package.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PackageFile {
    /// File name it was read from (`app.yaml`); its extension gives the format.
    pub path: String,
    pub sha256: String,
    pub content: String,
}

/// A migration or seed script of a package.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PackageScript {
    /// Datasource of the application the script runs against.
    pub datasource: String,
    /// `<number>_<words>.sql`; unique per datasource and kind.
    pub name: String,
    pub sha256: String,
    pub content: String,
}

impl PackageScript {
    /// The script's number (`0002_x.sql` → 2).
    #[must_use]
    pub fn number(&self) -> u32 {
        script_number(&self.name).unwrap_or(u32::MAX)
    }
}

/// A deployment package.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Package {
    pub format: String,
    pub application: PackageApplication,
    /// When the package was built (RFC 3339); informational, not covered by the digest.
    pub created_at: String,
    /// Tool that built it, e.g. `rustapex 0.5.0`; informational.
    pub created_with: String,
    pub metadata: PackageFile,
    #[serde(default)]
    pub migrations: Vec<PackageScript>,
    #[serde(default)]
    pub seed: Vec<PackageScript>,
    /// `sha256:<hex>` over the application identity and every file hash ([`Package::digest`]).
    pub digest: String,
}

/// A script read from a project directory, before packaging.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceScript {
    pub kind: ScriptKind,
    /// Subdirectory it was found in; `None` for a script directly under `migrations/` or `seed/`.
    pub datasource: Option<String>,
    pub name: String,
    pub content: String,
}

/// Why a package cannot be built or used.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PackageError {
    #[error("the metadata is invalid: {0}")]
    Metadata(ValidationError),
    #[error("{0}")]
    Invalid(String),
    #[error("{0}")]
    Integrity(String),
}

/// Lowercase hex SHA-256 of `text`.
#[must_use]
pub fn sha256_hex(text: &str) -> String {
    hex::encode(Sha256::digest(text.as_bytes()))
}

/// The number of a well-formed script name.
#[must_use]
pub fn script_number(name: &str) -> Option<u32> {
    SCRIPT_NAME
        .captures(name)
        .and_then(|c| c.get(1))
        .and_then(|m| m.as_str().parse().ok())
}

impl Package {
    /// Builds a package from a metadata document and the scripts of a project. The metadata is
    /// validated (in its own `schema_version`); scripts are assigned to datasources, checked
    /// and sorted.
    pub fn build(
        metadata_path: &str,
        metadata_text: &str,
        scripts: Vec<SourceScript>,
        created_with: &str,
    ) -> Result<Self, PackageError> {
        let validated = load_metadata(metadata_path, metadata_text)?;
        let datasources: Vec<&String> = validated.definition.datasources.keys().collect();
        let mut migrations = Vec::new();
        let mut seed = Vec::new();
        for script in scripts {
            let datasource = match script.datasource {
                Some(name) => name,
                None => match datasources.as_slice() {
                    [only] => (*only).clone(),
                    [] => {
                        return Err(PackageError::Invalid(format!(
                            "{}/{}: the application declares no datasource",
                            script.kind.directory(),
                            script.name
                        )));
                    }
                    _ => {
                        return Err(PackageError::Invalid(format!(
                            "{}/{}: the application has {} datasources; put the script in \
                             {}/<datasource>/",
                            script.kind.directory(),
                            script.name,
                            datasources.len(),
                            script.kind.directory()
                        )));
                    }
                },
            };
            let packaged = PackageScript {
                sha256: sha256_hex(&script.content),
                datasource,
                name: script.name,
                content: script.content,
            };
            match script.kind {
                ScriptKind::Migration => migrations.push(packaged),
                ScriptKind::Seed => seed.push(packaged),
            }
        }
        sort_scripts(&mut migrations);
        sort_scripts(&mut seed);
        let def = &validated.definition;
        let mut package = Self {
            format: PACKAGE_FORMAT.to_owned(),
            application: PackageApplication {
                slug: def.application.slug.clone(),
                version: def.application.version.clone(),
                schema_version: def.schema_version.clone(),
            },
            created_at: jiff::Timestamp::now().to_string(),
            created_with: created_with.to_owned(),
            metadata: PackageFile {
                path: file_name(metadata_path).to_owned(),
                sha256: sha256_hex(metadata_text),
                content: metadata_text.to_owned(),
            },
            migrations,
            seed,
            digest: String::new(),
        };
        package.check_scripts(def)?;
        package.digest = package.digest();
        Ok(package)
    }

    /// Default file name: `<slug>-<version>.rpx.json`.
    #[must_use]
    pub fn file_name(&self) -> String {
        format!(
            "{}-{}{PACKAGE_EXTENSION}",
            self.application.slug, self.application.version
        )
    }

    /// The digest the package should carry, computed from its contents' hashes as recorded.
    #[must_use]
    pub fn digest(&self) -> String {
        let mut text = String::new();
        text.push_str(PACKAGE_FORMAT);
        text.push('\n');
        let a = &self.application;
        text.push_str(&format!(
            "application\t{}\t{}\t{}\n",
            a.slug, a.version, a.schema_version
        ));
        text.push_str(&format!(
            "metadata\t\t{}\t{}\n",
            self.metadata.path, self.metadata.sha256
        ));
        for (kind, scripts) in [
            (ScriptKind::Migration, &self.migrations),
            (ScriptKind::Seed, &self.seed),
        ] {
            for s in scripts {
                text.push_str(&format!(
                    "{kind}\t{}\t{}\t{}\n",
                    s.datasource, s.name, s.sha256
                ));
            }
        }
        format!("sha256:{}", sha256_hex(&text))
    }

    /// Parses a package and [verifies](Self::verify) it.
    pub fn from_json(text: &str) -> Result<(Self, ValidatedDefinition), PackageError> {
        let package: Self = serde_json::from_str(text)
            .map_err(|e| PackageError::Invalid(format!("not a RustAPEX package: {e}")))?;
        let validated = package.verify()?;
        Ok((package, validated))
    }

    /// Checks the format, every file hash, the digest, the metadata and the scripts. Returns
    /// the validated metadata (in its own `schema_version`).
    pub fn verify(&self) -> Result<ValidatedDefinition, PackageError> {
        if self.format != PACKAGE_FORMAT {
            return Err(PackageError::Invalid(format!(
                "unsupported package format `{}` (expected `{PACKAGE_FORMAT}`)",
                self.format
            )));
        }
        let files = std::iter::once((
            "metadata".to_owned(),
            &self.metadata.sha256,
            &self.metadata.content,
        ))
        .chain(self.migrations.iter().chain(&self.seed).map(|s| {
            (
                format!("{}/{}", s.datasource, s.name),
                &s.sha256,
                &s.content,
            )
        }));
        for (label, recorded, content) in files {
            if *recorded != sha256_hex(content) {
                return Err(PackageError::Integrity(format!(
                    "{label}: the content does not match its sha256; the package was changed \
                     after it was built"
                )));
            }
        }
        if self.digest != self.digest() {
            return Err(PackageError::Integrity(
                "the package digest does not match its contents".to_owned(),
            ));
        }
        let validated = load_metadata(&self.metadata.path, &self.metadata.content)?;
        let def = &validated.definition;
        if self.application.slug != def.application.slug
            || self.application.version != def.application.version
            || self.application.schema_version != def.schema_version
        {
            return Err(PackageError::Invalid(
                "the package's application identity does not match its metadata".to_owned(),
            ));
        }
        self.check_scripts(def)?;
        Ok(validated)
    }

    /// Scripts of one datasource and kind, in the order they run.
    #[must_use]
    pub fn scripts(&self, kind: ScriptKind, datasource: &str) -> Vec<&PackageScript> {
        let list = match kind {
            ScriptKind::Migration => &self.migrations,
            ScriptKind::Seed => &self.seed,
        };
        list.iter().filter(|s| s.datasource == datasource).collect()
    }

    /// Datasources that have at least one script, sorted.
    #[must_use]
    pub fn script_datasources(&self) -> Vec<&str> {
        let set: BTreeSet<&str> = self
            .migrations
            .iter()
            .chain(&self.seed)
            .map(|s| s.datasource.as_str())
            .collect();
        set.into_iter().collect()
    }

    fn check_scripts(&self, def: &crate::ApplicationDefinition) -> Result<(), PackageError> {
        for (kind, scripts) in [
            (ScriptKind::Migration, &self.migrations),
            (ScriptKind::Seed, &self.seed),
        ] {
            let mut numbers: BTreeMap<(&str, u32), &str> = BTreeMap::new();
            let mut previous: Option<(&str, u32)> = None;
            for s in scripts {
                let label = format!("{}/{}/{}", kind.directory(), s.datasource, s.name);
                let Some(number) = script_number(&s.name) else {
                    return Err(PackageError::Invalid(format!(
                        "{label}: script names are `<number>_<words>.sql` in lowercase, \
                         e.g. `0001_create_requests.sql`"
                    )));
                };
                if !def.datasources.contains_key(&s.datasource) {
                    return Err(PackageError::Invalid(format!(
                        "{label}: the application has no datasource `{}`",
                        s.datasource
                    )));
                }
                if s.content.trim().is_empty() {
                    return Err(PackageError::Invalid(format!(
                        "{label}: the script is empty"
                    )));
                }
                if let Some(other) = numbers.insert((&s.datasource, number), &s.name) {
                    return Err(PackageError::Invalid(format!(
                        "{label}: number {number} is also used by `{other}`"
                    )));
                }
                if previous.is_some_and(|p| p > (s.datasource.as_str(), number)) {
                    return Err(PackageError::Invalid(format!(
                        "{label}: scripts must be listed by datasource and number"
                    )));
                }
                previous = Some((&s.datasource, number));
            }
        }
        Ok(())
    }
}

fn sort_scripts(scripts: &mut [PackageScript]) {
    scripts.sort_by(|a, b| {
        (a.datasource.as_str(), a.number(), a.name.as_str()).cmp(&(
            b.datasource.as_str(),
            b.number(),
            b.name.as_str(),
        ))
    });
}

fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

fn load_metadata(path: &str, text: &str) -> Result<ValidatedDefinition, PackageError> {
    crate::load(text, Format::from_path(path)).map_err(PackageError::Metadata)
}

#[cfg(test)]
mod tests {
    use super::*;

    const APP: &str = r#"
schema_version: "1.0"
application: { id: app_pkg, name: Pkg, slug: pkg, version: 1.2.3 }
datasources:
  primary: { type: postgres, connection_secret: RUSTAPEX_DB_PRIMARY }
pages:
  - { id: home, page_number: 1, name: Home, path: / }
"#;

    fn script(kind: ScriptKind, ds: Option<&str>, name: &str, content: &str) -> SourceScript {
        SourceScript {
            kind,
            datasource: ds.map(str::to_owned),
            name: name.to_owned(),
            content: content.to_owned(),
        }
    }

    fn sample() -> Package {
        Package::build(
            "project/app.yaml",
            APP,
            vec![
                script(
                    ScriptKind::Migration,
                    None,
                    "0002_add_col.sql",
                    "alter table t add c int;",
                ),
                script(
                    ScriptKind::Migration,
                    None,
                    "0001_create.sql",
                    "create table t (id int);",
                ),
                script(
                    ScriptKind::Seed,
                    Some("primary"),
                    "0001_rows.sql",
                    "insert into t values (1);",
                ),
            ],
            "rustapex test",
        )
        .unwrap()
    }

    #[test]
    fn build_sorts_assigns_and_verifies() {
        let p = sample();
        assert_eq!(p.file_name(), "pkg-1.2.3.rpx.json");
        assert_eq!(p.metadata.path, "app.yaml");
        let names: Vec<_> = p.migrations.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["0001_create.sql", "0002_add_col.sql"]);
        assert!(p.migrations.iter().all(|s| s.datasource == "primary"));
        assert!(p.digest.starts_with("sha256:"));
        let text = serde_json::to_string(&p).unwrap();
        let (back, validated) = Package::from_json(&text).unwrap();
        assert_eq!(back, p);
        assert_eq!(validated.definition.application.slug, "pkg");
        assert_eq!(p.script_datasources(), ["primary"]);
    }

    #[test]
    fn the_digest_ignores_build_time_but_covers_every_file() {
        let a = sample();
        let mut b = sample();
        b.created_at = "2000-01-01T00:00:00Z".to_owned();
        assert_eq!(a.digest(), b.digest());
        b.migrations[1].sha256 = sha256_hex("other");
        assert_ne!(a.digest(), b.digest());
    }

    #[test]
    fn a_changed_script_or_metadata_is_refused() {
        let mut p = sample();
        p.migrations[0].content.push_str(" drop table t;");
        assert!(matches!(p.verify(), Err(PackageError::Integrity(_))));

        let mut p = sample();
        p.metadata.content = p.metadata.content.replace("Pkg", "Other");
        assert!(matches!(p.verify(), Err(PackageError::Integrity(_))));

        // Recomputing a file hash without the digest is caught too.
        let mut p = sample();
        p.seed[0].content = "delete from t;".to_owned();
        p.seed[0].sha256 = sha256_hex(&p.seed[0].content);
        assert!(matches!(p.verify(), Err(PackageError::Integrity(_))));
    }

    #[test]
    fn wrong_format_identity_or_unknown_fields_are_refused() {
        let mut p = sample();
        p.format = "rustapex-package/9".to_owned();
        assert!(matches!(p.verify(), Err(PackageError::Invalid(_))));

        let mut p = sample();
        p.application.version = "9.9.9".to_owned();
        p.digest = p.digest();
        assert!(matches!(p.verify(), Err(PackageError::Invalid(_))));

        let mut v = serde_json::to_value(sample()).unwrap();
        v["extra"] = true.into();
        assert!(Package::from_json(&v.to_string()).is_err());
    }

    #[test]
    fn script_rules() {
        for bad in [
            "create.sql",
            "0001-create.sql",
            "0001_Create.sql",
            "0001_.sql",
            "0001_x.SQL",
        ] {
            let err = Package::build(
                "app.yaml",
                APP,
                vec![script(ScriptKind::Migration, None, bad, "select 1;")],
                "t",
            )
            .unwrap_err();
            assert!(matches!(err, PackageError::Invalid(_)), "{bad}");
        }
        let dup = Package::build(
            "app.yaml",
            APP,
            vec![
                script(ScriptKind::Migration, None, "0001_a.sql", "select 1;"),
                script(ScriptKind::Migration, None, "1_b.sql", "select 1;"),
            ],
            "t",
        );
        assert!(dup.unwrap_err().to_string().contains("number 1"));
        let unknown = Package::build(
            "app.yaml",
            APP,
            vec![script(
                ScriptKind::Seed,
                Some("other"),
                "0001_a.sql",
                "select 1;",
            )],
            "t",
        );
        assert!(
            unknown
                .unwrap_err()
                .to_string()
                .contains("no datasource `other`")
        );
        let empty = Package::build(
            "app.yaml",
            APP,
            vec![script(ScriptKind::Seed, None, "0001_a.sql", "  \n")],
            "t",
        );
        assert!(empty.unwrap_err().to_string().contains("empty"));
        assert_eq!(script_number("0042_x.sql"), Some(42));
    }

    #[test]
    fn top_level_scripts_need_a_single_datasource() {
        let two = APP.replace(
            "datasources:\n",
            "datasources:\n  other: { type: postgres, connection_secret: RUSTAPEX_DB_OTHER }\n",
        );
        let err = Package::build(
            "app.yaml",
            &two,
            vec![script(
                ScriptKind::Migration,
                None,
                "0001_a.sql",
                "select 1;",
            )],
            "t",
        )
        .unwrap_err();
        assert!(err.to_string().contains("2 datasources"));
    }

    #[test]
    fn invalid_metadata_is_refused() {
        let err = Package::build("app.yaml", "schema_version: 1", vec![], "t").unwrap_err();
        assert!(matches!(err, PackageError::Metadata(_)));
    }
}
