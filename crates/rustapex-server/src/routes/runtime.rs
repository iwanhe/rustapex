//! Runtime API: serves *published* metadata to the runtime UI.
//!
//! ```text
//! GET /api/v1/runtime/apps/{slug}                 application shell (navigation, page index)
//! GET /api/v1/runtime/apps/{slug}/page?path=/x    one page definition
//! ```
//!
//! Drafts are never visible here (AC-07). Until sign-in exists (E07), only applications
//! that declare `security.authentication: false` are served, and every object guarded by an
//! `authorization` block is removed server-side before the response is built.

use axum::extract::{Path, Query, State};
use axum::routing::get;
use axum::{Json, Router};
use rustapex_metadata::ApplicationDefinition;
use rustapex_metadata::model::{Page, Region};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use crate::store::{self, VersionRecord};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/apps/{slug}", get(app_shell))
        .route("/apps/{slug}/page", get(page))
}

async fn app_shell(
    State(state): State<AppState>,
    Path(slug): Path<String>,
) -> ApiResult<Json<Value>> {
    let record = load(&state, &slug).await?;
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
) -> ApiResult<Json<Value>> {
    let record = load(&state, &slug).await?;
    let def = &record.definition;
    let page = match q.path.as_deref() {
        None | Some("") => def.home_page(),
        Some(path) => def.page_by_path(path),
    }
    .ok_or_else(|| ApiError::NotFound("page not found".to_owned()))?;
    if page.authorization.is_some() {
        return Err(ApiError::AuthenticationRequired(
            "this page requires a signed-in user with an authorized role".to_owned(),
        ));
    }
    Ok(Json(json!({
        "application": shell(def),
        "page": public_page(page),
        "revision": record.info.revision,
        "checksum": record.info.checksum,
    })))
}

async fn load(state: &AppState, slug: &str) -> ApiResult<VersionRecord> {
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
    if requires_auth {
        return Err(ApiError::AuthenticationRequired(format!(
            "application `{slug}` requires authentication, which is not available until the security milestone (E07)"
        )));
    }
    Ok(record)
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
