//! RustAPEX HTTP server.
//!
//! One process serves three surfaces (modular monolith, ADR-0001):
//!
//! | Surface | Prefix | Access |
//! |---|---|---|
//! | Probes | `/health`, `/ready` | public |
//! | Platform API | `/api/v1/applications` | admin bearer token (until E07 brings login/RBAC) |
//! | Runtime API | `/api/v1/runtime` | public for published apps with `authentication: false` |

mod auth;
mod catalog;
mod config;
mod data_audit;
mod datasources;
mod error;
mod routes;
mod state;
mod store;

use std::net::SocketAddr;

use anyhow::Context as _;
use axum::Router;
use axum::http::{HeaderName, HeaderValue, header};
use tower_http::limit::RequestBodyLimitLayer;
use tower_http::request_id::{MakeRequestUuid, PropagateRequestIdLayer, SetRequestIdLayer};
use tower_http::set_header::SetResponseHeaderLayer;
use tower_http::trace::TraceLayer;

pub use config::{AdminToken, LogFormat, ServerConfig};
pub use data_audit::PlatformAuditSink;
pub use datasources::{EnvSecrets, SecretResolver, StaticSecrets};
pub use state::AppState;

/// Maximum accepted request body (metadata documents included).
pub const MAX_BODY_BYTES: usize = 2 * 1024 * 1024;

static REQUEST_ID: HeaderName = HeaderName::from_static("x-request-id");

/// Builds the complete HTTP router.
pub fn router(state: AppState) -> Router {
    Router::new()
        .merge(routes::health::router())
        .nest(
            "/api/v1/applications",
            routes::applications::router(state.clone()),
        )
        .nest(
            "/api/v1/metadata",
            routes::applications::validate_router(state.clone()),
        )
        .nest("/api/v1/runtime", routes::runtime::router())
        .fallback(routes::not_found)
        .with_state(state)
        .layer(RequestBodyLimitLayer::new(MAX_BODY_BYTES))
        .layer(security_header(header::X_CONTENT_TYPE_OPTIONS, "nosniff"))
        .layer(security_header(header::X_FRAME_OPTIONS, "DENY"))
        .layer(security_header(header::REFERRER_POLICY, "no-referrer"))
        .layer(security_header(
            header::CONTENT_SECURITY_POLICY,
            "default-src 'none'; frame-ancestors 'none'",
        ))
        .layer(security_header(header::CACHE_CONTROL, "no-store"))
        .layer(PropagateRequestIdLayer::new(REQUEST_ID.clone()))
        .layer(TraceLayer::new_for_http())
        .layer(SetRequestIdLayer::new(REQUEST_ID.clone(), MakeRequestUuid))
}

fn security_header(name: HeaderName, value: &'static str) -> SetResponseHeaderLayer<HeaderValue> {
    SetResponseHeaderLayer::if_not_present(name, HeaderValue::from_static(value))
}

/// Initialises structured logging. Safe to call once per process.
pub fn init_tracing(format: LogFormat) {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| "info,tower_http=info,sqlx=warn".into());
    let builder = tracing_subscriber::fmt().with_env_filter(filter);
    let _ = match format {
        LogFormat::Json => builder.json().try_init(),
        LogFormat::Pretty => builder.try_init(),
    };
}

/// Connects to the platform database, optionally migrates, and serves until shutdown.
pub async fn serve(config: ServerConfig) -> anyhow::Result<()> {
    let pool = rustapex_db_postgres::connect(&config.database_url, &Default::default())
        .await
        .context("connecting to the platform database")?;
    if config.migrate {
        rustapex_db_postgres::migrate(&pool)
            .await
            .context("running migrations")?;
        tracing::info!("platform migrations are up to date");
    }
    if config.admin_token.is_none() {
        tracing::warn!("RUSTAPEX_ADMIN_TOKEN is not set: the platform API is disabled");
    }

    let state = AppState::new(pool, config.admin_token.clone());
    let app = router(state).into_make_service_with_connect_info::<SocketAddr>();
    let listener = tokio::net::TcpListener::bind(config.bind)
        .await
        .with_context(|| format!("binding {}", config.bind))?;
    tracing::info!(addr = %config.bind, version = rustapex_core::VERSION, "RustAPEX server listening");
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await
        .context("serving HTTP")
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut s) => {
                s.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        () = ctrl_c => {},
        () = terminate => {},
    }
    tracing::info!("shutdown signal received");
}
