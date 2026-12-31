//! AI drafts of application metadata (E13-001, ADR-0042).
//!
//! ```text
//! GET  /api/v1/ai                       whether AI is on, its provider and model, and whether
//!                                        the caller may ask
//! POST /api/v1/applications/{slug}/ai   {"prompt", "datasource"?, "tables"?, "schema"?, "page"?,
//!                                         "save"?}
//!                                        change an application: a proposal from its editable
//!                                        version, saved to the draft only with "save": true
//! POST /api/v1/ai/applications          {"prompt", "datasources"?, "datasource"?, "tables"?,
//!                                         "schema"?, "save"?}
//!                                        a new application: a proposal, created as draft
//!                                        revision 1 only with "save": true
//! ```
//!
//! Both need `ai:generate` and `apps:write`, and an AI provider configured on the server
//! (`RUSTAPEX_AI_PROVIDER`; off by default, 503 `ai_unavailable`). The provider receives the
//! JSON Schema, the application's metadata and the structure of the tables named (columns,
//! types, keys), never rows. Its answer passes schema, semantic and catalogue validation and
//! the guards of what AI may not change (datasources, identity, sign-in, row policies, REST
//! API, plugin steps); issues go back to it with their paths, three attempts at most. A
//! document that still fails is answered 422 `ai_draft_invalid` with its issues and is never
//! saved. Nothing is ever published by AI. Every request is audited (`ai_draft`), with the
//! prompt, the provider, the model, the attempts and the tokens.

use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Json, middleware};
use rustapex_ai::{DraftRequest, MAX_PROMPT_CHARS, Outcome};
use rustapex_auth::Permission;
use rustapex_metadata::model::{Datasource, DatasourceType};
use rustapex_metadata::{Issue, ValidatedDefinition};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use uuid::Uuid;

use super::applications::{discovery_error, if_match, unprotected};
use crate::authz::{Audit, Caller};
use crate::datasources::CatalogError;
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use crate::store::{self, AuditContext};

/// Tables one request may describe to the provider.
const MAX_TABLES: usize = 20;

/// `POST /{slug}/ai`, merged into the applications router.
pub fn application_router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(change))
}

/// `/api/v1/ai`.
pub fn router(state: AppState) -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(status))
        .routes(routes!(create))
        .route_layer(middleware::from_fn_with_state(
            state,
            crate::authz::require_platform,
        ))
}

/// Body of `POST /api/v1/applications/{slug}/ai`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ChangeRequest {
    prompt: String,
    /// The application's datasource the `tables` are in.
    #[serde(default)]
    datasource: Option<String>,
    /// Tables whose structure the provider may see.
    #[serde(default)]
    tables: Vec<String>,
    #[serde(default)]
    schema: Option<String>,
    /// Limit the change to this page (the Page Designer's region generation): nothing else in
    /// the document may change.
    #[serde(default)]
    page: Option<String>,
    /// Save a valid draft (needs no further call); otherwise only propose it.
    #[serde(default)]
    save: bool,
}

/// Body of `POST /api/v1/ai/applications`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateRequest {
    prompt: String,
    /// The datasources the new application may use.
    #[serde(default)]
    datasources: BTreeMap<String, Datasource>,
    #[serde(default)]
    datasource: Option<String>,
    #[serde(default)]
    tables: Vec<String>,
    #[serde(default)]
    schema: Option<String>,
    #[serde(default)]
    save: bool,
}

#[utoipa::path(
    get,
    path = "/",
    tag = "applications",
    operation_id = "ai_status",
    summary = "Whether AI drafts are on, with which provider and model, and whether the caller may ask",
    description = "Needs `apps:read`. Names the provider and model; never a key or an address.",
    responses((status = 200, description = "AI status", body = Object)),
    security(("api_token" = ["apps:read"]), ("session" = [])),
)]
async fn status(State(state): State<AppState>, Caller(caller): Caller) -> ApiResult<Json<Value>> {
    caller.require(Permission::AppsRead)?;
    let allowed = caller.require(Permission::AiGenerate).is_ok()
        && caller.require(Permission::AppsWrite).is_ok();
    Ok(Json(match state.ai() {
        Some(ai) => json!({
            "enabled": true,
            "provider": ai.provider().name(),
            "model": ai.provider().model(),
            "allowed": allowed,
            "max_prompt_chars": MAX_PROMPT_CHARS,
            "max_tables": MAX_TABLES,
        }),
        None => json!({ "enabled": false, "allowed": allowed }),
    }))
}

#[utoipa::path(
    post,
    path = "/{slug}/ai",
    tag = "applications",
    operation_id = "applications_ai_draft",
    summary = "Ask AI to change an application; a valid result is proposed, or saved to the draft",
    description = "Needs `ai:generate` and `apps:write`, and an AI provider on the server. The provider sees the metadata and the structure of the tables named, never rows. Never publishes.",
    request_body(content = Object, content_type = "application/json"),
    params(("If-Match" = Option<String>, Header, description = "Checksum the caller read, quoted; a different current checksum answers 412")),
    responses(
        (status = 200, description = "A valid proposal, or the draft saved", body = Object),
        (status = 201, description = "Saved as a new draft revision", body = Object),
        (status = 422, description = "Still invalid after the last attempt; nothing saved", body = Object),
        (status = 503, description = "AI is not configured, or the provider failed", body = Object),
    ),
    security(("api_token" = ["ai:generate", "apps:write"]), ("session" = [], "csrf" = [])),
)]
async fn change(
    State(state): State<AppState>,
    Caller(caller): Caller,
    Audit(ctx): Audit,
    Path(slug): Path<String>,
    headers: HeaderMap,
    Json(body): Json<ChangeRequest>,
) -> ApiResult<Response> {
    caller.require(Permission::AiGenerate)?;
    unprotected(&state)?;
    check_prompt(&body.prompt)?;
    let expected = if_match(&headers)?;
    let ai = enabled(&state)?;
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
    if let Some(page) = &body.page
        && !current.definition.pages.iter().any(|p| p.id == *page)
    {
        return Err(ApiError::NotFound(format!(
            "application `{slug}` has no page `{page}`"
        )));
    }
    let base = serde_json::to_value(&current.definition)
        .map_err(|e| ApiError::Internal(anyhow::Error::new(e)))?;
    let tables = describe_tables(
        &state,
        &current.definition.datasources,
        body.datasource.as_deref(),
        body.schema.as_deref(),
        &body.tables,
    )
    .await?;
    let _slot = ai
        .slot()
        .ok_or(ApiError::TooManyRequests { retry_after: 30 })?;
    let request = DraftRequest {
        instruction: &body.prompt,
        base: Some(&base),
        datasources: None,
        tables: &tables,
        page: body.page.as_deref(),
    };
    let result = rustapex_ai::draft(ai.provider(), &request, &Catalogue(&state)).await;
    let record = Record {
        state: &state,
        ctx: &ctx,
        ws,
        application: Some(app.id),
        slug: &slug,
        prompt: &body.prompt,
        tables: &body.tables,
    };
    let draft = match result {
        Ok(draft) => draft,
        Err(e) => {
            record
                .write(ai.provider(), None, Some(&e.to_string()))
                .await;
            return Err(ai_error(e));
        }
    };
    let Outcome::Valid(v) = &draft.outcome else {
        record.write(ai.provider(), Some(&draft), None).await;
        return Ok(invalid(&draft));
    };
    if !body.save {
        record.write(ai.provider(), Some(&draft), None).await;
        return Ok(proposal(&draft, v, None, StatusCode::OK));
    }
    let precondition = expected.unwrap_or(current.info.checksum);
    let (status, version) =
        match store::save_draft(state.pool(), ws, &slug, v, Some(&precondition), &ctx).await? {
            store::DraftOutcome::Created(info) => (StatusCode::CREATED, info),
            store::DraftOutcome::Updated(info) | store::DraftOutcome::Unchanged(info) => {
                (StatusCode::OK, info)
            }
        };
    record
        .saved(version.revision)
        .write(ai.provider(), Some(&draft), None)
        .await;
    tracing::info!(%slug, revision = version.revision, "AI draft saved");
    Ok(proposal(&draft, v, Some(json!(version)), status))
}

#[utoipa::path(
    post,
    path = "/applications",
    tag = "applications",
    operation_id = "ai_draft_application",
    summary = "Ask AI for a new application; a valid result is proposed, or created as draft revision 1",
    description = "Needs `ai:generate` and `apps:write`, and an AI provider on the server. The provider sees the structure of the tables named, never rows. Never publishes.",
    request_body(content = Object, content_type = "application/json"),
    responses(
        (status = 200, description = "A valid proposal", body = Object),
        (status = 201, description = "Created as draft revision 1", body = Object),
        (status = 422, description = "Still invalid after the last attempt; nothing saved", body = Object),
        (status = 503, description = "AI is not configured, or the provider failed", body = Object),
    ),
    security(("api_token" = ["ai:generate", "apps:write"]), ("session" = [], "csrf" = [])),
)]
async fn create(
    State(state): State<AppState>,
    Caller(caller): Caller,
    Audit(ctx): Audit,
    Json(body): Json<CreateRequest>,
) -> ApiResult<Response> {
    caller.require(Permission::AiGenerate)?;
    unprotected(&state)?;
    check_prompt(&body.prompt)?;
    let ai = enabled(&state)?;
    for (name, ds) in &body.datasources {
        if !identifier(name) {
            return Err(ApiError::BadRequest(format!(
                "datasource name `{name}` must be a metadata identifier"
            )));
        }
        if !ds
            .connection_secret
            .starts_with(rustapex_metadata::DATASOURCE_SECRET_PREFIX)
        {
            return Err(ApiError::BadRequest(
                crate::datasources::DatasourceError::SecretNotAllowed(ds.connection_secret.clone())
                    .to_string(),
            ));
        }
    }
    let ws = store::default_workspace(state.pool()).await?;
    let tables = describe_tables(
        &state,
        &body.datasources,
        body.datasource.as_deref(),
        body.schema.as_deref(),
        &body.tables,
    )
    .await?;
    let datasources = serde_json::to_value(&body.datasources)
        .map_err(|e| ApiError::Internal(anyhow::Error::new(e)))?;
    let _slot = ai
        .slot()
        .ok_or(ApiError::TooManyRequests { retry_after: 30 })?;
    let request = DraftRequest {
        instruction: &body.prompt,
        base: None,
        datasources: Some(&datasources),
        tables: &tables,
        page: None,
    };
    let result = rustapex_ai::draft(ai.provider(), &request, &Catalogue(&state)).await;
    let mut record = Record {
        state: &state,
        ctx: &ctx,
        ws,
        application: None,
        slug: "",
        prompt: &body.prompt,
        tables: &body.tables,
    };
    let draft = match result {
        Ok(draft) => draft,
        Err(e) => {
            record
                .write(ai.provider(), None, Some(&e.to_string()))
                .await;
            return Err(ai_error(e));
        }
    };
    let Outcome::Valid(v) = &draft.outcome else {
        record.write(ai.provider(), Some(&draft), None).await;
        return Ok(invalid(&draft));
    };
    let slug = v.definition.application.slug.clone();
    record.slug = &slug;
    if !body.save {
        record.write(ai.provider(), Some(&draft), None).await;
        return Ok(proposal(&draft, v, None, StatusCode::OK));
    }
    let version = match store::create_application(state.pool(), ws, v, &ctx).await {
        Ok(version) => version,
        Err(e) => {
            record
                .write(ai.provider(), Some(&draft), Some(&e.to_string()))
                .await;
            return Err(e);
        }
    };
    let app = store::get_application(state.pool(), ws, &slug).await?;
    record.application = Some(app.id);
    record
        .saved(version.revision)
        .write(ai.provider(), Some(&draft), None)
        .await;
    tracing::info!(%slug, "application created from an AI draft");
    Ok(proposal(
        &draft,
        v,
        Some(json!(version)),
        StatusCode::CREATED,
    ))
}

fn identifier(v: &str) -> bool {
    !v.is_empty()
        && v.len() <= 63
        && v.starts_with(|c: char| c.is_ascii_lowercase() || c == '_')
        && v.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

fn check_prompt(prompt: &str) -> ApiResult<()> {
    let length = prompt.trim().chars().count();
    if length == 0 {
        return Err(ApiError::BadRequest("prompt is empty".to_owned()));
    }
    if length > MAX_PROMPT_CHARS {
        return Err(ApiError::BadRequest(format!(
            "prompt is longer than {MAX_PROMPT_CHARS} characters"
        )));
    }
    Ok(())
}

fn enabled(state: &AppState) -> ApiResult<&crate::ai::Ai> {
    state.ai().ok_or_else(|| {
        ApiError::AiUnavailable(
            "AI is not configured on this server (RUSTAPEX_AI_PROVIDER)".to_owned(),
        )
    })
}

/// The structure of `tables` in `datasource` (columns, types, keys), read fresh. Never rows.
async fn describe_tables(
    state: &AppState,
    datasources: &BTreeMap<String, Datasource>,
    datasource: Option<&str>,
    schema: Option<&str>,
    tables: &[String],
) -> ApiResult<Value> {
    if tables.is_empty() {
        return Ok(Value::Array(Vec::new()));
    }
    if tables.len() > MAX_TABLES {
        return Err(ApiError::BadRequest(format!(
            "at most {MAX_TABLES} tables per request"
        )));
    }
    if tables
        .iter()
        .chain(schema.map(str::to_owned).as_ref())
        .any(|t| !identifier(t))
    {
        return Err(ApiError::BadRequest(
            "table and schema names are lowercase letters, digits and underscores".to_owned(),
        ));
    }
    let name = match datasource {
        Some(name) => name.to_owned(),
        None if datasources.len() == 1 => datasources.keys().next().cloned().unwrap_or_default(),
        None => {
            return Err(ApiError::BadRequest(
                "name the datasource the tables are in".to_owned(),
            ));
        }
    };
    let ds = datasources
        .get(&name)
        .ok_or_else(|| ApiError::NotFound(format!("no datasource `{name}`")))?;
    state.datasources().invalidate(&ds.connection_secret);
    let mut described = Vec::new();
    for table in tables {
        let meta = state
            .datasources()
            .describe(ds, schema, table)
            .await
            .map_err(|e| match e {
                CatalogError::Datasource(e) => e.into(),
                CatalogError::Database(e) => discovery_error(e),
            })?;
        let mut entry =
            serde_json::to_value(&*meta).map_err(|e| ApiError::Internal(anyhow::Error::new(e)))?;
        if let Value::Object(map) = &mut entry {
            map.insert("datasource".to_owned(), Value::String(name.clone()));
            if ds.kind == DatasourceType::Oracle {
                map.insert(
                    "note".to_owned(),
                    Value::String(
                        "Oracle datasource: read-only, so only report, chart, KPI and cards regions and lists of values may use it"
                            .to_owned(),
                    ),
                );
            }
        }
        described.push(entry);
    }
    Ok(Value::Array(described))
}

/// The datasource catalogue check of publish, run on every attempt.
struct Catalogue<'a>(&'a AppState);

#[async_trait::async_trait]
impl rustapex_ai::Checker for Catalogue<'_> {
    async fn check(&self, v: &ValidatedDefinition) -> Result<Vec<Issue>, String> {
        crate::catalog::invalidate(&v.definition, self.0.datasources());
        crate::catalog::verify(&v.definition, self.0.datasources())
            .await
            .map_err(|e| e.to_string())
    }
}

fn ai_error(e: rustapex_ai::DraftError) -> ApiError {
    use rustapex_ai::{AiError, DraftError};
    match e {
        DraftError::Ai(AiError::Refused(_)) => ApiError::AiRefused(e.to_string()),
        DraftError::Ai(AiError::Config(_)) => {
            tracing::error!(error = %e, "AI provider settings");
            ApiError::AiUnavailable("the AI provider is not set up correctly".to_owned())
        }
        DraftError::Ai(_) => {
            tracing::warn!(error = %e, "AI provider failed");
            ApiError::AiUnavailable(e.to_string())
        }
        DraftError::Check(message) => ApiError::DatasourceUnavailable(message),
    }
}

fn summary(draft: &rustapex_ai::Draft) -> Value {
    json!({
        "attempts": draft.attempts,
        "usage": draft.usage,
        "model": draft.model,
    })
}

/// A valid draft: the canonical document and, when saved, the version.
fn proposal(
    draft: &rustapex_ai::Draft,
    v: &ValidatedDefinition,
    version: Option<Value>,
    status: StatusCode,
) -> Response {
    let mut body = json!({
        "valid": true,
        "saved": version.is_some(),
        "slug": v.definition.application.slug,
        "checksum": v.checksum,
        "document": v.document,
        "ai": summary(draft),
    });
    if let Some(version) = version {
        body["version"] = version;
    }
    (status, Json(body)).into_response()
}

/// Still invalid: the issues and the last document, which is not saved.
fn invalid(draft: &rustapex_ai::Draft) -> Response {
    let (document, issues) = match &draft.outcome {
        Outcome::Invalid { document, issues } => (document.clone(), issues.clone()),
        Outcome::Valid(_) => (None, Vec::new()),
    };
    (
        StatusCode::UNPROCESSABLE_ENTITY,
        Json(json!({
            "error": {
                "code": "ai_draft_invalid",
                "message": format!(
                    "the AI draft is still invalid after {} attempts; nothing was saved",
                    draft.attempts.len()
                ),
                "issues": issues,
            },
            "valid": false,
            "saved": false,
            "document": document,
            "ai": summary(draft),
        })),
    )
        .into_response()
}

/// One `ai_draft` audit row per request.
struct Record<'a> {
    state: &'a AppState,
    ctx: &'a AuditContext,
    ws: Uuid,
    application: Option<Uuid>,
    slug: &'a str,
    prompt: &'a str,
    tables: &'a [String],
}

impl Record<'_> {
    fn saved(self, revision: i32) -> Saved<Self> {
        Saved(self, revision)
    }

    async fn write(
        &self,
        provider: &dyn rustapex_ai::Provider,
        draft: Option<&rustapex_ai::Draft>,
        error: Option<&str>,
    ) {
        self.write_with(provider, draft, error, None).await;
    }

    async fn write_with(
        &self,
        provider: &dyn rustapex_ai::Provider,
        draft: Option<&rustapex_ai::Draft>,
        error: Option<&str>,
        revision: Option<i32>,
    ) {
        let mut data = Map::new();
        data.insert("provider".to_owned(), json!(provider.name()));
        data.insert("prompt".to_owned(), json!(self.prompt));
        data.insert("tables".to_owned(), json!(self.tables));
        if let Some(draft) = draft {
            data.insert("model".to_owned(), json!(draft.model));
            data.insert("attempts".to_owned(), json!(draft.attempts.len()));
            data.insert("usage".to_owned(), json!(draft.usage));
            data.insert(
                "valid".to_owned(),
                json!(matches!(draft.outcome, Outcome::Valid(_))),
            );
        } else {
            data.insert("model".to_owned(), json!(provider.model()));
        }
        data.insert("saved_revision".to_owned(), json!(revision));
        if let Some(error) = error {
            data.insert("error".to_owned(), json!(error));
        }
        let result = sqlx::query(
            "insert into audit_logs
                (id, workspace_id, application_id, actor, actor_id, action, object_type,
                 object_id, new_data, ip_address, correlation_id)
             values ($1, $2, $3, $4, $5, 'ai_draft', 'application', $6, $7, $8::inet, $9)",
        )
        .bind(rustapex_core::new_id())
        .bind(self.ws)
        .bind(self.application)
        .bind(&self.ctx.actor)
        .bind(self.ctx.actor_id)
        .bind(self.slug)
        .bind(Value::Object(data))
        .bind(&self.ctx.ip_address)
        .bind(&self.ctx.correlation_id)
        .execute(self.state.pool())
        .await;
        if let Err(e) = result {
            tracing::error!(error = %e, "writing the ai_draft audit row failed");
        }
    }
}

/// A record whose draft was saved as `revision`.
struct Saved<R>(R, i32);

impl Saved<Record<'_>> {
    async fn write(
        &self,
        provider: &dyn rustapex_ai::Provider,
        draft: Option<&rustapex_ai::Draft>,
        error: Option<&str>,
    ) {
        self.0
            .write_with(provider, draft, error, Some(self.1))
            .await;
    }
}
