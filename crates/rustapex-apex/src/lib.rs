//! Oracle APEX migration (E13-002, ADR-0044): reads an APEX application export without running
//! it, maps each component to RustAPEX, and writes a migration report in five categories:
//! fully supported, supported with changes, manual conversion (PL/SQL and APEX API calls are
//! never converted), unsupported, and security review.
//!
//! The input is the SQL export, as one file (`f100.sql`) or split into a directory
//! (`install.sql`, `application/pages/page_00010.sql`, …). Nothing in it is executed: the
//! export is a script of PL/SQL calls, and only their literal arguments are read.

mod analyze;
mod parse;
mod report;

use std::path::{Path, PathBuf};

pub use analyze::{ApplicationInfo, Category, Finding};
pub use parse::{Call, Expr, calls};
pub use report::{Counts, FORMAT, Report, Source, VERSION};

/// The largest export read, all files together.
pub const MAX_BYTES: u64 = 256 * 1024 * 1024;
/// The most files read from a split export.
pub const MAX_FILES: usize = 20_000;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("cannot read {path}: {source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },
    #[error("{0} has no .sql files")]
    Empty(String),
    #[error("the export is larger than {} MiB", MAX_BYTES / 1024 / 1024)]
    TooLarge,
    #[error("the export has more than {MAX_FILES} files")]
    TooManyFiles,
    #[error("{0} holds no APEX application: no wwv_flow_imp/wwv_flow_api create calls were found")]
    NotAnExport(String),
}

/// Analyses files already read: `(name, text)` in install order.
pub fn analyze_files(files: &[(String, String)]) -> Result<Report, Error> {
    let mut all = Vec::new();
    for (name, text) in files {
        all.extend(parse::calls(name, text));
    }
    if all.is_empty() {
        let names = files
            .iter()
            .map(|(n, _)| n.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        return Err(Error::NotAnExport(if names.is_empty() {
            "the input".to_owned()
        } else {
            names
        }));
    }
    let (info, findings) = analyze::analyze(&all);
    Ok(Report::new(
        info,
        Source {
            files: files.iter().map(|(n, _)| n.clone()).collect(),
            calls: all.len(),
        },
        findings,
    ))
}

/// Analyses an export: one `.sql` file, or a directory of a split export. Files are read in
/// path order; symbolic links are not followed.
pub fn analyze_path(path: &Path) -> Result<Report, Error> {
    let io = |p: &Path| {
        let path = p.display().to_string();
        move |source| Error::Io { path, source }
    };
    let meta = std::fs::symlink_metadata(path).map_err(io(path))?;
    let mut paths = Vec::new();
    if meta.is_dir() {
        collect(path, &mut paths)?;
        paths.sort();
    } else if meta.is_file() {
        paths.push(path.to_path_buf());
    }
    if paths.is_empty() {
        return Err(Error::Empty(path.display().to_string()));
    }
    let mut total = 0u64;
    let mut files = Vec::new();
    for p in &paths {
        total += std::fs::metadata(p).map_err(io(p))?.len();
        if total > MAX_BYTES {
            return Err(Error::TooLarge);
        }
        let bytes = std::fs::read(p).map_err(io(p))?;
        let name = if meta.is_dir() {
            p.strip_prefix(path)
                .unwrap_or(p)
                .to_string_lossy()
                .replace('\\', "/")
        } else {
            p.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default()
        };
        files.push((name, String::from_utf8_lossy(&bytes).into_owned()));
    }
    analyze_files(&files)
}

fn collect(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), Error> {
    let entries = std::fs::read_dir(dir).map_err(|source| Error::Io {
        path: dir.display().to_string(),
        source,
    })?;
    for entry in entries {
        let entry = entry.map_err(|source| Error::Io {
            path: dir.display().to_string(),
            source,
        })?;
        let kind = entry.file_type().map_err(|source| Error::Io {
            path: entry.path().display().to_string(),
            source,
        })?;
        let path = entry.path();
        if kind.is_symlink() {
            continue;
        }
        if kind.is_dir() {
            collect(&path, out)?;
        } else if kind.is_file()
            && path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("sql"))
        {
            out.push(path);
            if out.len() > MAX_FILES {
                return Err(Error::TooManyFiles);
            }
        }
    }
    Ok(())
}
