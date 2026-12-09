//! Runtime API: serves *published* metadata to the runtime UI.
//!
//! ```text
//! GET /api/v1/runtime/apps/{slug}                 application shell (navigation, page index)
//! GET /api/v1/runtime/apps/{slug}/page?path=/x    one page definition
//! GET /api/v1/runtime/apps/{slug}/regions/{region}/rows
//!     ?page=1&page_size=25&sort=-request_date,amount&filter=department:eq:IT&total=true
//! ```
//!
//! `rows` serves report regions (read-only, E05-007). Sorting and filtering are limited to the
//! region's `source.columns`. Writes arrive with the submit pipeline (E04-011), behind sign-in
//! and CSRF protection.
//!
//! Drafts are never visible here (AC-07). Applications with `security.authentication: true`
//! (the default) need a signed-in session (E07-003); without one the answer is
//! `401 authentication_required`. Until roles arrive (E07-005), every object guarded by an
//! `authorization` block is removed server-side before the response is built, and opening a
//! guarded page directly answers 401 (anonymous) or 403 (signed in).

use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::routing::get;
use axum::{Json, Router};
use rustapex_metadata::ApplicationDefinition;
use rustapex_metadata::model::{Page, Region, RegionType};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use crate::store::{self, VersionRecord};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/apps/{slug}", get(app_shell))
        .route("/apps/{slug}/page", get(page))
        .route("/apps/{slug}/regions/{region}/rows", get(region_rows))
}

async fn app_shell(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    let (record, _) = load(&state, &slug, &headers).await?;
    let def = &record.definition;
    let pages: Vec<Value> = def
        .pages
        .iter()
        .filter(|p| p.authorization.is_none())
        .map(
            |p| json!({ "id": p.id, "name": p.name, "path": p.path, "page_number": p.page_number }),
        )
        .collect();
    Ok(Json(json!({
        "application": shell(def),
        "pages": pages,
        "revision": record.info.revision,
        "checksum": record.info.checksum,
    })))
}

#[derive(Debug, Deserialize)]
struct PageQuery {
    path: Option<String>,
}

async fn page(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    Query(q): Query<PageQuery>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    let (record, signed_in) = load(&state, &slug, &headers).await?;
    let def = &record.definition;
    let page = match q.path.as_deref() {
        None | Some("") => def.home_page(),
        Some(path) => def.page_by_path(path),
    }
    .ok_or_else(|| ApiError::NotFound("page not found".to_owned()))?;
    if page.authorization.is_some() {
        return Err(role_required(signed_in, "page"));
    }
    Ok(Json(json!({
        "application": shell(def),
        "page": public_page(page),
        "revision": record.info.revision,
        "checksum": record.info.checksum,
    })))
}

/// Paged rows of a report region. Query: `page`, `page_size`, `sort` (comma list, `-` for
/// descending), repeated `filter=column:op:value` (`op`: eq, contains, gte, lte), `total`.
async fn region_rows(
    State(state): State<AppState>,
    Path((slug, region_id)): Path<(String, String)>,
    Query(params): Query<Vec<(String, String)>>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    let (record, signed_in) = load(&state, &slug, &headers).await?;
    let def = &record.definition;
    let (page, region) = def
        .pages
        .iter()
        .find_map(|p| p.all_regions().find(|r| r.id == region_id).map(|r| (p, r)))
        .ok_or_else(|| ApiError::NotFound(format!("region `{region_id}` not found")))?;
    if page.authorization.is_some() || region.authorization.is_some() {
        return Err(role_required(signed_in, "region"));
    }
    if !matches!(
        region.kind,
        RegionType::Report | RegionType::InteractiveReport
    ) {
        return Err(ApiError::NotFound(format!(
            "region `{region_id}` is not a report"
        )));
    }
    let source = region
        .source
        .as_ref()
        .ok_or_else(|| ApiError::NotFound(format!("region `{region_id}` has no source")))?;
    let ds = def.datasources.get(&source.datasource).ok_or_else(|| {
        ApiError::NotFound(format!("datasource `{}` not found", source.datasource))
    })?;

    let request = report_request(&params)?;
    let table = state
        .datasources()
        .describe(ds, source.schema.as_deref(), &source.table)
        .await
        .map_err(|e| {
            tracing::warn!(%slug, region = %region_id, error = %e, "report catalogue lookup failed");
            ApiError::DatasourceUnavailable("the datasource is unavailable".to_owned())
        })?;
    let adapter = state.datasources().adapter(ds)?;
    let report = rustapex_data::ReportAccess::new(adapter.dialect(), source, &table)?;
    let result = report.fetch(adapter.as_ref(), &request).await?;
    let rows: Vec<Vec<Value>> = result
        .rows
        .iter()
        .map(|row| row.iter().map(rustapex_db::Value::to_json).collect())
        .collect();
    Ok(Json(json!({
        "columns": result.columns,
        "rows": rows,
        "page": result.page,
        "page_size": result.page_size,
        "has_more": result.has_more,
        "total": result.total,
        "revision": record.info.revision,
    })))
}

fn report_request(params: &[(String, String)]) -> ApiResult<rustapex_data::ReportRequest> {
    use rustapex_data::{Filter, FilterOp, ReportRequest, SortSpec};
    let bad = |m: String| ApiError::BadRequest(m);
    let mut req = ReportRequest::default();
    for (key, value) in params {
        match key.as_str() {
            "page" => {
                req.page = value
                    .parse()
                    .map_err(|_| bad("`page` must be a positive integer".into()))?
            }
            "page_size" => {
                req.page_size = Some(
                    value
                        .parse()
                        .map_err(|_| bad("`page_size` must be a positive integer".into()))?,
                );
            }
            "total" => req.include_total = matches!(value.as_str(), "true" | "1"),
            "sort" => {
                for part in value.split(',').map(str::trim).filter(|p| !p.is_empty()) {
                    let (column, descending) = match part.strip_prefix('-') {
                        Some(c) => (c, true),
                        None => (part, false),
                    };
                    req.sort.push(SortSpec {
                        column: column.to_owned(),
                        descending,
                    });
                }
            }
            "filter" => {
                let mut it = value.splitn(3, ':');
                let (Some(column), Some(op), Some(v)) = (it.next(), it.next(), it.next()) else {
                    return Err(bad("`filter` must be `column:op:value`".into()));
                };
                let op = match op {
                    "eq" => FilterOp::Eq,
                    "contains" => FilterOp::Contains,
                    "gte" => FilterOp::Gte,
                    "lte" => FilterOp::Lte,
                    other => return Err(bad(format!("unknown filter operator `{other}`"))),
                };
                req.filters.push(Filter {
                    column: column.to_owned(),
                    op,
                    value: v.to_owned(),
                });
            }
            other => return Err(bad(format!("unknown parameter `{other}`"))),
        }
    }
    Ok(req)
}

/// 401 for anonymous callers (sign in first), 403 for signed-in ones (no role yet).
fn role_required(signed_in: bool, what: &str) -> ApiError {
    if signed_in {
        ApiError::Forbidden(format!("this {what} requires an authorized role"))
    } else {
        ApiError::AuthenticationRequired(format!(
            "this {what} requires a signed-in user with an authorized role"
        ))
    }
}

/// The published version, plus whether the caller is signed in.
async fn load(
    state: &AppState,
    slug: &str,
    headers: &HeaderMap,
) -> ApiResult<(VersionRecord, bool)> {
    let ws = store::default_workspace(state.pool()).await?;
    let record = store::published_definition(state.pool(), ws, slug)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application `{slug}` is not published")))?;
    let requires_auth = record
        .definition
        .application
        .security
        .as_ref()
        .and_then(|s| s.authentication)
        .unwrap_or(true);
    let signed_in = super::auth::signed_in(state, headers).await?.is_some();
    if requires_auth && !signed_in {
        return Err(ApiError::AuthenticationRequired(format!(
            "sign in to open application `{slug}`"
        )));
    }
    Ok((record, signed_in))
}

/// Application-level data the runtime shell needs. Navigation entries pointing at
/// role-protected pages are dropped.
fn shell(def: &ApplicationDefinition) -> Value {
    let app = &def.application;
    let navigation = app.navigation.as_ref().map(|nav| {
        let items: Vec<Value> = nav
            .items
            .iter()
            .filter_map(|item| {
                let page = def.page(&item.page)?;
                page.authorization
                    .is_none()
                    .then(|| json!({ "label": item.label, "page": item.page, "path": page.path, "icon": item.icon }))
            })
            .collect();
        json!({ "type": nav.kind, "items": items })
    });
    json!({
        "id": app.id,
        "name": app.name,
        "slug": app.slug,
        "version": app.version,
        "description": app.description,
        "settings": app.settings,
        "navigation": navigation,
        "home_path": def.home_page().map(|p| p.path.clone()),
    })
}

/// Removes every region, item and button that carries an `authorization` block,
/// because the current request is anonymous. The UI never sees what it may not render.
fn public_page(page: &Page) -> Page {
    let mut page = page.clone();
    page.regions = strip_regions(std::mem::take(&mut page.regions));
    page
}

fn strip_regions(regions: Vec<Region>) -> Vec<Region> {
    regions
        .into_iter()
        .filter(|r| r.authorization.is_none())
        .map(|mut r| {
            r.items.retain(|i| i.authorization.is_none());
            r.buttons.retain(|b| b.authorization.is_none());
            r.regions = strip_regions(std::mem::take(&mut r.regions));
            r
        })
        .collect()
}
