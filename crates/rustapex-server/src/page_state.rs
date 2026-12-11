//! Server-side page session state (E04-007, ADR-0013).
//!
//! One row per signed-in session, application and page: the published revision the values were
//! made for, the key of the bound record (none for a new record) and the canonical item values
//! (item name → JSON). Only the server writes it; the runtime UI never sends a record key, and
//! submit refuses values for items the viewer may not change, so those values always come from
//! here.

use std::collections::BTreeMap;

use serde_json::Value as Json;
use sqlx::PgPool;
use uuid::Uuid;

use crate::error::ApiResult;

/// Identifies one page's state.
#[derive(Debug, Clone, Copy)]
pub struct StateKey<'a> {
    pub session_id: Uuid,
    pub application_id: Uuid,
    pub page_id: &'a str,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct PageState {
    pub revision: i32,
    pub record_key: Option<String>,
    pub values: BTreeMap<String, Json>,
}

type StateRow = (
    i32,
    Option<String>,
    sqlx::types::Json<BTreeMap<String, Json>>,
);

pub async fn load(pool: &PgPool, key: StateKey<'_>) -> ApiResult<Option<PageState>> {
    let row: Option<StateRow> = sqlx::query_as(
        "select revision, record_key, item_values
               from page_session_state
              where session_id = $1 and application_id = $2 and page_id = $3",
    )
    .bind(key.session_id)
    .bind(key.application_id)
    .bind(key.page_id)
    .fetch_optional(pool)
    .await?;
    Ok(row.map(|(revision, record_key, values)| PageState {
        revision,
        record_key,
        values: values.0,
    }))
}

pub async fn save(pool: &PgPool, key: StateKey<'_>, state: &PageState) -> ApiResult<()> {
    sqlx::query(
        "insert into page_session_state
            (session_id, application_id, page_id, revision, record_key, item_values)
         values ($1, $2, $3, $4, $5, $6)
         on conflict (session_id, application_id, page_id) do update
            set revision = excluded.revision,
                record_key = excluded.record_key,
                item_values = excluded.item_values,
                updated_at = now()",
    )
    .bind(key.session_id)
    .bind(key.application_id)
    .bind(key.page_id)
    .bind(state.revision)
    .bind(&state.record_key)
    .bind(sqlx::types::Json(&state.values))
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn clear(pool: &PgPool, key: StateKey<'_>) -> ApiResult<()> {
    sqlx::query(
        "delete from page_session_state
          where session_id = $1 and application_id = $2 and page_id = $3",
    )
    .bind(key.session_id)
    .bind(key.application_id)
    .bind(key.page_id)
    .execute(pool)
    .await?;
    Ok(())
}
