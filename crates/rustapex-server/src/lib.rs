//! RustAPEX HTTP server.
//!
//! One process serves three surfaces (modular monolith, ADR-0001):
//!
//! | Surface | Prefix | Access |
//! |---|---|---|
//! | Probes | `/health`, `/ready` | public |
//! | Platform API | `/api/v1/applications` | admin bearer token (until E07 brings login/RBAC) |
//! | Runtime API | `/api/v1/runtime` | public apps, or a signed-in session for `authentication: true` |
//! | Auth API | `/api/v1/auth` | sign-in, session, sign-out (E07) |

mod auth;
mod catalog;
mod config;
mod data_audit;
mod datasources;
mod error;
mod routes;
pub mod security;
mod state;
mod store;

use std::net::SocketAddr;

use anyhow::Context as _;
use axum::http::{HeaderName, HeaderValue, header};
use axum::{Router, middleware};
use tower_http::limit::RequestBodyLimitLayer;
use tower_http::request_id::{MakeRequestUuid, PropagateRequestIdLayer, SetRequestIdLayer};
use tower_http::set_header::SetResponseHeaderLayer;
use tower_http::trace::TraceLayer;

pub use config::{AdminToken, BootstrapAdmin, LogFormat, ServerConfig};
pub use data_audit::PlatformAuditSink;
pub use datasources::{EnvSecrets, SecretResolver, StaticSecrets};
pub use state::{AppState, AppStateBuilder};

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
        .nest("/api/v1/auth", routes::auth::router())
        .fallback(routes::not_found)
        .layer(middleware::from_fn_with_state(
            state.clone(),
            security::csrf::protect,
        ))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            security::audit::access_denied,
        ))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            security::throttle::rate_limit,
        ))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            security::client::context,
        ))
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

    let users = rustapex_auth::UserStore::new(pool.clone());
    if let Some(admin) = &config.bootstrap_admin {
        let new = rustapex_auth::NewUser {
            username: admin.username.clone(),
            email: None,
            display_name: Some("Administrator".to_owned()),
            password: admin.password.clone(),
        };
        match users.bootstrap(&new).await {
            Ok(Some(user)) => {
                tracing::info!(username = %user.username, "created the initial platform user")
            }
            Ok(None) => tracing::debug!("users already exist; bootstrap credentials ignored"),
            Err(e) => anyhow::bail!("creating the initial platform user failed: {e}"),
        }
    } else if users.count().await.unwrap_or(1) == 0 {
        tracing::warn!(
            "no platform users exist: set RUSTAPEX_BOOTSTRAP_ADMIN_USERNAME and RUSTAPEX_BOOTSTRAP_ADMIN_PASSWORD, or run `rustapex user create`"
        );
    }

    let state = AppState::builder(pool)
        .admin_token(config.admin_token.clone())
        .security(config.security.clone())
        .build();
    match state
        .sessions()
        .purge_expired(std::time::Duration::from_secs(7 * 24 * 3600))
        .await
    {
        Ok(n) if n > 0 => tracing::info!(
            purged = n,
            "removed sessions that ended more than 7 days ago"
        ),
        Ok(_) => {}
        Err(e) => tracing::warn!(error = %e, "session purge failed"),
    }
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
