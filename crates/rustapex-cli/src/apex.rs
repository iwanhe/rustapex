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
