//! `rustapex apex analyze`: the APEX migration report (E13-002, ADR-0044). Reads an APEX SQL
//! export (one file or a split export's directory) without running it; needs no server.

use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::Context as _;
use clap::{Subcommand, ValueEnum};
use rustapex_apex::Category;

#[derive(Debug, Subcommand)]
pub enum ApexCommand {
    /// Report how each component of an APEX export maps to RustAPEX: fully supported,
    /// supported with changes, manual conversion, unsupported, and security review. PL/SQL is
    /// never converted. Unzip a split export first.
    Analyze {
        /// The export: `f100.sql`, or the directory of a split export.
        path: PathBuf,
        #[arg(long, value_enum, default_value_t = ReportFormat::Markdown)]
        format: ReportFormat,
        /// Write the report to this file instead of stdout.
        #[arg(long, short)]
        output: Option<PathBuf>,
        /// Exit with status 1 when any finding is in this category (repeatable), for CI.
        #[arg(long = "fail-on", value_enum)]
        fail_on: Vec<CategoryArg>,
    },
    /// Turn an APEX export into a RustAPEX application draft: pages, regions, items, lists of
    /// values, buttons, required and pattern validations, simple dynamic actions, the menu, and
    /// authorization schemes as roles. SQL is rewritten to RustAPEX binds; PL/SQL is never
    /// converted. What is left out or changed is listed; the draft always validates. Create it
    /// with `rustapex app import`.
    Import {
        /// The export: `f100.sql`, or the directory of a split export.
        path: PathBuf,
        /// The environment variable holding the database URL of the APEX schema (or of the
        /// PostgreSQL database the tables moved to).
        #[arg(long, default_value = "RUSTAPEX_DB_APEX")]
        connection_secret: String,
        /// `oracle` (the APEX schema, read-only: forms are left out) or `postgres`.
        #[arg(long, value_enum, default_value_t = KindArg::Oracle)]
        datasource_type: KindArg,
        /// The datasource's name in the application.
        #[arg(long, default_value = "apex")]
        datasource: String,
        /// The application's slug (default: from the APEX alias).
        #[arg(long)]
        slug: Option<String>,
        #[arg(long, value_enum, default_value_t = DocFormat::Yaml)]
        format: DocFormat,
        /// Write the draft to this file instead of stdout.
        #[arg(long, short)]
        output: Option<PathBuf>,
        /// Also write the list of what was left out or changed, as JSON, to this file.
        #[arg(long)]
        notes: Option<PathBuf>,
    },
    /// Check that a JSON migration report meets the contract with tools that read it, such as
    /// APEX2NEXT: its JSON Schema (`schema/apex-analysis/v1`), counts that add up, findings in
    /// the files read. Exits with status 1 and lists every problem otherwise.
    Check {
        /// The report, as `rustapex apex analyze --format json` wrote it.
        report: PathBuf,
    },
    /// Print the JSON Schema of the migration report (version 1).
    Schema,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum KindArg {
    Oracle,
    Postgres,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum DocFormat {
    Yaml,
    Json,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum ReportFormat {
    /// For people.
    Markdown,
    /// The versioned report (`rustapex-apex-analysis` v1), for tools such as APEX2NEXT.
    Json,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum CategoryArg {
    WithChanges,
    Manual,
    Unsupported,
    SecurityReview,
}

impl From<CategoryArg> for Category {
    fn from(value: CategoryArg) -> Self {
        match value {
            CategoryArg::WithChanges => Category::WithChanges,
            CategoryArg::Manual => Category::Manual,
            CategoryArg::Unsupported => Category::Unsupported,
            CategoryArg::SecurityReview => Category::SecurityReview,
        }
    }
}

pub fn run(cmd: ApexCommand) -> anyhow::Result<ExitCode> {
    match cmd {
        ApexCommand::Import {
            path,
            connection_secret,
            datasource_type,
            datasource,
            slug,
            format,
            output,
            notes,
        } => {
            let options = rustapex_apex::ImportOptions {
                datasource,
                kind: match datasource_type {
                    KindArg::Oracle => rustapex_apex::DatasourceKind::Oracle,
                    KindArg::Postgres => rustapex_apex::DatasourceKind::Postgres,
                },
                connection_secret,
                slug,
            };
            let (report, imported) = rustapex_apex::import_path(&path, &options)?;
            let text = rustapex_metadata::to_string(
                &imported.validated.definition,
                match format {
                    DocFormat::Yaml => rustapex_metadata::Format::Yaml,
                    DocFormat::Json => rustapex_metadata::Format::Json,
                },
            )
            .map_err(anyhow::Error::msg)?;
            match &output {
                Some(file) => std::fs::write(file, &text)
                    .with_context(|| format!("cannot write {}", file.display()))?,
                None => print!("{text}"),
            }
            if let Some(file) = &notes {
                let body = serde_json::to_string_pretty(&imported.notes)? + "\n";
                std::fs::write(file, body)
                    .with_context(|| format!("cannot write {}", file.display()))?;
            }
            for n in &imported.notes {
                let page = n.page.map(|p| format!("page {p} · ")).unwrap_or_default();
                eprintln!(
                    "  {} {page}{} {}: {}",
                    if n.action == "left_out" { "✘" } else { "~" },
                    n.object.replace('_', " "),
                    n.name,
                    n.message
                );
            }
            let def = &imported.validated.definition;
            let left = imported
                .notes
                .iter()
                .filter(|n| n.action == "left_out")
                .count();
            eprintln!(
                "✔ {} v{}: {} page(s), valid (sha256 {}); {} left out, {} changed; {} of {} components need no change (`rustapex apex analyze` for the report)",
                def.application.slug,
                def.application.version,
                def.pages.len(),
                &imported.validated.checksum[..12],
                left,
                imported.notes.len() - left,
                report.summary.supported,
                report.summary.total,
            );
            Ok(ExitCode::SUCCESS)
        }
        ApexCommand::Schema => {
            print!("{}", rustapex_apex::SCHEMA_V1);
            Ok(ExitCode::SUCCESS)
        }
        ApexCommand::Check { report } => {
            let text = std::fs::read_to_string(&report)
                .with_context(|| format!("cannot read {}", report.display()))?;
            let value: serde_json::Value = serde_json::from_str(&text)
                .with_context(|| format!("{} is not JSON", report.display()))?;
            match rustapex_apex::check_report(&value) {
                Ok(()) => {
                    eprintln!(
                        "✔ {} meets the migration report contract (version {})",
                        report.display(),
                        rustapex_apex::VERSION
                    );
                    Ok(ExitCode::SUCCESS)
                }
                Err(problems) => {
                    for p in &problems {
                        eprintln!("✘ {p}");
                    }
                    eprintln!("{} problem(s) in {}", problems.len(), report.display());
                    Ok(ExitCode::from(1))
                }
            }
        }
        ApexCommand::Analyze {
            path,
            format,
            output,
            fail_on,
        } => {
            let report = rustapex_apex::analyze_path(&path)?;
            let text = match format {
                ReportFormat::Markdown => report.to_markdown(),
                ReportFormat::Json => format!("{}\n", report.to_json()),
            };
            match &output {
                Some(file) => {
                    std::fs::write(file, &text)
                        .with_context(|| format!("cannot write {}", file.display()))?;
                    let s = &report.summary;
                    eprintln!(
                        "✔ {} findings ({} supported, {} with changes, {} manual, {} unsupported, {} security review) written to {}",
                        s.total,
                        s.supported,
                        s.with_changes,
                        s.manual,
                        s.unsupported,
                        s.security_review,
                        file.display()
                    );
                }
                None => print!("{text}"),
            }
            let failed: Vec<&str> = fail_on
                .into_iter()
                .map(Category::from)
                .filter(|c| report.summary.get(*c) > 0)
                .map(Category::label)
                .collect();
            if failed.is_empty() {
                Ok(ExitCode::SUCCESS)
            } else {
                eprintln!("✘ findings in: {}", failed.join(", "));
                Ok(ExitCode::from(1))
            }
        }
    }
}
