//! The audit trail, read-only (E07-013).
//!
//! ```text
//! GET /api/v1/audit?application=&actor=&action=&object_type=&from=&to=&before=&limit=
//!     newest first; `next_before` continues the list
//! GET /api/v1/audit/export?application=&actor=&action=&object_type=&from=&to=
//!     the same rows as CSV, at most 10,000, newest first
//! ```
//!
//! Behind [`crate::authz::require_platform`] and the `audit:read` permission (ADMIN, AUDITOR).
//! `from` and `to` take a date (`2026-12-29`, a whole UTC day, `to` included) or an RFC 3339
//! time (`to` excluded). Exports are themselves audited (`audit_exported`). CSV cells that a
//! spreadsheet would run as a formula are prefixed with `'`.

use axum::extract::{Query, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, header};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json, middleware};
use rustapex_auth::Permission;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::Row;
use time::format_description::well_known::Rfc3339;
use time::{Date, Duration, OffsetDateTime, Time};
use uuid::Uuid;

use crate::authz::Caller;
use crate::error::{ApiError, ApiResult};
use crate::security::RequestContext;
use crate::security::audit::{SecurityEvent, record};
use crate::state::AppState;
use crate::store;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

/// Most rows one page returns.
const MAX_PAGE: i64 = 200;
/// Most rows one export returns; narrow the filters for more.
pub const MAX_EXPORT_ROWS: i64 = 10_000;

pub fn router(state: AppState) -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(list))
        .routes(routes!(export))
        .route_layer(middleware::from_fn_with_state(
            state,
            crate::authz::require_platform,
        ))
}

/// The filters both endpoints take.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Filters {
    application: Option<String>,
    actor: Option<String>,
    action: Option<String>,
    object_type: Option<String>,
    from: Option<String>,
    to: Option<String>,
    #[serde(default)]
    before: Option<String>,
    #[serde(default)]
    limit: Option<i64>,
}

/// Filters after validation, ready to bind.
#[derive(Debug, Default)]
struct Resolved {
    application_id: Option<Uuid>,
    actor: Option<String>,
    action: Option<String>,
    object_type: Option<String>,
    from: Option<OffsetDateTime>,
    to: Option<OffsetDateTime>,
    before: Option<Uuid>,
}

/// One audit row as the viewer shows it.
#[derive(Debug, Serialize)]
pub struct AuditEntry {
    pub id: Uuid,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    /// Application slug; `null` for platform and security events.
    pub application: Option<String>,
    pub actor: String,
    pub actor_id: Option<Uuid>,
    pub action: String,
    pub object_type: String,
    pub object_id: Option<String>,
    pub old_data: Option<Value>,
    pub new_data: Option<Value>,
    pub ip_address: Option<String>,
    pub correlation_id: Option<String>,
}

fn text(v: Option<&String>) -> Option<String> {
    v.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty())
}

/// A date is a whole UTC day (`end` moves to the next midnight); anything else is RFC 3339.
fn bound(name: &str, value: Option<&String>, end: bool) -> ApiResult<Option<OffsetDateTime>> {
    let Some(value) = text(value) else {
        return Ok(None);
    };
    let fmt = time::macros::format_description!("[year]-[month]-[day]");
    if let Ok(day) = Date::parse(&value, &fmt) {
        let midnight = day.with_time(Time::MIDNIGHT).assume_utc();
        return Ok(Some(if end {
            midnight + Duration::days(1)
        } else {
            midnight
        }));
    }
    OffsetDateTime::parse(&value, &Rfc3339)
        .map(Some)
        .map_err(|_| {
            ApiError::BadRequest(format!(
                "`{name}` must be a date (2026-12-29) or an RFC 3339 time"
            ))
        })
}

async fn resolve(state: &AppState, f: &Filters) -> ApiResult<Resolved> {
    let application_id = match text(f.application.as_ref()) {
        None => None,
        Some(slug) => {
            let ws = store::default_workspace(state.pool()).await?;
            Some(store::application_id(state.pool(), ws, &slug).await?)
        }
    };
    let from = bound("from", f.from.as_ref(), false)?;
    let to = bound("to", f.to.as_ref(), true)?;
    if let (Some(a), Some(b)) = (from, to)
        && a >= b
    {
        return Err(ApiError::BadRequest(
            "`from` must be before `to`".to_owned(),
        ));
    }
    let before = match text(f.before.as_ref()) {
        None => None,
        Some(b) => Some(
            Uuid::parse_str(&b)
                .map_err(|_| ApiError::BadRequest("`before` must be an entry id".to_owned()))?,
        ),
    };
    Ok(Resolved {
        application_id,
        actor: text(f.actor.as_ref()),
        action: text(f.action.as_ref()),
        object_type: text(f.object_type.as_ref()),
        from,
        to,
        before,
    })
}

async fn query(state: &AppState, r: &Resolved, limit: i64) -> ApiResult<Vec<AuditEntry>> {
    let rows = sqlx::query(
        "select l.id, l.created_at, a.slug as application, l.actor, l.actor_id, l.action,
                l.object_type, l.object_id, l.old_data, l.new_data,
                host(l.ip_address) as ip_address, l.correlation_id
           from audit_logs l
           left join applications a on a.id = l.application_id
          where ($1::uuid is null or l.application_id = $1)
            and ($2::text is null or l.actor = $2)
            and ($3::text is null or l.action = $3)
            and ($4::text is null or l.object_type = $4)
            and ($5::timestamptz is null or l.created_at >= $5)
            and ($6::timestamptz is null or l.created_at < $6)
            and ($7::uuid is null
                 or (l.created_at, l.id) < (select c.created_at, c.id
                                               from audit_logs c where c.id = $7))
          order by l.created_at desc, l.id desc
          limit $8",
    )
    .bind(r.application_id)
    .bind(&r.actor)
    .bind(&r.action)
    .bind(&r.object_type)
    .bind(r.from)
    .bind(r.to)
    .bind(r.before)
    .bind(limit)
    .fetch_all(state.pool())
    .await?;
    rows.iter()
        .map(|row| {
            Ok(AuditEntry {
                id: row.try_get("id")?,
                created_at: row.try_get("created_at")?,
                application: row.try_get("application")?,
                actor: row.try_get("actor")?,
                actor_id: row.try_get("actor_id")?,
                action: row.try_get("action")?,
                object_type: row.try_get("object_type")?,
                object_id: row.try_get("object_id")?,
                old_data: row.try_get("old_data")?,
                new_data: row.try_get("new_data")?,
                ip_address: row.try_get("ip_address")?,
                correlation_id: row.try_get("correlation_id")?,
            })
        })
        .collect::<Result<_, sqlx::Error>>()
        .map_err(Into::into)
}

#[utoipa::path(
    get,
    path = "/",
    tag = "audit",
    operation_id = "audit_list",
    summary = "Audit log entries",
    description = "Needs `apps:read`, `audit:read` (personal API token scopes, or the signed-in user’s platform roles).",
    params(("application" = Option<String>, Query, description = "Application slug"), ("actor" = Option<String>, Query, description = "Username"), ("action" = Option<String>, Query, description = "Action"), ("object_type" = Option<String>, Query, description = "Object type"), ("from" = Option<String>, Query, description = "From (date or RFC 3339)"), ("to" = Option<String>, Query, description = "Until (date or RFC 3339)"), ("before" = Option<String>, Query, description = "Entries before this cursor"), ("limit" = Option<String>, Query, description = "Most rows to return")),
    responses((status = 200, description = "Entries", body = Object)),
    security(("api_token" = ["apps:read", "audit:read"]), ("session" = [])),
)]
async fn list(
    State(state): State<AppState>,
    Caller(caller): Caller,
    Query(f): Query<Filters>,
) -> ApiResult<Json<Value>> {
    caller.require(Permission::AuditRead)?;
    let limit = f.limit.unwrap_or(50).clamp(1, MAX_PAGE);
    let r = resolve(&state, &f).await?;
    let mut entries = query(&state, &r, limit + 1).await?;
    let more = entries.len() as i64 > limit;
    entries.truncate(limit as usize);
    let next_before = if more {
        entries.last().map(|e| e.id)
    } else {
        None
    };
    Ok(Json(
        json!({ "entries": entries, "next_before": next_before }),
    ))
}

/// A CSV cell: quoted when needed, and prefixed with `'` when a spreadsheet would read it as
/// a formula (`=`, `+`, `-`, `@`, tab or carriage return first).
#[must_use]
pub fn csv_cell(value: &str) -> String {
    let guarded = if value.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        format!("'{value}")
    } else {
        value.to_owned()
    };
    if guarded.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", guarded.replace('"', "\"\""))
    } else {
        guarded
    }
}

fn csv_row(cells: &[&str]) -> String {
    let mut line = cells
        .iter()
        .map(|c| csv_cell(c))
        .collect::<Vec<_>>()
        .join(",");
    line.push_str("\r\n");
    line
}

const CSV_HEADER: [&str; 12] = [
    "created_at",
    "application",
    "actor",
    "actor_id",
    "action",
    "object_type",
    "object_id",
    "ip_address",
    "correlation_id",
    "old_data",
    "new_data",
    "id",
];

fn csv(entries: &[AuditEntry]) -> String {
    let mut out = csv_row(&CSV_HEADER);
    for e in entries {
        let json = |v: &Option<Value>| v.as_ref().map(Value::to_string).unwrap_or_default();
        out.push_str(&csv_row(&[
            &e.created_at.format(&Rfc3339).unwrap_or_default(),
            e.application.as_deref().unwrap_or(""),
            &e.actor,
            &e.actor_id.map(|i| i.to_string()).unwrap_or_default(),
            &e.action,
            &e.object_type,
            e.object_id.as_deref().unwrap_or(""),
            e.ip_address.as_deref().unwrap_or(""),
            e.correlation_id.as_deref().unwrap_or(""),
            &json(&e.old_data),
            &json(&e.new_data),
            &e.id.to_string(),
        ]));
    }
    out
}

#[utoipa::path(
    get,
    path = "/export",
    tag = "audit",
    operation_id = "audit_export",
    summary = "Export audit entries as CSV",
    description = "Needs `apps:read`, `audit:read` (personal API token scopes, or the signed-in user’s platform roles).",
    params(("application" = Option<String>, Query, description = "Application slug"), ("actor" = Option<String>, Query, description = "Username"), ("action" = Option<String>, Query, description = "Action"), ("object_type" = Option<String>, Query, description = "Object type"), ("from" = Option<String>, Query, description = "From (date or RFC 3339)"), ("to" = Option<String>, Query, description = "Until (date or RFC 3339)")),
    responses((status = 200, description = "CSV", content_type = "text/csv", body = String)),
    security(("api_token" = ["apps:read", "audit:read"]), ("session" = [])),
)]
async fn export(
    State(state): State<AppState>,
    Caller(caller): Caller,
    Extension(ctx): Extension<RequestContext>,
    Query(f): Query<Filters>,
) -> ApiResult<Response> {
    caller.require(Permission::AuditRead)?;
    if f.before.is_some() || f.limit.is_some() {
        return Err(ApiError::BadRequest(
            "an export takes filters only, not `before` or `limit`".to_owned(),
        ));
    }
    let r = resolve(&state, &f).await?;
    let mut entries = query(&state, &r, MAX_EXPORT_ROWS + 1).await?;
    let truncated = entries.len() as i64 > MAX_EXPORT_ROWS;
    entries.truncate(MAX_EXPORT_ROWS as usize);
    let actor = caller.audit_actor(&ctx);
    record(
        state.pool(),
        &ctx,
        SecurityEvent {
            action: "audit_exported",
            actor: &actor.name,
            actor_id: actor.id,
            object_id: None,
            detail: json!({
                "filters": {
                    "application": text(f.application.as_ref()),
                    "actor": r.actor,
                    "action": r.action,
                    "object_type": r.object_type,
                    "from": text(f.from.as_ref()),
                    "to": text(f.to.as_ref()),
                },
                "rows": entries.len(),
                "truncated": truncated,
            }),
        },
    )
    .await;

    let stamp = OffsetDateTime::now_utc()
        .format(time::macros::format_description!(
            "[year][month][day]T[hour][minute][second]Z"
        ))
        .unwrap_or_default();
    let mut headers = HeaderMap::new();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/csv; charset=utf-8"),
    );
    if let Ok(v) = HeaderValue::from_str(&format!(
        "attachment; filename=\"rustapex-audit-{stamp}.csv\""
    )) {
        headers.insert(header::CONTENT_DISPOSITION, v);
    }
    headers.insert(
        HeaderName::from_static("x-rustapex-truncated"),
        HeaderValue::from_static(if truncated { "true" } else { "false" }),
    );
    Ok((headers, csv(&entries)).into_response())
}

#[cfg(test)]
mod tests {
    use super::csv_cell;

    #[test]
    fn csv_cells_are_quoted_and_never_formulas() {
        assert_eq!(csv_cell("login"), "login");
        assert_eq!(csv_cell("a,b"), "\"a,b\"");
        assert_eq!(csv_cell("say \"hi\""), "\"say \"\"hi\"\"\"");
        assert_eq!(csv_cell("two\nlines"), "\"two\nlines\"");
        assert_eq!(csv_cell("=HYPERLINK(\"x\")"), "\"'=HYPERLINK(\"\"x\"\")\"");
        assert_eq!(csv_cell("+1"), "'+1");
        assert_eq!(csv_cell("-2"), "'-2");
        assert_eq!(csv_cell("@SUM(A1)"), "'@SUM(A1)");
        assert_eq!(csv_cell("\tx"), "'\tx");
        assert_eq!(csv_cell(""), "");
    }
}
