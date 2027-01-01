//! Platform API: application metadata lifecycle (FR-APP-001..006, 009, 010).
//!
//! ```text
//! GET    /api/v1/applications                         list
//! POST   /api/v1/applications                         create (YAML or JSON body) → draft r1
//! GET    /api/v1/applications/{slug}                  summary + version history
//! DELETE /api/v1/applications/{slug}                  archive (runtime stops serving it)
//! PUT    /api/v1/applications/{slug}/draft            save draft (new revision if none open)
//! POST   /api/v1/applications/{slug}/generate         {"datasource", "table", …} → report +
//!                                                     form page from a table, saved to the draft
//! POST   /api/v1/applications/{slug}/publish          publish the draft
//!
//! Draft saves and publish accept `If-Match: "<checksum>"` (the checksum the caller read:
//! the draft's, else the live version's for a save; the draft's for publish). A mismatch is
//! refused with 412 `precondition_failed` and changes nothing (E08-010).
//! POST   /api/v1/applications/{slug}/rollback         {"revision": n} → make n live again
//! GET    /api/v1/applications/{slug}/export           ?format=yaml|json&revision=n
//! GET    /api/v1/applications/{slug}/datasources      test each datasource connection
//! GET    /api/v1/applications/{slug}/datasources/{name}/tables          ?schema=
//! GET    /api/v1/applications/{slug}/datasources/{name}/tables/{table}  ?schema=
//! GET    /api/v1/applications/{slug}/roles                         roles and their holders
//! PUT    /api/v1/applications/{slug}/roles/{role}/users/{username} assign (ADMIN)
//! DELETE /api/v1/applications/{slug}/roles/{role}/users/{username} remove (ADMIN)
//!
//! Callers authenticate with a personal API token or a session (see `authz`). Reading needs
//! `apps:read` (ADMIN, DEVELOPER, AUDITOR), changing metadata and reading datasource
//! catalogues `apps:write` (ADMIN, DEVELOPER), role assignment `roles:manage` (ADMIN).
//!
//! Publish and rollback first verify every referenced table and column against the
//! datasource catalogue (E05-009); mismatches are returned as `catalog` issues (422).
//! POST   /api/v1/metadata/validate                    validate without saving
//! ```

use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::{Json, middleware};
use rustapex_auth::Permission;
use rustapex_metadata::{Format, ValidatedDefinition};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::authz::{Audit, Caller};
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use crate::store;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

/// In an environment that needs approved deployments (E10-007), metadata changes only through
/// them: creating, saving, generating, publishing and archiving are refused there.
pub(crate) fn unprotected(state: &AppState) -> ApiResult<()> {
    let env = state.environment_config();
    if env.deploy_approval {
        return Err(ApiError::ProtectedEnvironment(format!(
            "`{}` takes application changes only through approved deployments \
             (`rustapex app deploy`, then `rustapex app approve`)",
            env.name
        )));
    }
    Ok(())
}

pub fn router(state: AppState) -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(list, create))
        .routes(routes!(detail, archive))
        .routes(routes!(save_draft))
        .routes(routes!(generate))
        .routes(routes!(publish))
        .routes(routes!(rollback))
        .routes(routes!(export))
        .routes(routes!(datasources))
        .routes(routes!(list_tables))
        .routes(routes!(describe_table))
        .merge(super::roles::router())
        .merge(super::attributes::router())
        .merge(super::webhooks::router())
        .merge(super::preview::router())
        .merge(super::ai::application_router())
        .route_layer(middleware::from_fn_with_state(
            state,
            crate::authz::require_platform,
        ))
}

#[utoipa::path(
    get,
    path = "/",
    tag = "applications",
    operation_id = "applications_list",
    summary = "List applications",
    description = "Needs `apps:read` (personal API token scopes, or the signed-in user’s platform roles).",
    responses((status = 200, description = "Applications", body = Object)),
    security(("api_token" = ["apps:read"]), ("session" = [])),
)]
async fn list(State(state): State<AppState>) -> ApiResult<Json<Value>> {
    let ws = store::default_workspace(state.pool()).await?;
    let apps = store::list_applications(state.pool(), ws).await?;
    Ok(Json(json!({ "applications": apps })))
}

#[utoipa::path(
    get,
    path = "/{slug}",
    tag = "applications",
    operation_id = "applications_detail",
    summary = "Application summary and version history",
    description = "Needs `apps:read` (personal API token scopes, or the signed-in user’s platform roles).",
    responses((status = 200, description = "Application", body = Object)),
    security(("api_token" = ["apps:read"]), ("session" = [])),
)]
async fn detail(State(state): State<AppState>, Path(slug): Path<String>) -> ApiResult<Json<Value>> {
    let ws = store::default_workspace(state.pool()).await?;
    let app = store::get_application(state.pool(), ws, &slug).await?;
    let versions = store::list_versions(state.pool(), app.id).await?;
    Ok(Json(json!({ "application": app, "versions": versions })))
}

/// `POST /api/v1/metadata/validate` — dry run used by the CLI and CI (`apps:write`).
pub fn validate_router(state: AppState) -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(validate))
        .route_layer(middleware::from_fn_with_state(
            state,
            crate::authz::require_platform,
        ))
}

#[utoipa::path(
    post,
    path = "/validate",
    tag = "metadata",
    operation_id = "metadata_validate",
    summary = "Validate a metadata document without saving it",
    description = "Needs `apps:write` (personal API token scopes, or the signed-in user’s platform roles).",
    request_body(description = "Metadata document", content(("application/yaml"), ("application/json"))),
    responses((status = 200, description = "Validation result", body = Object)),
    security(("api_token" = ["apps:write"]), ("session" = [], "csrf" = [])),
)]
async fn validate(headers: HeaderMap, body: String) -> ApiResult<Json<Value>> {
    let v = parse_body(&headers, &body)?;
    Ok(Json(json!({
        "valid": true,
        "slug": v.definition.application.slug,
        "checksum": v.checksum,
    })))
}

#[utoipa::path(
    post,
    path = "/",
    tag = "applications",
    operation_id = "applications_create",
    summary = "Create an application from a metadata document (YAML or JSON) as draft revision 1",
    description = "Needs `apps:write` (personal API token scopes, or the signed-in user’s platform roles).",
    request_body(description = "Metadata document", content(("application/yaml"), ("application/json"))),
    responses((status = 201, description = "Created", body = Object)),
    security(("api_token" = ["apps:write"]), ("session" = [], "csrf" = [])),
)]
async fn create(
    State(state): State<AppState>,
    Audit(ctx): Audit,
    headers: HeaderMap,
    body: String,
) -> ApiResult<(StatusCode, Json<Value>)> {
    unprotected(&state)?;
    let v = parse_body(&headers, &body)?;
    let ws = store::default_workspace(state.pool()).await?;
    let version = store::create_application(state.pool(), ws, &v, &ctx).await?;
    tracing::info!(slug = %v.definition.application.slug, "application created");
    Ok((
        StatusCode::CREATED,
        Json(json!({ "slug": v.definition.application.slug, "version": version })),
    ))
}

#[utoipa::path(
    put,
    path = "/{slug}/draft",
    tag = "applications",
    operation_id = "applications_save_draft",
    summary = "Save the draft (a new revision when none is open); If-Match guards against lost updates",
    description = "Needs `apps:write` (personal API token scopes, or the signed-in user’s platform roles).",
    request_body(description = "Metadata document", content(("application/yaml"), ("application/json"))),
    params(("If-Match" = Option<String>, Header, description = "Checksum the caller read, quoted; a different current checksum answers 412")),
    responses((status = 200, description = "Draft saved", body = Object), (status = 201, description = "New draft revision", body = Object)),
    security(("api_token" = ["apps:write"]), ("session" = [], "csrf" = [])),
)]
async fn save_draft(
    State(state): State<AppState>,
    Audit(ctx): Audit,
    Path(slug): Path<String>,
    headers: HeaderMap,
    body: String,
) -> ApiResult<(StatusCode, Json<Value>)> {
    unprotected(&state)?;
    let v = parse_body(&headers, &body)?;
    let expected = if_match(&headers)?;
    let ws = store::default_workspace(state.pool()).await?;
    let (status, version, unchanged) =
        match store::save_draft(state.pool(), ws, &slug, &v, expected.as_deref(), &ctx).await? {
            store::DraftOutcome::Created(info) => (StatusCode::CREATED, info, false),
            store::DraftOutcome::Updated(info) => (StatusCode::OK, info, false),
            store::DraftOutcome::Unchanged(info) => (StatusCode::OK, info, true),
        };
    Ok((
        status,
        Json(json!({ "slug": slug, "version": version, "unchanged": unchanged })),
    ))
}

/// Body of `POST /{slug}/generate` (E08-012).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct GenerateRequest {
    datasource: String,
    table: String,
    #[serde(default)]
    schema: Option<String>,
    /// Declares `datasource` with this secret when the application has none of that name.
    #[serde(default)]
    connection_secret: Option<String>,
    /// A table (in `schema`) whose foreign key points to `table`'s key: the form page lists the
    /// open record's rows of it (master-detail, #134).
    #[serde(default)]
    detail: Option<String>,
}

fn shape(meta: &rustapex_db::TableMetadata) -> rustapex_metadata::generate::TableShape {
    use rustapex_metadata::generate::{ColumnShape, TableShape};
    TableShape {
        schema: meta.schema.clone(),
        name: meta.name.clone(),
        columns: meta
            .columns
            .iter()
            .map(|c| ColumnShape {
                name: c.name.clone(),
                data_type: c.data_type.clone(),
                nullable: c.nullable,
                primary_key: c.primary_key,
                has_default: c.has_default,
                generated: c.generated,
                references: c
                    .references
                    .as_ref()
                    .map(|r| (r.schema.clone(), r.table.clone(), r.column.clone())),
            })
            .collect(),
    }
}

/// Creates a report page and a form page for a table (E08-012): reads the table and the
/// tables its foreign keys point to from the datasource (and a detail table, whose rows the
/// form page lists for the open record, #134), adds the pages and a menu entry to
/// the editable version, validates the result and saves it as the draft. `If-Match` guards
/// the save like a draft save; without it the version read here is the precondition.
#[utoipa::path(
    post,
    path = "/{slug}/generate",
    tag = "applications",
    operation_id = "applications_generate",
    summary = "Generate a report and form page from a table into the draft",
    description = "Needs `apps:write` (personal API token scopes, or the signed-in user’s platform roles).",
    request_body(content = Object, content_type = "application/json"),
    params(("If-Match" = Option<String>, Header, description = "Checksum the caller read, quoted; a different current checksum answers 412")),
    responses((status = 200, description = "Draft updated", body = Object), (status = 201, description = "New draft revision", body = Object)),
    security(("api_token" = ["apps:write"]), ("session" = [], "csrf" = [])),
)]
async fn generate(
    State(state): State<AppState>,
    Audit(ctx): Audit,
    Path(slug): Path<String>,
    headers: HeaderMap,
    Json(body): Json<GenerateRequest>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    unprotected(&state)?;
    use rustapex_metadata::generate::{CrudRequest, crud_pages};
    let expected = if_match(&headers)?;
    let identifier = |v: &str| {
        v.len() <= 63
            && v.starts_with(|c: char| c.is_ascii_lowercase())
            && v.bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
    };
    if !identifier(&body.datasource) {
        return Err(ApiError::BadRequest(
            "datasource must be a metadata identifier".to_owned(),
        ));
    }
    let ws = store::default_workspace(state.pool()).await?;
    let app = store::get_application(state.pool(), ws, &slug).await?;
    let current = store::editable_version(state.pool(), app.id)
        .await?
        .ok_or_else(|| ApiError::NotFound("version not found".to_owned()))?;
    if let Some(expected) = &expected
        && *expected != current.info.checksum
    {
        return Err(ApiError::PreconditionFailed(
            "the draft changed since it was read; reload and try again".to_owned(),
        ));
    }

    let ds = match (
        current.definition.datasources.get(&body.datasource),
        &body.connection_secret,
    ) {
        (Some(ds), None) => ds.clone(),
        (Some(ds), Some(secret)) if *secret == ds.connection_secret => ds.clone(),
        (Some(_), Some(_)) => {
            return Err(ApiError::BadRequest(format!(
                "datasource `{}` already exists with another connection secret",
                body.datasource
            )));
        }
        (None, Some(secret)) => {
            if !secret.starts_with(rustapex_metadata::DATASOURCE_SECRET_PREFIX) {
                return Err(ApiError::BadRequest(
                    crate::datasources::DatasourceError::SecretNotAllowed(secret.clone())
                        .to_string(),
                ));
            }
            rustapex_metadata::model::Datasource {
                kind: rustapex_metadata::model::DatasourceType::Postgres,
                connection_secret: secret.clone(),
                description: None,
            }
        }
        (None, None) => {
            return Err(ApiError::NotFound(format!(
                "application `{slug}` has no datasource `{}`",
                body.datasource
            )));
        }
    };

    if !ds.kind.writable() {
        return Err(ApiError::BadRequest(format!(
            "datasource `{}` is an Oracle datasource, which is read-only; the generator makes forms. Add a report region instead",
            body.datasource
        )));
    }

    // Always read fresh: the generator follows the table as it is now.
    state.datasources().invalidate(&ds.connection_secret);
    let describe = |schema: Option<String>, table: String| {
        let state = state.clone();
        let ds = ds.clone();
        async move {
            let meta: ApiResult<std::sync::Arc<rustapex_db::TableMetadata>> = state
                .datasources()
                .describe(&ds, schema.as_deref(), &table)
                .await
                .map_err(|e| match e {
                    crate::datasources::CatalogError::Datasource(e) => e.into(),
                    crate::datasources::CatalogError::Database(e) => discovery_error(e),
                });
            meta
        }
    };
    if let Some(detail) = &body.detail
        && !identifier(detail)
    {
        return Err(ApiError::BadRequest(
            "detail must be a table name of lowercase letters, digits and underscores".to_owned(),
        ));
    }
    let meta = describe(body.schema.clone(), body.table.clone()).await?;
    let table = shape(&meta);
    let detail = match &body.detail {
        Some(name) => Some(shape(&*describe(body.schema.clone(), name.clone()).await?)),
        None => None,
    };
    let mut lookups = Vec::new();
    for (schema, name, _) in table.columns.iter().filter_map(|c| c.references.as_ref()) {
        if lookups
            .iter()
            .any(|l: &rustapex_metadata::generate::TableShape| {
                l.schema == *schema && l.name == *name
            })
        {
            continue;
        }
        // A lookup table the datasource user cannot read only loses its LOV.
        if let Ok(meta) = describe(Some(schema.clone()), name.clone()).await {
            lookups.push(shape(&meta));
        }
    }

    let document = serde_json::to_value(&current.definition)
        .map_err(|e| ApiError::Internal(anyhow::Error::new(e)))?;
    let generated = crud_pages(
        &document,
        &CrudRequest {
            datasource: &body.datasource,
            connection_secret: body.connection_secret.as_deref(),
            table: &table,
            lookups: &lookups,
            detail: detail.as_ref(),
        },
    )
    .map_err(|e| ApiError::BadRequest(e.to_string()))?;
    let v = rustapex_metadata::validate(&generated.definition)?;
    let precondition = expected.unwrap_or(current.info.checksum);
    let (status, version) =
        match store::save_draft(state.pool(), ws, &slug, &v, Some(&precondition), &ctx).await? {
            store::DraftOutcome::Created(info) => (StatusCode::CREATED, info),
            store::DraftOutcome::Updated(info) | store::DraftOutcome::Unchanged(info) => {
                (StatusCode::OK, info)
            }
        };
    tracing::info!(%slug, table = %table.name, "pages generated from a table");
    Ok((
        status,
        Json(json!({
            "slug": slug,
            "version": version,
            "report_page": generated.report_page,
            "form_page": generated.form_page,
            "detail_region": generated.detail_region,
            "skipped": generated.skipped,
        })),
    ))
}

#[utoipa::path(
    post,
    path = "/{slug}/publish",
    tag = "applications",
    operation_id = "applications_publish",
    summary = "Publish the draft after checking the datasource catalogue",
    description = "Needs `apps:write` (personal API token scopes, or the signed-in user’s platform roles).",
    params(("If-Match" = Option<String>, Header, description = "Checksum the caller read, quoted; a different current checksum answers 412")),
    responses((status = 200, description = "Published", body = Object)),
    security(("api_token" = ["apps:write"]), ("session" = [], "csrf" = [])),
)]
async fn publish(
    State(state): State<AppState>,
    Audit(ctx): Audit,
    Path(slug): Path<String>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    unprotected(&state)?;
    let expected = if_match(&headers)?;
    let ws = store::default_workspace(state.pool()).await?;
    let app = store::get_application(state.pool(), ws, &slug).await?;
    let draft = store::get_draft(state.pool(), app.id)
        .await?
        .ok_or_else(|| {
            ApiError::Conflict(format!("application `{slug}` has no draft to publish"))
        })?;
    if let Some(expected) = expected
        && expected != draft.info.checksum
    {
        return Err(ApiError::PreconditionFailed(format!(
            "the draft of `{slug}` changed since it was loaded (now revision {}); \
             review it again before publishing",
            draft.info.revision
        )));
    }
    verify_catalog(&state, &draft.definition).await?;
    let version = store::publish(state.pool(), ws, &slug, &draft.info.checksum, &ctx).await?;
    // Other replicas hear about it through `pg_notify` (sent on commit); this one drops its
    // entry now, so the next request here sees the new revision (E04-010).
    state.metadata_cache().invalidate(ws, &slug);
    tracing::info!(%slug, revision = version.revision, "application published");
    Ok(Json(json!({ "slug": slug, "version": version })))
}

#[derive(Debug, Deserialize)]
struct RollbackRequest {
    revision: i32,
}

#[utoipa::path(
    post,
    path = "/{slug}/rollback",
    tag = "applications",
    operation_id = "applications_rollback",
    summary = "Make an earlier revision live again (pending approval in a protected environment)",
    description = "Needs `apps:write`, `apps:deploy` (personal API token scopes, or the signed-in user’s platform roles).",
    request_body(content = Object, content_type = "application/json"),
    responses((status = 200, description = "Rolled back", body = Object), (status = 202, description = "Rollback waiting for approval", body = Object)),
    security(("api_token" = ["apps:write", "apps:deploy"]), ("session" = [], "csrf" = [])),
)]
async fn rollback(
    State(state): State<AppState>,
    Caller(caller): Caller,
    Audit(ctx): Audit,
    Path(slug): Path<String>,
    Json(req): Json<RollbackRequest>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    if state.environment_config().deploy_approval {
        // A rollback is a deployment here: it waits for another user's approval (202).
        caller.require(Permission::AppsDeploy)?;
        let request = crate::deploy::Request::Rollback {
            slug: &slug,
            revision: req.revision,
        };
        let d = crate::deploy::request(&state, request, &caller, &ctx).await?;
        return Ok((
            StatusCode::ACCEPTED,
            Json(json!({ "slug": slug, "deployment": d })),
        ));
    }
    let ws = store::default_workspace(state.pool()).await?;
    let app = store::get_application(state.pool(), ws, &slug).await?;
    // The target was valid when it was published, but the database may have changed since.
    if let Some(target) = store::get_version(state.pool(), app.id, Some(req.revision)).await? {
        verify_catalog(&state, &target.definition).await?;
    }
    let version = store::rollback(state.pool(), ws, &slug, req.revision, &ctx).await?;
    state.metadata_cache().invalidate(ws, &slug);
    tracing::info!(%slug, revision = version.revision, "application rolled back");
    Ok((
        StatusCode::OK,
        Json(json!({ "slug": slug, "version": version })),
    ))
}

#[utoipa::path(
    delete,
    path = "/{slug}",
    tag = "applications",
    operation_id = "applications_archive",
    summary = "Archive an application (the runtime stops serving it)",
    description = "Needs `apps:write` (personal API token scopes, or the signed-in user’s platform roles).",
    responses((status = 204, description = "Archived")),
    security(("api_token" = ["apps:write"]), ("session" = [], "csrf" = [])),
)]
async fn archive(
    State(state): State<AppState>,
    Audit(ctx): Audit,
    Path(slug): Path<String>,
) -> ApiResult<StatusCode> {
    unprotected(&state)?;
    let ws = store::default_workspace(state.pool()).await?;
    store::archive(state.pool(), ws, &slug, &ctx).await?;
    state.metadata_cache().invalidate(ws, &slug);
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Deserialize)]
struct ExportQuery {
    format: Option<String>,
    revision: Option<i32>,
}

#[utoipa::path(
    get,
    path = "/{slug}/export",
    tag = "applications",
    operation_id = "applications_export",
    summary = "Export a revision as YAML or JSON",
    description = "Needs `apps:read` (personal API token scopes, or the signed-in user’s platform roles).",
    params(("format" = Option<String>, Query, description = "`yaml` or `json`"), ("revision" = Option<String>, Query, description = "Revision number (default: live, else draft)")),
    responses((status = 200, description = "Metadata document", content(("application/yaml"), ("application/json")))),
    security(("api_token" = ["apps:read"]), ("session" = [])),
)]
async fn export(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    Query(q): Query<ExportQuery>,
) -> ApiResult<Response> {
    let format = match q.format.as_deref() {
        None | Some("yaml") => Format::Yaml,
        Some("json") => Format::Json,
        Some(other) => return Err(ApiError::BadRequest(format!("unknown format `{other}`"))),
    };
    let ws = store::default_workspace(state.pool()).await?;
    let app = store::get_application(state.pool(), ws, &slug).await?;
    let record = store::get_version(state.pool(), app.id, q.revision)
        .await?
        .ok_or_else(|| ApiError::NotFound("version not found".to_owned()))?;
    let text = rustapex_metadata::to_string(&record.definition, format)
        .map_err(|e| ApiError::Internal(anyhow::anyhow!(e)))?;
    let (content_type, ext) = match format {
        Format::Yaml => ("application/yaml; charset=utf-8", "yaml"),
        Format::Json => ("application/json", "json"),
    };
    let disposition = format!(
        "attachment; filename=\"{slug}-r{}.{ext}\"",
        record.info.revision
    );
    Ok((
        [
            (header::CONTENT_TYPE, content_type.to_owned()),
            (header::CONTENT_DISPOSITION, disposition),
            (
                header::HeaderName::from_static("x-rustapex-revision"),
                record.info.revision.to_string(),
            ),
            (
                header::HeaderName::from_static("x-rustapex-checksum"),
                record.info.checksum,
            ),
        ],
        text,
    )
        .into_response())
}

/// Tests every datasource of the application (published version, else latest draft) —
/// the platform's "test connection". Always 200; each entry carries its own status.
/// Needs `apps:write`: it reaches out to application databases.
#[utoipa::path(
    get,
    path = "/{slug}/datasources",
    tag = "applications",
    operation_id = "applications_datasources",
    summary = "Test the connection of every datasource",
    description = "Needs `apps:write` (personal API token scopes, or the signed-in user’s platform roles).",
    responses((status = 200, description = "Datasource status", body = Object)),
    security(("api_token" = ["apps:write"]), ("session" = [])),
)]
async fn datasources(
    State(state): State<AppState>,
    Caller(caller): Caller,
    Path(slug): Path<String>,
) -> ApiResult<Json<Value>> {
    caller.require(Permission::AppsWrite)?;
    let ws = store::default_workspace(state.pool()).await?;
    let app = store::get_application(state.pool(), ws, &slug).await?;
    let record = store::get_version(state.pool(), app.id, None)
        .await?
        .ok_or_else(|| ApiError::NotFound("version not found".to_owned()))?;
    let mut out = Vec::new();
    for (name, ds) in &record.definition.datasources {
        let status = match state.datasources().adapter(ds) {
            Err(e) => json!({ "status": "unavailable", "message": e.to_string() }),
            Ok(adapter) => match crate::datasources::check(adapter.as_ref()).await {
                Ok(h) => json!({
                    "status": "ok",
                    "adapter": h.adapter,
                    "database": h.database,
                    "server_version": h.server_version,
                }),
                Err(e) => {
                    tracing::warn!(%slug, datasource = %name, error = %e, "datasource check failed");
                    json!({ "status": "unavailable", "message": "cannot connect to the datasource" })
                }
            },
        };
        out.push(json!({
            "name": name,
            "type": ds.kind,
            "connection_secret": ds.connection_secret,
            "health": status,
        }));
    }
    Ok(Json(
        json!({ "slug": slug, "revision": record.info.revision, "datasources": out }),
    ))
}

/// Re-reads the catalogue of every datasource the definition uses and rejects references to
/// tables or columns that do not exist, and queries the datasource refuses (ADR-0022); and
/// rejects plugin steps and plugin jobs this server cannot run (E12-001, ADR-0049).
pub(crate) async fn verify_catalog(
    state: &AppState,
    definition: &rustapex_metadata::ApplicationDefinition,
) -> ApiResult<()> {
    crate::catalog::invalidate(definition, state.datasources());
    let mut issues = crate::catalog::verify(definition, state.datasources()).await?;
    // Plugin steps (E12-001): the plugins are installed here with the actions and grants
    // the steps need.
    let ids = rustapex_plugins::referenced_plugins(definition);
    if !ids.is_empty() {
        let installed = state
            .plugins()
            .find(&ids)
            .await
            .map_err(|e| ApiError::Internal(e.into()))?;
        issues.extend(rustapex_plugins::check_steps(definition, &installed));
        issues.extend(rustapex_plugins::check_jobs(definition, &installed));
    }
    if issues.is_empty() {
        Ok(())
    } else {
        Err(ApiError::Invalid(issues))
    }
}

#[derive(Debug, Deserialize)]
struct SchemaQuery {
    schema: Option<String>,
}

/// Resolves datasource `name` of the application's latest version (published, else draft).
async fn app_datasource(
    state: &AppState,
    slug: &str,
    name: &str,
) -> ApiResult<rustapex_metadata::model::Datasource> {
    let ws = store::default_workspace(state.pool()).await?;
    let app = store::get_application(state.pool(), ws, slug).await?;
    let record = store::get_version(state.pool(), app.id, None)
        .await?
        .ok_or_else(|| ApiError::NotFound("version not found".to_owned()))?;
    record
        .definition
        .datasources
        .get(name)
        .cloned()
        .ok_or_else(|| {
            ApiError::NotFound(format!("application `{slug}` has no datasource `{name}`"))
        })
}

/// Schema discovery (E05-005): tables and views the datasource user can see.
#[utoipa::path(
    get,
    path = "/{slug}/datasources/{name}/tables",
    tag = "applications",
    operation_id = "applications_list_tables",
    summary = "Tables and views the datasource user can see",
    description = "Needs `apps:write` (personal API token scopes, or the signed-in user’s platform roles).",
    params(("schema" = Option<String>, Query, description = "Schema to list")),
    responses((status = 200, description = "Tables", body = Object)),
    security(("api_token" = ["apps:write"]), ("session" = [])),
)]
async fn list_tables(
    State(state): State<AppState>,
    Caller(caller): Caller,
    Path((slug, name)): Path<(String, String)>,
    Query(q): Query<SchemaQuery>,
) -> ApiResult<Json<Value>> {
    caller.require(Permission::AppsWrite)?;
    let ds = app_datasource(&state, &slug, &name).await?;
    let adapter = state.datasources().adapter(&ds)?;
    let tables = adapter
        .list_tables(q.schema.as_deref())
        .await
        .map_err(discovery_error)?;
    Ok(Json(json!({ "datasource": name, "tables": tables })))
}

/// Schema discovery (E05-005): columns of one table or view. Always read fresh.
#[utoipa::path(
    get,
    path = "/{slug}/datasources/{name}/tables/{table}",
    tag = "applications",
    operation_id = "applications_describe_table",
    summary = "Columns of one table or view",
    description = "Needs `apps:write` (personal API token scopes, or the signed-in user’s platform roles).",
    params(("schema" = Option<String>, Query, description = "Schema of the table")),
    responses((status = 200, description = "Columns", body = Object)),
    security(("api_token" = ["apps:write"]), ("session" = [])),
)]
async fn describe_table(
    State(state): State<AppState>,
    Caller(caller): Caller,
    Path((slug, name, table)): Path<(String, String, String)>,
    Query(q): Query<SchemaQuery>,
) -> ApiResult<Json<Value>> {
    caller.require(Permission::AppsWrite)?;
    let ds = app_datasource(&state, &slug, &name).await?;
    state.datasources().invalidate(&ds.connection_secret);
    let meta = state
        .datasources()
        .describe(&ds, q.schema.as_deref(), &table)
        .await
        .map_err(|e| match e {
            crate::datasources::CatalogError::Datasource(e) => e.into(),
            crate::datasources::CatalogError::Database(e) => discovery_error(e),
        })?;
    Ok(Json(json!({ "datasource": name, "table": *meta })))
}

pub(crate) fn discovery_error(e: rustapex_db::DatabaseError) -> ApiError {
    match e {
        rustapex_db::DatabaseError::NotFound(what) => {
            ApiError::NotFound(format!("`{what}` not found"))
        }
        other => {
            tracing::warn!(error = %other, "schema discovery failed");
            ApiError::DatasourceUnavailable("the datasource is unavailable".to_owned())
        }
    }
}

/// The checksum in an `If-Match` header: one entity tag, quoted (`"…"`) or bare, made of the
/// 64 hex digits of a metadata checksum. `*` and absence mean "no precondition". Weak tags
/// and lists are refused: a checksum is an exact match or nothing.
pub(crate) fn if_match(headers: &HeaderMap) -> ApiResult<Option<String>> {
    let Some(value) = headers.get(header::IF_MATCH) else {
        return Ok(None);
    };
    let value = value
        .to_str()
        .map_err(|_| ApiError::BadRequest("If-Match is not valid text".to_owned()))?
        .trim();
    if value == "*" {
        return Ok(None);
    }
    let tag = value
        .strip_prefix('"')
        .and_then(|v| v.strip_suffix('"'))
        .unwrap_or(value);
    if tag.len() == 64 && tag.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(Some(tag.to_ascii_lowercase()))
    } else {
        Err(ApiError::BadRequest(
            "If-Match must be one metadata checksum (64 hex digits), optionally quoted".to_owned(),
        ))
    }
}

/// Picks the parser from `Content-Type` and validates the document.
fn parse_body(headers: &HeaderMap, body: &str) -> ApiResult<ValidatedDefinition> {
    let content_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let mime = content_type.split(';').next().unwrap_or_default().trim();
    let format = match mime {
        "application/json" => Format::Json,
        "application/yaml" | "application/x-yaml" | "text/yaml" | "text/x-yaml" => Format::Yaml,
        _ => {
            return Err(ApiError::UnsupportedMediaType(
                "send metadata as application/json or application/yaml".to_owned(),
            ));
        }
    };
    Ok(rustapex_metadata::load(body, format)?)
}
