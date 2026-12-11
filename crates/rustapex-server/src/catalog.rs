//! Verifies that metadata only references tables and columns that exist (E05-009).
//!
//! Schema validation restricts identifiers to `^[a-z_][a-z0-9_]*$`; this second line of defence
//! checks every referenced table and column against the datasource's real catalogue before an
//! application version can go live. SQL generators later quote these verified names with
//! `Dialect::quote_ident` — nothing unverified ever reaches generated SQL.

use std::collections::BTreeMap;

use rustapex_db::DatabaseError;
use rustapex_metadata::model::{ApplicationDefinition, Lov};
use rustapex_metadata::{Issue, IssueKind};

use crate::datasources::{CatalogError, DEFAULT_SCHEMA, DatasourceRegistry};
use crate::error::ApiError;

/// One table referenced by metadata, with every column reference and where it comes from.
#[derive(Debug, Default)]
struct TableUse {
    /// Paths of every reference to the table itself (one per region / LOV).
    table_paths: Vec<String>,
    /// (path, column)
    columns: Vec<(String, String)>,
}

/// Returns catalogue issues (empty when everything exists). A datasource that cannot be
/// reached is an error, not an issue: the version is neither proven valid nor invalid.
pub async fn verify(
    def: &ApplicationDefinition,
    registry: &DatasourceRegistry,
) -> Result<Vec<Issue>, ApiError> {
    let mut uses: BTreeMap<(String, String, String), TableUse> = BTreeMap::new();
    let mut add = |ds: &str,
                   schema: Option<&str>,
                   table: &str,
                   table_path: String,
                   columns: Vec<(String, String)>| {
        let key = (
            ds.to_owned(),
            schema.unwrap_or(DEFAULT_SCHEMA).to_owned(),
            table.to_owned(),
        );
        let entry = uses.entry(key).or_default();
        entry.table_paths.push(table_path);
        entry.columns.extend(columns);
    };

    for (pi, page) in def.pages.iter().enumerate() {
        for region in page.all_regions() {
            let rbase = format!("/pages/{pi}/regions[{}]", region.id);
            if let Some(src) = region.table_source() {
                let mut cols = Vec::new();
                for (i, c) in src.columns.iter().enumerate() {
                    cols.push((format!("{rbase}/source/columns/{i}"), c.clone()));
                }
                if let Some(pk) = &src.primary_key {
                    cols.push((format!("{rbase}/source/primary_key"), pk.clone()));
                }
                for (i, o) in src.order_by.iter().enumerate() {
                    cols.push((
                        format!("{rbase}/source/order_by/{i}/column"),
                        o.column.clone(),
                    ));
                }
                for item in &region.items {
                    if let Some(c) = &item.source {
                        cols.push((format!("{rbase}/items[{}]/source", item.name), c.clone()));
                    }
                }
                add(
                    &src.datasource,
                    src.schema.as_deref(),
                    &src.table,
                    format!("{rbase}/source/table"),
                    cols,
                );
            }
            for item in &region.items {
                if let Some(Lov::Table {
                    datasource,
                    table,
                    value_column,
                    label_column,
                }) = &item.lov
                {
                    let ipath = format!("{rbase}/items[{}]/lov", item.name);
                    let cols = vec![
                        (format!("{ipath}/value_column"), value_column.clone()),
                        (format!("{ipath}/label_column"), label_column.clone()),
                    ];
                    add(datasource, None, table, format!("{ipath}/table"), cols);
                }
            }
        }
    }

    let mut issues = Vec::new();
    for ((ds_name, schema, table), table_use) in uses {
        let Some(ds) = def.datasources.get(&ds_name) else {
            continue; // reported by semantic validation
        };
        match registry.describe(ds, Some(&schema), &table).await {
            Ok(meta) => {
                for (path, column) in table_use.columns {
                    if !meta.columns.iter().any(|c| c.name == column) {
                        issues.push(catalog_issue(
                            path,
                            format!("column `{column}` does not exist in `{schema}.{table}` (datasource `{ds_name}`)"),
                        ));
                    }
                }
            }
            Err(CatalogError::Database(DatabaseError::NotFound(_))) => {
                for path in table_use.table_paths {
                    issues.push(catalog_issue(
                        path,
                        format!("table or view `{schema}.{table}` does not exist in datasource `{ds_name}`"),
                    ));
                }
            }
            Err(e) => {
                tracing::warn!(datasource = %ds_name, error = %e, "catalogue verification failed");
                return Err(ApiError::DatasourceUnavailable(format!(
                    "cannot verify metadata: datasource `{ds_name}` is unavailable"
                )));
            }
        }
    }
    issues.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(issues)
}

/// Query sources (schema 1.1) are valid metadata, but the runtime does not execute them yet,
/// so a version that uses one cannot go live (ADR-0015). One issue per region.
#[must_use]
pub fn unserved_query_sources(def: &ApplicationDefinition) -> Vec<Issue> {
    def.pages
        .iter()
        .enumerate()
        .flat_map(|(pi, page)| {
            page.all_regions()
                .filter(|r| r.query_source().is_some())
                .map(move |r| Issue {
                    kind: IssueKind::Semantic,
                    path: format!("/pages/{pi}/regions[{}]/source/query", r.id),
                    message: "query sources can be saved and validated, but cannot be published \
                              until the runtime executes them"
                        .to_owned(),
                })
        })
        .collect()
}

/// Drops cached catalogue entries for every datasource of `def`, so a verification sees the
/// database as it is now.
pub fn invalidate(def: &ApplicationDefinition, registry: &DatasourceRegistry) {
    for ds in def.datasources.values() {
        registry.invalidate(&ds.connection_secret);
    }
}

fn catalog_issue(path: String, message: String) -> Issue {
    Issue {
        kind: IssueKind::Catalog,
        path,
        message,
    }
}
