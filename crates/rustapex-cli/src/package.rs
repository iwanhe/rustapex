//! `rustapex app migrate`, `app package`, `app deploy` and `app deployments` (E03-010, E10-006).

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, bail};
use rustapex_metadata::Format;
use rustapex_metadata::migrate::migrate;
use rustapex_metadata::package::{Package, ScriptKind, SourceScript};

use crate::client::{Client, encode};

/// Upgrades metadata files to the latest schema version.
pub fn migrate_files(files: &[PathBuf], write: bool, check: bool) -> anyhow::Result<ExitCode> {
    if files.len() > 1 && !write && !check {
        bail!("with several files, pass --write (rewrite them) or --check (only report)");
    }
    let mut failed = false;
    for file in files {
        let path = file.to_string_lossy();
        let text =
            std::fs::read_to_string(file).with_context(|| format!("reading {}", file.display()))?;
        let format = Format::from_path(&path);
        let result = rustapex_metadata::parse(&text, format).and_then(|doc| migrate(&doc));
        let (upgraded, report) = match result {
            Ok(ok) => ok,
            Err(e) => {
                failed = true;
                eprintln!("✘ {} — {e}", file.display());
                for issue in &e.issues {
                    eprintln!("    {issue}");
                }
                continue;
            }
        };
        if !report.upgraded() {
            eprintln!("✔ {} is current (schema {})", file.display(), report.to);
            if !write && !check {
                print!("{text}");
            }
            continue;
        }
        for step in &report.steps {
            eprintln!("  {} → {}: {}", step.from, step.to, step.summary);
        }
        for change in report.breaking_changes() {
            eprintln!("  ⚠ breaking: {change}");
        }
        if check {
            failed = true;
            eprintln!(
                "✘ {} is schema {}, the latest is {}; run `rustapex app migrate --write {}`",
                file.display(),
                report.from,
                report.to,
                file.display()
            );
            continue;
        }
        let out = rustapex_metadata::to_string(&upgraded.definition, format)
            .map_err(|e| anyhow::anyhow!(e))?;
        if write {
            std::fs::write(file, out).with_context(|| format!("writing {}", file.display()))?;
            eprintln!(
                "✔ {} upgraded from schema {} to {} (object IDs kept; comments and key order \
                 are not)",
                file.display(),
                report.from,
                report.to
            );
        } else {
            print!("{out}");
            eprintln!(
                "✔ {} upgraded from schema {} to {}",
                file.display(),
                report.from,
                report.to
            );
        }
    }
    Ok(if failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    })
}

/// Reads the scripts of a project: `migrations/` and `seed/`, each with `.sql` files directly
/// inside (the application's only datasource) or in one subdirectory per datasource.
pub fn read_scripts(dir: &Path) -> anyhow::Result<Vec<SourceScript>> {
    let mut scripts = Vec::new();
    for kind in [ScriptKind::Migration, ScriptKind::Seed] {
        let root = dir.join(kind.directory());
        if !root.is_dir() {
            continue;
        }
        for (datasource, path) in sql_files(&root, true)? {
            let content = std::fs::read_to_string(&path)
                .with_context(|| format!("reading {}", path.display()))?;
            scripts.push(SourceScript {
                kind,
                datasource,
                name: file_name(&path),
                content,
            });
        }
    }
    Ok(scripts)
}

/// `.sql` files of `root` (datasource `None`) and, at the top level only, of its
/// subdirectories (datasource = directory name). Hidden files and other files are skipped.
fn sql_files(root: &Path, top: bool) -> anyhow::Result<Vec<(Option<String>, PathBuf)>> {
    let mut out = Vec::new();
    let mut entries: Vec<PathBuf> = std::fs::read_dir(root)
        .with_context(|| format!("reading {}", root.display()))?
        .map(|e| e.map(|e| e.path()))
        .collect::<Result<_, _>>()?;
    entries.sort();
    for path in entries {
        let name = file_name(&path);
        if name.starts_with('.') {
            continue;
        }
        if path.is_dir() {
            if !top {
                bail!(
                    "{}: scripts may be nested one level deep (one directory per datasource)",
                    path.display()
                );
            }
            for (_, file) in sql_files(&path, false)? {
                out.push((Some(name.clone()), file));
            }
        } else if name.to_ascii_lowercase().ends_with(".sql") {
            out.push((None, path));
        }
    }
    Ok(out)
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Builds `<slug>-<version>.rpx.json` from a project directory.
pub fn build(dir: &Path, file: &str, output: Option<PathBuf>) -> anyhow::Result<ExitCode> {
    let meta_path = dir.join(file);
    let text = std::fs::read_to_string(&meta_path)
        .with_context(|| format!("reading {}", meta_path.display()))?;
    let scripts = read_scripts(dir)?;
    let package = Package::build(
        file,
        &text,
        scripts,
        &format!("rustapex {}", env!("CARGO_PKG_VERSION")),
    )
    .map_err(|e| match e {
        rustapex_metadata::package::PackageError::Metadata(v) => {
            let details: Vec<String> = v.issues.iter().map(ToString::to_string).collect();
            anyhow::anyhow!("{}: {v}\n  {}", meta_path.display(), details.join("\n  "))
        }
        other => anyhow::anyhow!(other),
    })?;
    let out = output.unwrap_or_else(|| dir.join("dist").join(package.file_name()));
    if let Some(parent) = out.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }
    let mut json = serde_json::to_string_pretty(&package)?;
    json.push('\n');
    std::fs::write(&out, json).with_context(|| format!("writing {}", out.display()))?;
    println!(
        "✔ packaged {} {} (schema {}): {} migration(s), {} seed script(s)",
        package.application.slug,
        package.application.version,
        package.application.schema_version,
        package.migrations.len(),
        package.seed.len()
    );
    println!("  {}", out.display());
    println!("  {}", package.digest);
    Ok(ExitCode::SUCCESS)
}

/// Verifies a package locally, then deploys it.
pub async fn deploy(client: &Client, file: &Path) -> anyhow::Result<ExitCode> {
    let text =
        std::fs::read_to_string(file).with_context(|| format!("reading {}", file.display()))?;
    let (package, _) =
        Package::from_json(&text).with_context(|| format!("{} is not usable", file.display()))?;
    let body = serde_json::to_value(&package)?;
    let res = client.post_json("/api/v1/deployments", Some(&body)).await?;
    print_deployment(&res["deployment"]);
    Ok(ExitCode::SUCCESS)
}

/// Fetches the package live for `slug` on `source` and deploys it to `target`.
pub async fn promote(source: &Client, target: &Client, slug: &str) -> anyhow::Result<ExitCode> {
    let env = source.get_json("/api/v1/environment").await?;
    let from_env = env["name"].as_str().unwrap_or("unknown").to_owned();
    let app = source
        .get_json(&format!("/api/v1/applications/{}", encode(slug)))
        .await?;
    let Some(live) = app["application"]["published_revision"].as_i64() else {
        bail!("`{slug}` has no live revision in {from_env}");
    };
    // The newest successful package deployment whose result is what is live there now.
    let list = source
        .get_json(&format!(
            "/api/v1/deployments?application={}&status=succeeded&kind=package&limit=500",
            encode(slug)
        ))
        .await?;
    let deployments = list["deployments"].as_array().cloned().unwrap_or_default();
    let Some(origin) = deployments
        .iter()
        .find(|d| d["revision"].as_i64() == Some(live))
    else {
        bail!(
            "r{live} of `{slug}` in {from_env} did not come from a deployment package; \
             deploy a package there first"
        );
    };
    let id = origin["id"].as_str().unwrap_or_default().to_owned();
    let package = source
        .get_json(&format!("/api/v1/deployments/{id}/package"))
        .await?;
    // Never trust what came over the wire: verify it here as well.
    let (verified, _) = Package::from_json(&package.to_string())
        .with_context(|| format!("the package of deployment {id} in {from_env}"))?;
    if Some(verified.digest.as_str()) != origin["package_digest"].as_str() {
        bail!("the package of deployment {id} in {from_env} does not match its recorded digest");
    }
    println!(
        "  promoting {} {} from {from_env} (deployment {id}, {})",
        verified.application.slug, verified.application.version, verified.digest
    );
    let body = serde_json::json!({
        "package": package,
        "promoted_from": { "environment": from_env, "deployment": id },
    });
    let res = target.post_json("/api/v1/deployments", Some(&body)).await?;
    print_deployment(&res["deployment"]);
    Ok(ExitCode::SUCCESS)
}

/// Approves or rejects a pending deployment.
pub async fn decide(
    client: &Client,
    id: &str,
    what: &str,
    comment: Option<String>,
) -> anyhow::Result<ExitCode> {
    let id = uuid::Uuid::parse_str(id.trim()).context("deployment id")?;
    let body = comment.map(|c| serde_json::json!({ "comment": c }));
    let res = client
        .post_json(&format!("/api/v1/deployments/{id}/{what}"), body.as_ref())
        .await?;
    let d = &res["deployment"];
    if d["status"] == "rejected" {
        println!(
            "✔ rejected deployment {id} of {}",
            d["slug"].as_str().unwrap_or("?")
        );
    } else {
        print_deployment(d);
    }
    Ok(ExitCode::SUCCESS)
}

/// Prints a deployment that waits for approval.
pub fn print_pending(d: &serde_json::Value) {
    let what = if d["kind"] == "rollback" {
        format!(
            "rollback of {} to r{}",
            d["slug"].as_str().unwrap_or("?"),
            d["target_revision"]
        )
    } else {
        format!(
            "deployment of {} {}",
            d["slug"].as_str().unwrap_or("?"),
            d["version"].as_str().unwrap_or("?")
        )
    };
    let id = d["id"].as_str().unwrap_or("?");
    println!(
        "⏳ {what} waits for approval in {} (deployment {id})",
        d["environment"].as_str().unwrap_or("?")
    );
    println!("   another user approves it with: rustapex app approve {id}");
}

fn print_deployment(d: &serde_json::Value) {
    if d["status"] == "pending" {
        print_pending(d);
        return;
    }
    let scripts = d["scripts"].as_array().cloned().unwrap_or_default();
    let applied: Vec<&serde_json::Value> = scripts
        .iter()
        .filter(|s| s["outcome"] == "applied")
        .collect();
    for s in &applied {
        println!(
            "  applied {} {}/{}",
            s["kind"].as_str().unwrap_or("?"),
            s["datasource"].as_str().unwrap_or("?"),
            s["name"].as_str().unwrap_or("?")
        );
    }
    let live = if d["published"].as_bool().unwrap_or(false) {
        format!("r{} is live", d["revision"])
    } else {
        format!("r{} was already live", d["revision"])
    };
    let what = if d["kind"] == "rollback" {
        format!("rolled back {}", d["slug"].as_str().unwrap_or("?"))
    } else {
        format!(
            "deployed {} {}: {} script(s) applied, {} already applied",
            d["slug"].as_str().unwrap_or("?"),
            d["version"].as_str().unwrap_or("?"),
            applied.len(),
            scripts.len() - applied.len()
        )
    };
    println!(
        "✔ {what}; {live} in {} (deployment {})",
        d["environment"].as_str().unwrap_or("?"),
        d["id"].as_str().unwrap_or("?")
    );
}

/// Lists deployments, newest first.
pub async fn list(
    client: &Client,
    slug: Option<&str>,
    status: Option<&str>,
    limit: u32,
) -> anyhow::Result<ExitCode> {
    let mut path = format!("/api/v1/deployments?limit={limit}");
    if let Some(slug) = slug {
        path.push_str(&format!("&application={}", encode(slug)));
    }
    if let Some(status) = status {
        path.push_str(&format!("&status={}", encode(status)));
    }
    let body = client.get_json(&path).await?;
    let rows = body["deployments"].as_array().cloned().unwrap_or_default();
    if rows.is_empty() {
        println!("no deployments");
    }
    for d in rows {
        let applied = d["scripts"].as_array().map_or(0, |s| {
            s.iter().filter(|s| s["outcome"] == "applied").count()
        });
        let what = if d["kind"] == "rollback" {
            format!("rollback to r{}", d["target_revision"])
        } else {
            format!("{applied} script(s) applied")
        };
        let decided = d["decided_by"]
            .as_str()
            .map(|u| format!(", decided by {u}"))
            .unwrap_or_default();
        println!(
            "{}  {}  {:<12} {:<20} {:<10} {:<9} {:<5} {what}  by {}{decided}{}",
            d["started_at"].as_str().unwrap_or("?"),
            d["id"].as_str().unwrap_or("?"),
            d["environment"].as_str().unwrap_or("?"),
            d["slug"].as_str().unwrap_or("?"),
            d["version"].as_str().unwrap_or("?"),
            d["status"].as_str().unwrap_or("?"),
            d["revision"]
                .as_i64()
                .map_or_else(|| "-".to_owned(), |r| format!("r{r}")),
            d["deployed_by"].as_str().unwrap_or("?"),
            d["error"]
                .as_str()
                .map(|e| format!("\n    {e}"))
                .unwrap_or_default()
        );
    }
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn project() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rpx-pkg-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("migrations/primary")).unwrap();
        std::fs::create_dir_all(dir.join("seed")).unwrap();
        std::fs::write(
            dir.join("app.yaml"),
            "schema_version: \"1.0\"\napplication: { id: app_p, name: P, slug: p, version: 0.1.0 }\n\
             datasources:\n  primary: { type: postgres, connection_secret: RUSTAPEX_DB_PRIMARY }\n\
             pages:\n  - { id: home, page_number: 1, name: Home, path: / }\n",
        )
        .unwrap();
        std::fs::write(dir.join("migrations/primary/0002_b.sql"), "select 2;").unwrap();
        std::fs::write(dir.join("migrations/primary/0001_a.sql"), "select 1;").unwrap();
        std::fs::write(dir.join("migrations/primary/.gitkeep"), "").unwrap();
        std::fs::write(dir.join("migrations/README.md"), "notes").unwrap();
        std::fs::write(dir.join("seed/0001_rows.sql"), "select 3;").unwrap();
        dir
    }

    #[test]
    fn reads_scripts_by_directory() {
        let dir = project();
        let scripts = read_scripts(&dir).unwrap();
        let got: Vec<(ScriptKind, Option<&str>, &str)> = scripts
            .iter()
            .map(|s| (s.kind, s.datasource.as_deref(), s.name.as_str()))
            .collect();
        assert_eq!(
            got,
            [
                (ScriptKind::Migration, Some("primary"), "0001_a.sql"),
                (ScriptKind::Migration, Some("primary"), "0002_b.sql"),
                (ScriptKind::Seed, None, "0001_rows.sql"),
            ]
        );
        assert_eq!(build(&dir, "app.yaml", None).unwrap(), ExitCode::SUCCESS);
        let text = std::fs::read_to_string(dir.join("dist/p-0.1.0.rpx.json")).unwrap();
        let (package, _) = Package::from_json(&text).unwrap();
        assert_eq!(package.migrations.len(), 2);
        assert_eq!(package.seed[0].datasource, "primary");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn deeper_nesting_is_refused() {
        let dir = project();
        std::fs::create_dir_all(dir.join("migrations/primary/deeper")).unwrap();
        assert!(read_scripts(&dir).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn migrate_check_fails_for_an_old_document_and_write_upgrades_it() {
        let dir = project();
        let file = dir.join("app.yaml");
        assert_eq!(
            migrate_files(std::slice::from_ref(&file), false, true).unwrap(),
            ExitCode::FAILURE
        );
        assert_eq!(
            migrate_files(std::slice::from_ref(&file), true, false).unwrap(),
            ExitCode::SUCCESS
        );
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains(rustapex_metadata::SCHEMA_VERSION), "{text}");
        assert_eq!(
            migrate_files(std::slice::from_ref(&file), false, true).unwrap(),
            ExitCode::SUCCESS
        );
        // Several files need --write or --check.
        assert!(migrate_files(&[file.clone(), file], false, false).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
