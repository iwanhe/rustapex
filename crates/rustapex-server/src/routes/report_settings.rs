//! Saved settings of interactive reports, per user (E06-013, ADR-0030).
//!
//! ```text
//! GET    /api/v1/runtime/apps/{slug}/regions/{region}/settings   the viewer's saved settings
//! PUT    /api/v1/runtime/apps/{slug}/regions/{region}/settings   save them (validated by a run)
//! DELETE /api/v1/runtime/apps/{slug}/regions/{region}/settings   back to the region's defaults
//! ```
//!
//! Settings are the report's search, sort, column filters and shown columns, as the rows
//! endpoint takes them. They belong to one signed-in user, one application and one
//! `interactive_report` region (region ids are unique in an application). The viewer must be
//! allowed to see the region's page and the region, exactly as for its rows; a plain `report`
//! has no saved settings (404).
//!
//! A save is checked by running the report once with the settings, for this viewer, so only
//! columns, operators and values the report accepts are stored. Settings saved for an older
//! version of the application may no longer fit after a republish: they are still returned,
//! and the web app falls back to the defaults when the rows refuse them.
//!
//! Anonymous viewers of a public application have nothing saved (`settings: null`) and cannot
//! save. Changes need a session and its CSRF token like every state-changing request, and are
//! not audited: they change neither data nor the application, only how one user views it.

use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use rustapex_metadata::model::RegionType;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use super::runtime::{
    Identity, MAX_FILTERS, Viewer, load, report_region, report_request, run_report,
};
use crate::error::{ApiError, ApiResult};
use crate::metadata_cache::PublishedApp;
use crate::state::AppState;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(read, save, reset))
}

/// Longest search text, filter value and column name accepted in saved settings.
const MAX_TEXT: usize = 200;
const MAX_NAME: usize = 63;
/// Most sort entries and shown columns.
const MAX_SORT: usize = 10;
const MAX_COLUMNS: usize = 200;
/// Largest request body.
const MAX_BODY: usize = 32 * 1024;

/// One user's settings of one interactive report.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReportSettings {
    /// Search text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub q: Option<String>,
    /// Sort as the rows endpoint takes it: comma list, `-` for descending.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sort: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub filters: Vec<FilterSetting>,
    /// Shown columns; empty shows them all.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub columns: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FilterSetting {
    pub column: String,
    /// `eq`, `contains`, `gte` or `lte`.
    pub op: String,
    pub value: String,
}

impl ReportSettings {
    /// Checks the shape (lengths and counts); the report itself checks the names and values.
    fn check(&self) -> ApiResult<()> {
        let bad = |m: String| Err(ApiError::BadRequest(m));
        if self
            .q
            .as_deref()
            .is_some_and(|q| q.chars().count() > MAX_TEXT)
        {
            return bad(format!("`q` is longer than {MAX_TEXT} characters"));
        }
        if let Some(sort) = &self.sort
            && (sort.split(',').count() > MAX_SORT || sort.len() > MAX_SORT * (MAX_NAME + 1))
        {
            return bad(format!("`sort` names more than {MAX_SORT} columns"));
        }
        if self.filters.len() > MAX_FILTERS {
            return bad(format!("at most {MAX_FILTERS} filters are allowed"));
        }
        for f in &self.filters {
            if f.column.is_empty() || f.column.len() > MAX_NAME || f.column.contains(':') {
                return bad(format!("filter column `{}` is not valid", f.column));
            }
            if f.value.chars().count() > MAX_TEXT {
                return bad(format!(
                    "a filter value is longer than {MAX_TEXT} characters"
                ));
            }
        }
        if self.columns.len() > MAX_COLUMNS {
            return bad(format!("at most {MAX_COLUMNS} columns can be shown"));
        }
        if let Some(c) = self
            .columns
            .iter()
            .find(|c| c.is_empty() || c.len() > MAX_NAME || c.contains(','))
        {
            return bad(format!("column `{c}` is not valid"));
        }
        Ok(())
    }

    /// The settings as rows-endpoint parameters.
    fn params(&self) -> Vec<(String, String)> {
        let mut params = Vec::new();
        if let Some(q) = &self.q {
            params.push(("q".to_owned(), q.clone()));
        }
        if let Some(sort) = &self.sort {
            params.push(("sort".to_owned(), sort.clone()));
        }
        for f in &self.filters {
            params.push((
                "filter".to_owned(),
                format!("{}:{}:{}", f.column, f.op, f.value),
            ));
        }
        if !self.columns.is_empty() {
            params.push(("columns".to_owned(), self.columns.join(",")));
        }
        params
    }
}

/// The interactive report region the request names, for a viewer who may see it.
fn interactive<'a>(
    record: &'a PublishedApp,
    viewer: &Viewer,
    region_id: &str,
) -> ApiResult<(
    &'a rustapex_metadata::model::Page,
    &'a rustapex_metadata::model::Region,
)> {
    let (page, region) = report_region(record, viewer, region_id)?;
    if region.kind != RegionType::InteractiveReport {
        return Err(ApiError::NotFound(format!(
            "region `{region_id}` is not an interactive report"
        )));
    }
    Ok((page, region))
}

fn signed_in(viewer: &Viewer) -> ApiResult<&Identity> {
    viewer.identity.as_ref().ok_or_else(|| {
        ApiError::AuthenticationRequired("sign in to save report settings".to_owned())
    })
}

#[utoipa::path(
    get,
    path = "/apps/{slug}/regions/{region}/settings",
    tag = "runtime",
    operation_id = "runtime_read",
    summary = "The viewer's saved interactive report settings",
    responses((status = 200, description = "Settings", body = Object)),
    security((), ("session" = [])),
)]
async fn read(
    State(state): State<AppState>,
    Path((slug, region_id)): Path<(String, String)>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    let (record, viewer) = load(&state, &slug, &headers).await?;
    interactive(&record, &viewer, &region_id)?;
    let settings = match &viewer.identity {
        Some(id) => stored(state.pool(), id, &region_id).await?,
        None => None,
    };
    Ok(Json(json!({ "settings": settings })))
}

#[utoipa::path(
    put,
    path = "/apps/{slug}/regions/{region}/settings",
    tag = "runtime",
    operation_id = "runtime_save",
    summary = "Save the viewer's interactive report settings",
    request_body(content = Object, content_type = "application/json"),
    responses((status = 200, description = "Saved", body = Object)),
    security(("session" = [], "csrf" = [])),
)]
async fn save(
    State(state): State<AppState>,
    Path((slug, region_id)): Path<(String, String)>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult<Json<Value>> {
    if body.len() > MAX_BODY {
        return Err(ApiError::BadRequest(format!(
            "the settings are larger than {MAX_BODY} bytes"
        )));
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct SaveRequest {
        settings: ReportSettings,
    }
    let req: SaveRequest = serde_json::from_slice(&body)
        .map_err(|e| ApiError::BadRequest(format!("invalid report settings: {e}")))?;
    let (record, viewer) = load(&state, &slug, &headers).await?;
    let (page, region) = interactive(&record, &viewer, &region_id)?;
    let identity = signed_in(&viewer)?;
    let mut settings = req.settings;
    settings.q = settings
        .q
        .map(|q| q.trim().to_owned())
        .filter(|q| !q.is_empty());
    settings.sort = settings
        .sort
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());
    settings.check()?;
    // Run once for this viewer: unknown columns, operators and ill-typed values are refused
    // here, as the rows endpoint would refuse them.
    let mut request = report_request(&settings.params())?;
    request.page_size = Some(1);
    run_report(&state, &record, &viewer, page, region, request).await?;
    store(state.pool(), identity, &region_id, &settings).await?;
    Ok(Json(json!({ "settings": settings })))
}

#[utoipa::path(
    delete,
    path = "/apps/{slug}/regions/{region}/settings",
    tag = "runtime",
    operation_id = "runtime_reset",
    summary = "Reset the viewer's interactive report settings",
    responses((status = 204, description = "Reset")),
    security(("session" = [], "csrf" = [])),
)]
async fn reset(
    State(state): State<AppState>,
    Path((slug, region_id)): Path<(String, String)>,
    headers: HeaderMap,
) -> ApiResult<StatusCode> {
    let (record, viewer) = load(&state, &slug, &headers).await?;
    interactive(&record, &viewer, &region_id)?;
    let identity = signed_in(&viewer)?;
    sqlx::query(
        "delete from report_settings
          where user_id = $1 and application_id = $2 and region_id = $3",
    )
    .bind(identity.user_id)
    .bind(identity.application_id)
    .bind(&region_id)
    .execute(state.pool())
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn stored(pool: &PgPool, id: &Identity, region_id: &str) -> ApiResult<Option<Value>> {
    let row: Option<(sqlx::types::Json<Value>,)> = sqlx::query_as(
        "select settings from report_settings
          where user_id = $1 and application_id = $2 and region_id = $3",
    )
    .bind(id.user_id)
    .bind(id.application_id)
    .bind(region_id)
    .fetch_optional(pool)
    .await?;
    Ok(row.map(|(s,)| s.0))
}

async fn store(
    pool: &PgPool,
    id: &Identity,
    region_id: &str,
    settings: &ReportSettings,
) -> ApiResult<()> {
    let user: Uuid = id.user_id;
    sqlx::query(
        "insert into report_settings (user_id, application_id, region_id, settings)
         values ($1, $2, $3, $4)
         on conflict (user_id, application_id, region_id)
         do update set settings = excluded.settings, updated_at = now()",
    )
    .bind(user)
    .bind(id.application_id)
    .bind(region_id)
    .bind(sqlx::types::Json(settings))
    .execute(pool)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_become_rows_parameters() {
        let s = ReportSettings {
            q: Some("rack".into()),
            sort: Some("-amount".into()),
            filters: vec![FilterSetting {
                column: "note".into(),
                op: "contains".into(),
                value: "a:b".into(),
            }],
            columns: vec!["amount".into(), "note".into()],
        };
        let req = report_request(&s.params()).unwrap();
        assert_eq!(req.search.as_deref(), Some("rack"));
        assert_eq!(req.filters[0].value, "a:b");
        assert_eq!(req.columns, ["amount", "note"]);
        assert!(req.sort[0].descending);
    }

    #[test]
    fn oversized_settings_are_refused() {
        let long = "x".repeat(MAX_TEXT + 1);
        let cases = [
            ReportSettings {
                q: Some(long.clone()),
                ..Default::default()
            },
            ReportSettings {
                filters: vec![
                    FilterSetting {
                        column: "a".into(),
                        op: "eq".into(),
                        value: "1".into()
                    };
                    MAX_FILTERS + 1
                ],
                ..Default::default()
            },
            ReportSettings {
                filters: vec![FilterSetting {
                    column: "a:b".into(),
                    op: "eq".into(),
                    value: "1".into(),
                }],
                ..Default::default()
            },
            ReportSettings {
                columns: vec!["a,b".into()],
                ..Default::default()
            },
            ReportSettings {
                sort: Some(["a"; MAX_SORT + 1].join(",")),
                ..Default::default()
            },
        ];
        for case in cases {
            assert!(case.check().is_err(), "{case:?}");
        }
    }

    #[test]
    fn unknown_fields_are_refused() {
        assert!(serde_json::from_value::<ReportSettings>(json!({ "page_size": 1000 })).is_err());
    }
}
