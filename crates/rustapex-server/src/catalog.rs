//! Verifies that metadata only references tables and columns that exist (E05-009).
//!
//! Schema validation restricts identifiers to `^[a-z_][a-z0-9_]*$`; this second line of defence
//! checks every referenced table and column against the datasource's real catalogue before an
//! application version can go live. SQL generators later quote these verified names with
//! `Dialect::quote_ident` — nothing unverified ever reaches generated SQL.
//!
//! Query sources and query lists of values (schema 1.1, ADR-0022) are rendered and described
//! by their datasource (prepared, never run): a statement the database refuses, output columns
//! the report or list cannot use, or parameters of a type the runtime cannot bind are issues.
//! A datasource that is down fails the publish (it is neither proven valid nor invalid).
//!
//! Workflow subjects (schema 1.2, ADR-0024) are checked the same way: table, primary key,
//! status column, column assignees and route condition columns. Row policies (schema 1.3,
//! ADR-0029) too: their table and columns, and every query as a limited viewer runs it. So are
//! REST resources (schema 1.4, ADR-0031): their table and every column they name.

use std::collections::BTreeMap;

use rustapex_data::{LovAccess, ReportAccess, RowRule};
use rustapex_db::DatabaseError;
use rustapex_metadata::model::{ApplicationDefinition, Lov, Query, WorkflowAssignee, WorkflowNext};
use rustapex_metadata::workflow::Decision;
use rustapex_metadata::{Issue, IssueKind};

use crate::datasources::{CatalogError, DatasourceRegistry, default_schema};
use crate::error::ApiError;
use crate::queries::{Binds, PlanError, PlannedQuery, plan_for, refusal_message};
use crate::row_access::rules_for_check;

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
    // The schema a table without one lives in, by datasource name.
    let unnamed = |ds: &str| {
        default_schema(
            def.datasources
                .get(ds)
                .map_or(rustapex_metadata::model::DatasourceType::Postgres, |d| {
                    d.kind
                }),
        )
    };
    let mut add = |ds: &str,
                   schema: Option<&str>,
                   table: &str,
                   table_path: String,
                   columns: Vec<(String, String)>| {
        let key = (
            ds.to_owned(),
            schema.unwrap_or(unnamed(ds)).to_owned(),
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
                if let Some(parent) = region.grid.as_ref().and_then(|g| g.parent_column.as_ref()) {
                    cols.push((format!("{rbase}/grid/parent_column"), parent.clone()));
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
                    parents,
                }) = &item.lov
                {
                    let ipath = format!("{rbase}/items[{}]/lov", item.name);
                    let mut cols = vec![
                        (format!("{ipath}/value_column"), value_column.clone()),
                        (format!("{ipath}/label_column"), label_column.clone()),
                    ];
                    for (i, p) in parents.iter().enumerate() {
                        cols.push((format!("{ipath}/parents/{i}/column"), p.column.clone()));
                    }
                    add(datasource, None, table, format!("{ipath}/table"), cols);
                }
            }
        }
    }

    // Workflow subjects (E09-002): the table, its key and status columns, column assignees
    // and every column a route condition reads.
    for wf in &def.workflows {
        let base = format!("/workflows[{}]", wf.id);
        let subject = &wf.subject;
        let mut cols = vec![(
            format!("{base}/subject/primary_key"),
            subject.primary_key.clone(),
        )];
        if let Some(c) = &subject.status_column {
            cols.push((format!("{base}/subject/status_column"), c.clone()));
        }
        for step in &wf.steps {
            let spath = format!("{base}/steps[{}]", step.id);
            if let Some(WorkflowAssignee::Column { column }) = &step.assignee {
                cols.push((format!("{spath}/assignee/column"), column.clone()));
            }
            for decision in Decision::ALL {
                if let Some(WorkflowNext::Routes(routes)) = step.next(decision) {
                    for (i, route) in routes.iter().enumerate() {
                        if let Some(when) = &route.when {
                            cols.push((
                                format!("{spath}/{}/{i}/when/column", decision.key()),
                                when.column.clone(),
                            ));
                        }
                    }
                }
            }
        }
        add(
            &subject.datasource,
            subject.schema.as_deref(),
            &subject.table,
            format!("{base}/subject/table"),
            cols,
        );
    }

    // REST resources (E11-001): the table, key, listed, read-only and order columns.
    for r in def.rest_api.iter().flat_map(|a| &a.resources) {
        let base = format!("/rest_api/resources[{}]", r.name);
        let src = &r.source;
        let mut cols: Vec<(String, String)> = src
            .columns
            .iter()
            .enumerate()
            .map(|(i, c)| (format!("{base}/source/columns/{i}"), c.clone()))
            .collect();
        if let Some(pk) = &src.primary_key {
            cols.push((format!("{base}/source/primary_key"), pk.clone()));
        }
        for (i, o) in src.order_by.iter().enumerate() {
            cols.push((
                format!("{base}/source/order_by/{i}/column"),
                o.column.clone(),
            ));
        }
        add(
            &src.datasource,
            src.schema.as_deref(),
            &src.table,
            format!("{base}/source/table"),
            cols,
        );
    }

    // Writing endpoints (E11-007): the table, key and written columns of a `write` process.
    for e in def.rest_api.iter().flat_map(|a| &a.endpoints) {
        let Some(rustapex_metadata::model::RestProcess::Write {
            datasource,
            schema,
            table,
            primary_key,
            values,
            ..
        }) = &e.process
        else {
            continue;
        };
        let base = format!("/rest_api/endpoints[{}/v{}]/process", e.name, e.version);
        let mut cols = vec![(format!("{base}/primary_key"), primary_key.clone())];
        cols.extend(
            values
                .keys()
                .map(|c| (format!("{base}/values/{c}"), c.clone())),
        );
        add(
            datasource,
            schema.as_deref(),
            table,
            format!("{base}/table"),
            cols,
        );
    }

    // Application jobs (ADR-0049): the table, key and written columns of a `write` process.
    for j in &def.jobs {
        let rustapex_metadata::model::JobProcess::Write {
            datasource,
            schema,
            table,
            primary_key,
            values,
            ..
        } = &j.process
        else {
            continue;
        };
        let base = format!("/jobs[{}]/process", j.id);
        let mut cols = vec![(format!("{base}/primary_key"), primary_key.clone())];
        cols.extend(
            values
                .keys()
                .map(|c| (format!("{base}/values/{c}"), c.clone())),
        );
        add(
            datasource,
            schema.as_deref(),
            table,
            format!("{base}/table"),
            cols,
        );
    }

    // Row policies (E07-012): the table and columns they name, on every table they limit.
    let secret = |ds: &str| {
        def.datasources
            .get(ds)
            .map(|d| d.connection_secret.as_str())
    };
    for policy in &def.row_policies {
        let base = format!("/row_policies[{}]", policy.id);
        let columns: Vec<(String, String)> = policy
            .conditions
            .iter()
            .enumerate()
            .map(|(i, c)| (format!("{base}/conditions/{i}/column"), c.column.clone()))
            .collect();
        let named = policy
            .schema
            .as_deref()
            .unwrap_or(unnamed(&policy.datasource));
        for ((ds, schema, table), table_use) in &mut uses {
            let limited = secret(ds) == secret(&policy.datasource)
                && *table == policy.table
                && policy.schema.as_ref().is_none_or(|s| s == schema);
            if limited && !(*ds == policy.datasource && schema == named) {
                table_use.columns.extend(columns.iter().cloned());
            }
        }
        let own = uses
            .entry((
                policy.datasource.clone(),
                named.to_owned(),
                policy.table.clone(),
            ))
            .or_default();
        own.table_paths.push(format!("{base}/table"));
        own.columns.extend(columns);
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
    verify_queries(def, registry, &mut issues).await?;
    issues.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(issues)
}

/// Describes every query source and query list of values (ADR-0022).
async fn verify_queries(
    def: &ApplicationDefinition,
    registry: &DatasourceRegistry,
    issues: &mut Vec<Issue>,
) -> Result<(), ApiError> {
    for (pi, page) in def.pages.iter().enumerate() {
        for region in page.all_regions() {
            let rbase = format!("/pages/{pi}/regions[{}]", region.id);
            if let Some(src) = region.query_source() {
                let path = format!("{rbase}/source/query");
                if let Some(planned) = described(
                    def,
                    registry,
                    Binds::Page(page),
                    &src.datasource,
                    &src.query,
                    &path,
                    issues,
                )
                .await?
                    && let Err(e) = ReportAccess::for_query(
                        planned.db.dialect(),
                        src,
                        &planned.rendered.sql,
                        planned.rendered.params.len(),
                        &planned.described.columns,
                    )
                {
                    issues.push(catalog_issue(path, e.to_string()));
                }
            }
            for item in &region.items {
                if let Some(Lov::Query { datasource, query }) = &item.lov {
                    let path = format!("{rbase}/items[{}]/lov/query", item.name);
                    if let Some(planned) = described(
                        def,
                        registry,
                        Binds::Page(page),
                        datasource,
                        query,
                        &path,
                        issues,
                    )
                    .await?
                        && let Err(e) = LovAccess::for_query(
                            planned.db.dialect(),
                            &planned.rendered.sql,
                            planned.rendered.params.len(),
                            &planned.described.columns,
                        )
                    {
                        issues.push(catalog_issue(path, e.to_string()));
                    }
                }
            }
        }
    }
    // REST endpoints (E11-002): their query, as their callers run it.
    for e in def.rest_api.iter().flat_map(|a| &a.endpoints) {
        let path = format!(
            "/rest_api/endpoints[{}/v{}]/source/query",
            e.name, e.version
        );
        let Some(src) = &e.source else {
            continue;
        };
        if let Some(planned) = described(
            def,
            registry,
            Binds::Endpoint(e),
            &src.datasource,
            &src.query,
            &path,
            issues,
        )
        .await?
            && let Err(err) = ReportAccess::for_query(
                planned.db.dialect(),
                src,
                &planned.rendered.sql,
                planned.rendered.params.len(),
                &planned.described.columns,
            )
        {
            issues.push(catalog_issue(path, err.to_string()));
        }
    }
    Ok(())
}

/// Plans one query; a statement the database refuses or cannot bind is an issue at `path`
/// (and `None`), a datasource that cannot be reached an error.
async fn described(
    def: &ApplicationDefinition,
    registry: &DatasourceRegistry,
    page: Binds<'_>,
    datasource: &str,
    query: &Query,
    path: &str,
    issues: &mut Vec<Issue>,
) -> Result<Option<PlannedQuery>, ApiError> {
    let everything =
        described_with(def, registry, page, datasource, query, &[], path, issues).await?;
    let rules = rules_for_check(def, datasource);
    if everything.is_none() || rules.is_empty() {
        return Ok(everything);
    }
    // Again as a viewer limited by the row policies runs it: the rewritten statement must be
    // valid too, or the page would fail for exactly those viewers.
    let known = issues.len();
    let limited =
        described_with(def, registry, page, datasource, query, &rules, path, issues).await?;
    for issue in &mut issues[known..] {
        issue.message = format!("with the row policies applied: {}", issue.message);
    }
    Ok(limited)
}

#[allow(clippy::too_many_arguments)]
async fn described_with(
    def: &ApplicationDefinition,
    registry: &DatasourceRegistry,
    page: Binds<'_>,
    datasource: &str,
    query: &Query,
    rules: &[RowRule],
    path: &str,
    issues: &mut Vec<Issue>,
) -> Result<Option<PlannedQuery>, ApiError> {
    match plan_for(registry, def, page, datasource, query, rules).await {
        Ok(planned) => {
            let unsupported = planned.unsupported_params();
            if unsupported.is_empty() {
                return Ok(Some(planned));
            }
            for (n, ty) in unsupported {
                issues.push(catalog_issue(
                    path.to_owned(),
                    format!("parameter {n} has type `{ty}`, which page or request values cannot be bound to yet; cast it, e.g. `::text`"),
                ));
            }
            Ok(None)
        }
        // Reported by semantic validation.
        Err(PlanError::UnknownDatasource(_)) => Ok(None),
        Err(PlanError::Render(e)) => {
            issues.push(catalog_issue(path.to_owned(), e.to_string()));
            Ok(None)
        }
        Err(PlanError::Describe(CatalogError::Database(
            DatabaseError::Query(message) | DatabaseError::NotFound(message),
        ))) => {
            issues.push(catalog_issue(
                path.to_owned(),
                format!(
                    "datasource `{datasource}` refused the query: {}",
                    refusal_message(&message)
                ),
            ));
            Ok(None)
        }
        Err(PlanError::Describe(e)) => {
            tracing::warn!(datasource = %datasource, error = %e, "query verification failed");
            Err(ApiError::DatasourceUnavailable(format!(
                "cannot verify metadata: datasource `{datasource}` is unavailable"
            )))
        }
    }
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
