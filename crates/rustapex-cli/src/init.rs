//! `rustapex init <dir>` (E10-001): a starting point for a metadata repository.
//!
//! Writes `app.yaml`, `.env.example`, `compose.yaml`, `README.md`, `.gitignore`,
//! `migrations/README.md` and a workflow that packages, deploys and promotes the application
//! (E10-009). Never overwrites: when any of these files already exists, nothing is written.

use std::path::{Path, PathBuf};

use anyhow::{Context as _, bail};
use rustapex_core::Slug;

/// Maximum application name length (metadata `label`).
const MAX_NAME_LEN: usize = 200;

/// (path relative to the project directory, template)
const FILES: &[(&str, &str)] = &[
    ("app.yaml", include_str!("../templates/init/app.yaml")),
    (
        ".env.example",
        include_str!("../templates/init/env.example"),
    ),
    (
        "compose.yaml",
        include_str!("../templates/init/compose.yaml"),
    ),
    ("README.md", include_str!("../templates/init/README.md")),
    (".gitignore", include_str!("../templates/init/gitignore")),
    (
        ".github/workflows/rustapex.yml",
        include_str!("../templates/init/workflow.yml"),
    ),
    (
        "migrations/README.md",
        include_str!("../templates/init/migrations.md"),
    ),
];

/// What `init` was asked to create.
#[derive(Debug)]
pub struct InitOptions {
    pub dir: PathBuf,
    /// Application slug; derived from the directory name when absent.
    pub slug: Option<String>,
    /// Display name; derived from the slug when absent.
    pub name: Option<String>,
}

/// The values the templates are filled with.
#[derive(Debug, PartialEq, Eq)]
struct Project {
    slug: String,
    name: String,
    app_id: String,
}

impl Project {
    fn new(options: &InitOptions) -> anyhow::Result<Self> {
        let slug = match &options.slug {
            Some(s) => s.clone(),
            None => slug_from_dir(&options.dir)?,
        };
        let slug = Slug::parse(slug.clone())
            .map_err(|e| anyhow::anyhow!("`{slug}` is not a valid application slug: {e}"))?;
        let slug = slug.as_str().to_owned();
        let name = options
            .name
            .clone()
            .unwrap_or_else(|| humanize(&slug))
            .trim()
            .to_owned();
        if name.is_empty() || name.chars().count() > MAX_NAME_LEN {
            bail!("the application name must have 1 to {MAX_NAME_LEN} characters");
        }
        if name.chars().any(char::is_control) {
            bail!("the application name must not contain control characters");
        }
        // `app_` + slug with underscores: a valid identifier (`^[a-z][a-z0-9_]*$`, ≤ 63).
        let app_id: String = format!("app_{}", slug.replace('-', "_"))
            .chars()
            .take(63)
            .collect();
        Ok(Self {
            app_id: app_id.trim_end_matches('_').to_owned(),
            slug,
            name,
        })
    }

    fn render(&self, template: &str) -> String {
        let quoted = |s: &str| serde_json::Value::String(s.to_owned()).to_string();
        template
            .replace("{{name_yaml}}", &quoted(&self.name))
            .replace(
                "{{title_yaml}}",
                &quoted(&format!("Welcome to {}", self.name)),
            )
            .replace("{{app_id}}", &self.app_id)
            .replace("{{slug}}", &self.slug)
            .replace("{{name}}", &self.name)
            .replace("{{version}}", rustapex_core::VERSION)
    }
}

/// Creates the project. Returns the files written (relative paths).
pub fn run(options: &InitOptions) -> anyhow::Result<Vec<PathBuf>> {
    let project = Project::new(options)?;
    let dir = &options.dir;
    if dir.exists() && !dir.is_dir() {
        bail!("{} exists and is not a directory", dir.display());
    }
    let existing: Vec<String> = FILES
        .iter()
        .map(|(rel, _)| dir.join(rel))
        .filter(|p| p.symlink_metadata().is_ok())
        .map(|p| p.display().to_string())
        .collect();
    if !existing.is_empty() {
        bail!(
            "refusing to overwrite existing files (nothing was written):\n  {}",
            existing.join("\n  ")
        );
    }
    let mut written = Vec::new();
    for (rel, template) in FILES {
        let path = dir.join(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("creating {}", parent.display()))?;
        }
        // `create_new` fails if the file appeared in the meantime: still never overwrites.
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .with_context(|| format!("creating {}", path.display()))?;
        std::io::Write::write_all(&mut file, project.render(template).as_bytes())
            .with_context(|| format!("writing {}", path.display()))?;
        written.push(PathBuf::from(rel));
    }
    Ok(written)
}

/// `My Orders_2` → `my-orders-2`.
fn slug_from_dir(dir: &Path) -> anyhow::Result<String> {
    let base = dir
        .canonicalize()
        .ok()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        .or_else(|| dir.file_name().map(|n| n.to_string_lossy().into_owned()))
        .unwrap_or_default();
    let mut slug = String::new();
    for c in base.to_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            slug.push(c);
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let slug = slug.trim_end_matches('-').to_owned();
    if slug.is_empty() {
        bail!(
            "cannot derive an application slug from `{}`; pass --slug",
            dir.display()
        );
    }
    Ok(slug)
}

/// `purchase-request` → `Purchase Request`.
fn humanize(slug: &str) -> String {
    slug.split('-')
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut chars = w.chars();
            chars.next().map_or_else(String::new, |first| {
                first.to_uppercase().chain(chars).collect()
            })
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("rustapex-init-{}-{name}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn options(dir: PathBuf) -> InitOptions {
        InitOptions {
            dir,
            slug: None,
            name: None,
        }
    }

    #[test]
    fn creates_a_project_whose_metadata_validates() {
        let root = temp_dir("ok");
        let dir = root.join("Sales Orders");
        let written = run(&options(dir.clone())).unwrap();
        assert_eq!(written.len(), FILES.len());
        for (rel, _) in FILES {
            let text = std::fs::read_to_string(dir.join(rel)).unwrap();
            assert!(
                !text.contains("{{name") && !text.contains("{{slug}}"),
                "{rel}"
            );
        }
        let yaml = std::fs::read_to_string(dir.join("app.yaml")).unwrap();
        let v = rustapex_metadata::load(&yaml, rustapex_metadata::Format::Yaml).unwrap();
        assert_eq!(v.definition.application.slug, "sales-orders");
        assert_eq!(v.definition.application.id, "app_sales_orders");
        assert_eq!(v.definition.application.name, "Sales Orders");
        let compose = std::fs::read_to_string(dir.join("compose.yaml")).unwrap();
        assert!(compose.contains("name: sales-orders"));
        let workflow = std::fs::read_to_string(dir.join(".github/workflows/rustapex.yml")).unwrap();
        assert!(
            workflow.contains("${{ secrets.RUSTAPEX_QA_TOKEN }}"),
            "GitHub expressions kept"
        );
        assert!(workflow.contains("rustapex-app.yml@main"));
        assert!(workflow.contains("# Validates and packages Sales Orders"));
        assert!(
            std::fs::read_to_string(dir.join(".gitignore"))
                .unwrap()
                .contains(".env")
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn names_are_quoted_in_yaml() {
        let root = temp_dir("quote");
        let mut opts = options(root.join("x"));
        opts.slug = Some("tricky".into());
        opts.name = Some("Orders: \"v2\" # not a comment".into());
        run(&opts).unwrap();
        let yaml = std::fs::read_to_string(root.join("x/app.yaml")).unwrap();
        let v = rustapex_metadata::load(&yaml, rustapex_metadata::Format::Yaml).unwrap();
        assert_eq!(
            v.definition.application.name,
            "Orders: \"v2\" # not a comment"
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn refuses_to_overwrite_and_writes_nothing() {
        let root = temp_dir("existing");
        std::fs::write(root.join("README.md"), "mine").unwrap();
        let err = run(&options(root.clone())).unwrap_err().to_string();
        assert!(err.contains("refusing to overwrite"), "{err}");
        assert!(err.contains("README.md"), "{err}");
        assert_eq!(
            std::fs::read_to_string(root.join("README.md")).unwrap(),
            "mine"
        );
        assert!(
            !root.join("app.yaml").exists(),
            "nothing else may be written"
        );
        // A second init over a complete project is refused as well.
        let fresh = root.join("again");
        run(&options(fresh.clone())).unwrap();
        assert!(run(&options(fresh)).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn rejects_bad_slugs_names_and_targets() {
        let root = temp_dir("bad");
        let mut opts = options(root.join("x"));
        opts.slug = Some("Not_A_Slug".into());
        assert!(
            run(&opts)
                .unwrap_err()
                .to_string()
                .contains("not a valid application slug")
        );
        let mut opts = options(root.join("y"));
        opts.name = Some("line\nbreak".into());
        assert!(run(&opts).is_err());
        assert!(
            run(&options(root.join("---")))
                .unwrap_err()
                .to_string()
                .contains("--slug")
        );
        std::fs::write(root.join("file"), "x").unwrap();
        assert!(
            run(&options(root.join("file")))
                .unwrap_err()
                .to_string()
                .contains("not a directory")
        );
        assert!(!root.join("x").exists() && !root.join("y").exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn slugs_and_names_are_derived_from_the_directory() {
        assert_eq!(
            slug_from_dir(Path::new("/tmp/My Orders_2")).unwrap(),
            "my-orders-2"
        );
        assert_eq!(humanize("purchase-request"), "Purchase Request");
        assert!(slug_from_dir(Path::new("/tmp/9lives")).is_ok()); // rejected later by Slug
        let p = Project::new(&InitOptions {
            dir: PathBuf::from("/tmp/9lives"),
            slug: None,
            name: None,
        });
        assert!(p.is_err(), "slugs must start with a letter");
    }
}
