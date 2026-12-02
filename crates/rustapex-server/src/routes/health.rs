//! Liveness (`/health`) and readiness (`/ready`) probes.

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use rustapex_db::DatabaseAdapter;
use serde_json::{Value, json};

use crate::state::AppState;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/health", get(health))
        .route("/ready", get(ready))
}

/// Liveness: the process is up and serving HTTP. Never touches the database.
async fn health() -> Json<Value> {
    Json(json!({ "status": "ok", "version": rustapex_core::VERSION }))
}

/// Readiness: the database answers and every embedded migration has been applied.
async fn ready(State(state): State<AppState>) -> (StatusCode, Json<Value>) {
    let database = match state.db().health_check().await {
        Ok(h) => {
            json!({ "status": "ok", "adapter": h.adapter, "server_version": h.server_version })
        }
        Err(e) => {
            tracing::warn!(error = %e, "readiness: database check failed");
            json!({ "status": "error", "message": "database unavailable" })
        }
    };
    let migrations = match rustapex_db_postgres::migrations_applied(state.pool()).await {
        Ok(true) => json!({ "status": "ok" }),
        Ok(false) => json!({ "status": "pending" }),
        Err(e) => {
            tracing::warn!(error = %e, "readiness: migration check failed");
            json!({ "status": "error" })
        }
    };
    let ready = database["status"] == "ok" && migrations["status"] == "ok";
    let status = if ready {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };
    (
        status,
        Json(json!({
            "status": if ready { "ready" } else { "not_ready" },
            "checks": { "database": database, "migrations": migrations },
        })),
    )
}
