//! Runtime API: serves *published* metadata to the runtime UI.
//!
//! ```text
//! GET /api/v1/runtime/apps/{slug}                 application shell (navigation, page index)
//! GET /api/v1/runtime/apps/{slug}/page?path=/x    one page definition
//! GET /api/v1/runtime/apps/{slug}/access?path=/x         may the viewer open the page? (204)
//! GET /api/v1/runtime/apps/{slug}/regions/{region}/rows
//!     ?page=1&page_size=25&sort=-request_date,amount&filter=department:eq:IT&q=text&total=true
//!     [&columns=request_number,amount]
//! GET|PUT|DELETE /api/v1/runtime/apps/{slug}/regions/{region}/settings   (see `report_settings`)
//! GET /api/v1/runtime/apps/{slug}/page/lov?path=/x&item=P1_DEPT[&search=..][&limit=50] (see `form`)
//! GET  /api/v1/runtime/apps/{slug}/page/state?path=/x[&key=42]   (see `form`)
//! POST /api/v1/runtime/apps/{slug}/page/submit                   (see `form`)
//! GET  /api/v1/runtime/apps/{slug}/inbox, POST …/tasks/{task}/decision,
//!      POST …/workflows/{workflow}/submit                         (see `workflow`)
//! ```
//!
//! `access` is the cheap check the web app runs before it starts streaming a page, so unknown
//! applications and pages answer a real 404 and protected ones 401/403 (E04-009).
//!
//! `rows` serves report regions (read-only, E05-007, E06-009). Sorting, filtering and the
//! simple search (`q`, any returned column contains the text) are limited to the region's
//! `source.columns`, or for a query source (#123) to the columns the query returns. A query
//! source's bind variables take the page's item values as the server holds them for the viewer
//! (page state over defaults) and `:APP_USER` the signed-in user: never request parameters. A region with a `row_link` also gets each row's primary key (`keys`). Writes go through the page submit pipeline in `form` (E04-011,
//! ADR-0013), behind sign-in and CSRF protection.
//!
//! Drafts are never visible here (AC-07). Applications with `security.authentication: true`
//! (the default) need a signed-in session (E07-003); without one the answer is
//! `401 authentication_required`.
//!
//! Authorization (E07-006) uses one function, [`crate::authz::allows`], with the viewer's
//! application roles read fresh for every request. Pages, regions, items and buttons the
//! viewer may not use are removed server-side before the response is built (the UI never sees
//! them). Opening a forbidden page or the data endpoint of a forbidden region directly answers
//! `401 authentication_required` to anonymous viewers (signing in may help) and
//! `403 forbidden` to signed-in ones; both are audited as `access_denied`. Objects that do not
//! exist answer 404. Role names in metadata are not secret, so 403 is not disguised as 404.

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use rustapex_metadata::ApplicationDefinition;
use rustapex_metadata::model::{Authorization, Page, Region, RegionType};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::authz::allows;
use crate::error::{ApiError, ApiResult};
use crate::metadata_cache::PublishedApp;
use crate::state::AppState;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(app_shell))
        .routes(routes!(access))
        .routes(routes!(page))
        .routes(routes!(region_rows))
        .merge(super::report_settings::router())
        .merge(super::form::router())
        .merge(super::grid::router())
        .merge(super::files::router())
        .merge(super::lov::router())
        .merge(super::workflow::router())
}

#[utoipa::path(
    get,
    path = "/apps/{slug}",
    tag = "runtime",
    operation_id = "runtime_app_shell",
    summary = "Application shell: navigation and page index of the published version",
    responses((status = 200, description = "Shell", body = Object)),
    security((), ("session" = [])),
)]
async fn app_shell(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    let (record, viewer) = load(&state, &slug, &headers).await?;
    let def = &record.definition;
    let pages: Vec<Value> = def
        .pages
        .iter()
        .filter(|p| viewer.may(p.authorization.as_ref()))
        .map(
            |p| json!({ "id": p.id, "name": p.name, "path": p.path, "page_number": p.page_number }),
        )
        .collect();
    Ok(Json(json!({
        "application": shell(def, &viewer),
        "pages": pages,
        "revision": record.info.revision,
        "checksum": record.info.checksum,
    })))
}

#[derive(Debug, Deserialize)]
struct PageQuery {
    path: Option<String>,
}

#[utoipa::path(
    get,
    path = "/apps/{slug}/page",
    tag = "runtime",
    operation_id = "runtime_page",
    summary = "One page definition, reduced to what the viewer may use",
    params(("path" = Option<String>, Query, description = "Page path")),
    responses((status = 200, description = "Page", body = Object)),
    security((), ("session" = [])),
)]
async fn page(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    Query(q): Query<PageQuery>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    let (record, viewer) = load(&state, &slug, &headers).await?;
    let def = &record.definition;
    let page = open_page(def, q.path.as_deref(), &viewer)?;
    Ok(Json(json!({
        "application": shell(def, &viewer),
        "page": visible_page(page, &viewer),
        "revision": record.info.revision,
        "checksum": record.info.checksum,
    })))
}

/// `204 No Content` when the viewer may open the page at `path` (the home page when empty);
/// otherwise the same 401/403/404 answer as `GET …/page`.
#[utoipa::path(
    get,
    path = "/apps/{slug}/access",
    tag = "runtime",
    operation_id = "runtime_access",
    summary = "May the viewer open the page?",
    params(("path" = Option<String>, Query, description = "Page path")),
    responses((status = 204, description = "Allowed")),
    security((), ("session" = [])),
)]
async fn access(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    Query(q): Query<PageQuery>,
    headers: HeaderMap,
) -> ApiResult<StatusCode> {
    let (record, viewer) = load(&state, &slug, &headers).await?;
    let def = &record.definition;
    // The workflow inbox (E09-003) is a runtime screen, not a page: signed-in viewers only.
    if q.path.as_deref() == Some(rustapex_metadata::INBOX_PATH) && !def.workflows.is_empty() {
        if !viewer.signed_in {
            return Err(viewer.denied("inbox"));
        }
        return Ok(StatusCode::NO_CONTENT);
    }
    open_page(def, q.path.as_deref(), &viewer)?;
    Ok(StatusCode::NO_CONTENT)
}

/// Paged rows of a report, chart, KPI or cards region. Query: `page`, `page_size`, `sort` (comma
/// list, `-` for descending), repeated `filter=column:op:value` (`op`: eq, contains, gte, lte),
/// `q` (search), `columns` (comma list of the columns to return, E06-013), `total`. A chart reads
/// its first `max_points` rows and a KPI its first row, in the source's order (schema 1.6).
#[utoipa::path(
    get,
    path = "/apps/{slug}/regions/{region}/rows",
    tag = "runtime",
    operation_id = "runtime_region_rows",
    summary = "Rows of a report, chart, KPI or cards region (paged, sorted, filtered)",
    params(("page" = Option<String>, Query, description = "Page number"), ("page_size" = Option<String>, Query, description = "Rows per page"), ("sort" = Option<String>, Query, description = "Columns, `-` for descending"), ("filter" = Option<String>, Query, description = "column:operator:value"), ("q" = Option<String>, Query, description = "Search text"), ("total" = Option<String>, Query, description = "Count all rows"), ("columns" = Option<String>, Query, description = "Columns to return")),
    responses((status = 200, description = "Rows", body = Object)),
    security((), ("session" = [])),
)]
async fn region_rows(
    State(state): State<AppState>,
    Path((slug, region_id)): Path<(String, String)>,
    Query(params): Query<Vec<(String, String)>>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    let (record, viewer) = load(&state, &slug, &headers).await?;
    let (page, region) = report_region(&record, &viewer, &region_id)?;
    let request = display_request(region, report_request(&params)?);
    let result = run_report(&state, &record, &viewer, page, region, request).await?;
    let rows: Vec<Vec<Value>> = result
        .rows
        .iter()
        .map(|row| row.iter().map(rustapex_db::Value::to_json).collect())
        .collect();
    Ok(Json(json!({
        "columns": result.columns,
        "available": result.available,
        "rows": rows,
        "page": result.page,
        "page_size": result.page_size,
        "has_more": result.has_more,
        "total": result.total,
        "keys": result.keys,
        "revision": record.info.revision,
    })))
}

/// Charts and KPIs draw a fixed slice of their source (schema 1.6, E06-011): the first page of
/// `max_points` rows (one for a KPI) in the source's own order, with no viewer filters.
pub(super) fn display_request(
    region: &Region,
    mut request: rustapex_data::ReportRequest,
) -> rustapex_data::ReportRequest {
    let size = match (region.kind, &region.chart) {
        (RegionType::Chart, Some(chart)) => chart.point_limit(),
        (RegionType::Kpi, _) => 1,
        _ => return request,
    };
    request.page = 1;
    request.page_size = Some(size);
    request.filters.clear();
    request.search = None;
    request.sort.clear();
    request.include_total = false;
    request
}

/// The report region `region_id` and its page, if the viewer may see both.
pub(super) fn report_region<'a>(
    record: &'a PublishedApp,
    viewer: &Viewer,
    region_id: &str,
) -> ApiResult<(&'a Page, &'a Region)> {
    let def = &record.definition;
    let (page, region) = def
        .pages
        .iter()
        .find_map(|p| p.all_regions().find(|r| r.id == region_id).map(|r| (p, r)))
        .ok_or_else(|| ApiError::NotFound(format!("region `{region_id}` not found")))?;
    if !viewer.may(page.authorization.as_ref()) || !region_visible(page, region_id, viewer) {
        return Err(viewer.denied("region"));
    }
    // Reports, charts, KPIs and cards read rows the same way (schema 1.6, ADR-0038).
    if !region.kind.reads_rows() {
        return Err(ApiError::NotFound(format!(
            "region `{region_id}` is not a report"
        )));
    }
    Ok((page, region))
}

/// Runs a report region's request for the viewer: the region's source, the viewer's rows
/// (E07-012) and, for a query source, its binds from the page state (ADR-0022).
pub(super) async fn run_report(
    state: &AppState,
    record: &PublishedApp,
    viewer: &Viewer,
    page: &Page,
    region: &Region,
    mut request: rustapex_data::ReportRequest,
) -> ApiResult<rustapex_data::ReportPage> {
    let def = &record.definition;
    request.include_keys = region.row_link.is_some();
    let result = if let Some(source) = region.query_source() {
        // Query source (#123): parameters from the page's values as the server holds them
        // for this viewer, never from the request (ADR-0022).
        let planned = crate::queries::plan(
            state.datasources(),
            def,
            page,
            &source.datasource,
            &source.query,
            &viewer.row_rules(def, &source.datasource),
        )
        .await?;
        let values = super::form::page_values(state, viewer, record, page).await?;
        let user = viewer.identity.as_ref().map(|i| i.username.as_str());
        let bound = planned.bind(&values, user)?;
        let report = rustapex_data::ReportAccess::for_query(
            planned.db.dialect(),
            source,
            &planned.rendered.sql,
            planned.rendered.params.len(),
            &planned.described.columns,
        )?;
        report
            .fetch_with(planned.db.as_ref(), &request, bound)
            .await?
    } else {
        let source = region
            .table_source()
            .ok_or_else(|| ApiError::NotFound(format!("region `{}` has no source", region.id)))?;
        let ds = def.datasources.get(&source.datasource).ok_or_else(|| {
            ApiError::NotFound(format!("datasource `{}` not found", source.datasource))
        })?;
        let table = state
            .datasources()
            .describe(ds, source.schema.as_deref(), &source.table)
            .await
            .map_err(|e| {
                tracing::warn!(region = %region.id, error = %e, "report catalogue lookup failed");
                ApiError::DatasourceUnavailable("the datasource is unavailable".to_owned())
            })?;
        let adapter = state.datasources().adapter(ds)?;
        let report = rustapex_data::ReportAccess::new(
            adapter.dialect(),
            source,
            &table,
            &viewer.row_rules(def, &source.datasource),
        )?;
        report.fetch(adapter.as_ref(), &request).await?
    };
    Ok(result)
}

/// Most filters one report request may carry.
pub(super) const MAX_FILTERS: usize = 20;

pub(super) fn report_request(
    params: &[(String, String)],
) -> ApiResult<rustapex_data::ReportRequest> {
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
            "q" => req.search = Some(value.clone()),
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
                if req.filters.len() == MAX_FILTERS {
                    return Err(bad(format!("at most {MAX_FILTERS} filters are allowed")));
                }
                req.filters.push(Filter {
                    column: column.to_owned(),
                    op,
                    value: v.to_owned(),
                });
            }
            "columns" => {
                for part in value.split(',').map(str::trim).filter(|p| !p.is_empty()) {
                    req.columns.push(part.to_owned());
                }
            }
            other => return Err(bad(format!("unknown parameter `{other}`"))),
        }
    }
    Ok(req)
}

/// The page at `path` (the home page when empty), if the viewer may open it.
pub(super) fn open_page<'a>(
    def: &'a ApplicationDefinition,
    path: Option<&str>,
    viewer: &Viewer,
) -> ApiResult<&'a Page> {
    let page = match path {
        None | Some("") => def.home_page(),
        Some(path) => def.page_by_path(path),
    }
    .ok_or_else(|| ApiError::NotFound("page not found".to_owned()))?;
    if !viewer.may(page.authorization.as_ref()) {
        return Err(viewer.denied("page"));
    }
    Ok(page)
}

/// Who is looking at the application: signed in or not, and their roles in it.
#[derive(Debug, Default)]
pub(super) struct Viewer {
    pub signed_in: bool,
    pub roles: HashSet<String>,
    /// Their attributes in the application (E07-012); read only when it has row policies.
    pub attributes: BTreeMap<String, Vec<String>>,
    /// Set for signed-in viewers.
    pub identity: Option<Identity>,
}

/// The signed-in user, their session and the application, for state and audit.
#[derive(Debug, Clone)]
pub(super) struct Identity {
    pub user_id: uuid::Uuid,
    pub username: String,
    pub session_id: uuid::Uuid,
    pub workspace_id: uuid::Uuid,
    pub application_id: uuid::Uuid,
}

impl Viewer {
    /// The rows of `datasource`'s tables this viewer may read and write (E07-012).
    pub(super) fn row_rules(
        &self,
        def: &ApplicationDefinition,
        datasource: &str,
    ) -> Vec<rustapex_data::RowRule> {
        crate::row_access::rules(
            def,
            datasource,
            &self.roles,
            &self.attributes,
            self.identity.as_ref().map(|i| i.username.as_str()),
        )
    }

    pub(super) fn may(&self, authorization: Option<&Authorization>) -> bool {
        allows(&self.roles, authorization)
    }

    /// 401 for anonymous viewers (signing in may help), 403 for signed-in ones.
    pub(super) fn denied(&self, what: &str) -> ApiError {
        if self.signed_in {
            ApiError::Forbidden(format!("you do not have a role that allows this {what}"))
        } else {
            ApiError::AuthenticationRequired(format!(
                "this {what} requires a signed-in user with an authorized role"
            ))
        }
    }
}

/// The published version (from the metadata cache, E04-010) and the viewer (with their roles
/// in this application).
pub(super) async fn load(
    state: &AppState,
    slug: &str,
    headers: &HeaderMap,
) -> ApiResult<(Arc<PublishedApp>, Viewer)> {
    let app = state
        .metadata_cache()
        .published(state.pool(), slug)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application `{slug}` is not published")))?;
    let requires_auth = app
        .record
        .definition
        .application
        .security
        .as_ref()
        .and_then(|s| s.authentication)
        .unwrap_or(true);
    let signed_in = super::auth::signed_in(state, headers).await?;
    let Some((user, session, _)) = signed_in else {
        if requires_auth {
            return Err(ApiError::AuthenticationRequired(format!(
                "sign in to open application `{slug}`"
            )));
        }
        return Ok((app, Viewer::default()));
    };
    let roles = state
        .roles()
        .application_roles(user.id, app.application_id)
        .await
        .map_err(super::auth::auth_error)?;
    let attributes = if app.record.definition.row_policies.is_empty() {
        BTreeMap::new()
    } else {
        state
            .attributes()
            .of_user(user.id, app.application_id)
            .await
            .map_err(super::auth::auth_error)?
    };
    let identity = Identity {
        user_id: user.id,
        username: user.username,
        session_id: session.id,
        workspace_id: app.workspace_id,
        application_id: app.application_id,
    };
    Ok((
        app,
        Viewer {
            signed_in: true,
            roles,
            attributes,
            identity: Some(identity),
        },
    ))
}

/// Application-level data the runtime shell needs. Navigation entries pointing at pages the
/// viewer may not open are dropped.
fn shell(def: &ApplicationDefinition, viewer: &Viewer) -> Value {
    let app = &def.application;
    let navigation = app.navigation.as_ref().map(|nav| {
        let items: Vec<Value> = nav
            .items
            .iter()
            .filter_map(|item| {
                let page = def.page(&item.page)?;
                viewer
                    .may(page.authorization.as_ref())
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
        // The chosen theme's tokens (schema 1.6, E12-002); null for the built-in look.
        "theme": def.theme(),
        "navigation": navigation,
        "home_path": def.home_page().map(|p| p.path.clone()),
        // The workflow inbox (E09-003) for signed-in viewers of applications with workflows.
        "inbox_path": (viewer.signed_in && !def.workflows.is_empty())
            .then_some(rustapex_metadata::INBOX_PATH),
    })
}

/// The page as this viewer may see it: every region, item and button they are not authorized
/// for is removed (with everything nested inside a removed region).
fn visible_page(page: &Page, viewer: &Viewer) -> Page {
    let mut page = page.clone();
    page.regions = visible_regions(std::mem::take(&mut page.regions), viewer);
    page
}

fn visible_regions(regions: Vec<Region>, viewer: &Viewer) -> Vec<Region> {
    regions
        .into_iter()
        .filter(|r| viewer.may(r.authorization.as_ref()))
        .map(|mut r| {
            r.items.retain(|i| viewer.may(i.authorization.as_ref()));
            r.buttons.retain(|b| viewer.may(b.authorization.as_ref()));
            r.regions = visible_regions(std::mem::take(&mut r.regions), viewer);
            r
        })
        .collect()
}

/// Whether region `id` and every region enclosing it are allowed for the viewer.
pub(super) fn region_visible(page: &Page, id: &str, viewer: &Viewer) -> bool {
    fn walk(regions: &[Region], id: &str, viewer: &Viewer) -> Option<bool> {
        regions.iter().find_map(|r| {
            let allowed = viewer.may(r.authorization.as_ref());
            if r.id == id {
                Some(allowed)
            } else {
                walk(&r.regions, id, viewer).map(|inner| allowed && inner)
            }
        })
    }
    walk(&page.regions, id, viewer).unwrap_or(false)
}
