//! RustAPEX HTTP server.
//!
//! One process serves three surfaces (modular monolith, ADR-0001):
//!
//! | Surface | Prefix | Access |
//! |---|---|---|
//! | Probes | `/health`, `/ready` | public |
//! | Platform API | `/api/v1/applications`, `/api/v1/metadata` | personal API token or session, by platform role (E07-005/010) |
//! | Runtime API | `/api/v1/runtime` | public apps, or a signed-in session; pages, regions, items and buttons by application role (E07-006) |
//! | Auth API | `/api/v1/auth` | sign-in, session, sign-out, personal API tokens (E07) |

mod authz;
mod catalog;
mod config;
mod data_audit;
mod datasources;
mod deploy;
pub mod environment;
mod error;
pub mod jobs;
mod metadata_cache;
mod notifications;
mod page_state;
mod queries;
mod routes;
mod row_access;
pub mod security;
mod state;
mod store;
mod webhooks;
mod workflows;

use std::net::SocketAddr;

use anyhow::Context as _;
use axum::http::{HeaderName, HeaderValue, header};
use axum::{Router, middleware};
use tower_http::limit::RequestBodyLimitLayer;
use tower_http::request_id::{MakeRequestUuid, PropagateRequestIdLayer, SetRequestIdLayer};
use tower_http::set_header::SetResponseHeaderLayer;
use tower_http::trace::TraceLayer;

pub use config::{BootstrapAdmin, LogFormat, ServerConfig};
pub use data_audit::PlatformAuditSink;
pub use datasources::{EnvSecrets, SecretResolver, StaticSecrets};
pub use environment::EnvironmentConfig;
pub use metadata_cache::{CacheStats, MetadataCache};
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
        .nest(
            "/api/v1/deployments",
            routes::deployments::router(state.clone()),
        )
        .nest(
            "/api/v1/environment",
            routes::deployments::environment_router(state.clone()),
        )
        .nest("/api/v1/jobs", routes::jobs::router(state.clone()))
        .nest("/api/v1/audit", routes::audit::router(state.clone()))
        .nest("/api/v1/runtime", routes::runtime::router())
        .nest("/api/v1/rest", routes::rest::router())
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

    bootstrap_access(&pool, &config).await?;

    let state = AppState::builder(pool)
        .security(config.security.clone())
        .metadata_cache_ttl(config.metadata_cache_ttl)
        .outbound(config.outbound.clone())
        .environment(config.environment.clone())
        .build();
    tracing::info!(
        environment = %config.environment.name,
        deploy_approval = config.environment.deploy_approval,
        "environment"
    );
    tracing::info!(
        allowed_hosts = ?config.outbound.allowed_hosts(),
        private_hosts = ?config.outbound.private_hosts(),
        timeout_ms = config.outbound.timeout().as_millis() as u64,
        "outbound requests: public HTTPS hosts{}",
        if config.outbound.allowed_hosts().is_empty() { "" } else { " in the allowlist" }
    );
    if !config.metadata_cache_ttl.is_zero() {
        state.spawn_metadata_listener();
    }
    let mailer: Option<std::sync::Arc<dyn rustapex_mail::Mailer>> = match &config.mail {
        Some(mail) => {
            let smtp = rustapex_mail::SmtpMailer::new(mail).context("email settings")?;
            tracing::info!(smtp = %mail.smtp_url, from = %mail.from, "email notifications enabled");
            Some(std::sync::Arc::new(smtp))
        }
        None => {
            tracing::info!("email notifications disabled (RUSTAPEX_SMTP_URL is not set)");
            None
        }
    };
    if config.job_workers == 0 {
        tracing::info!("background jobs disabled on this replica");
    } else {
        let worker = jobs::worker(
            &state,
            &jobs::JobOptions {
                sweep_every: config.workflow_sweep_interval,
                retention: config.jobs_retention,
                mailer: mailer.clone(),
                public_url: config.public_url.clone(),
            },
        );
        tracing::info!(workers = config.job_workers, kinds = ?worker.kinds(), "background jobs started");
        drop(worker.spawn(config.job_workers));
    }
    tracing::info!(
        ttl_ms = config.metadata_cache_ttl.as_millis() as u64,
        "runtime metadata cache configured"
    );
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

/// Start-up access set-up: makes the bootstrap user ADMIN when no active administrator
/// exists (fresh installs and upgrades from before RBAC) and registers the bootstrap API
/// token. Never logs a secret.
async fn bootstrap_access(pool: &sqlx::PgPool, config: &ServerConfig) -> anyhow::Result<()> {
    let Some(username) = &config.bootstrap_username else {
        if config.bootstrap_api_token.is_some() {
            tracing::warn!(
                "RUSTAPEX_BOOTSTRAP_API_TOKEN is ignored: it needs RUSTAPEX_BOOTSTRAP_ADMIN_USERNAME"
            );
        }
        return Ok(());
    };
    let roles = rustapex_auth::RoleStore::new(pool.clone());
    match roles.ensure_admin(username).await {
        Ok(true) => tracing::info!(
            username = %username,
            "no active administrator existed: granted ADMIN to the bootstrap user"
        ),
        Ok(false) => {}
        Err(e) => anyhow::bail!("granting the bootstrap administrator role failed: {e}"),
    }
    let Some(token) = &config.bootstrap_api_token else {
        return Ok(());
    };
    let users = rustapex_auth::UserStore::new(pool.clone());
    let Some(user) = users
        .find(username)
        .await
        .map_err(|e| anyhow::anyhow!("looking up the bootstrap user failed: {e}"))?
    else {
        tracing::warn!(
            "RUSTAPEX_BOOTSTRAP_API_TOKEN is ignored: the bootstrap user does not exist"
        );
        return Ok(());
    };
    let new = rustapex_auth::NewApiToken {
        name: "bootstrap".to_owned(),
        scopes: vec![
            rustapex_auth::Permission::AppsRead,
            rustapex_auth::Permission::AppsWrite,
        ],
        lifetime: None,
    };
    let tokens = rustapex_auth::ApiTokenStore::new(pool.clone());
    match tokens
        .register(
            user.id,
            token,
            &new,
            &rustapex_auth::AuditActor::named("bootstrap"),
        )
        .await
    {
        Ok(Some(_)) => tracing::info!(
            username = %user.username,
            "registered the bootstrap API token (scopes apps:read, apps:write)"
        ),
        Ok(None) => tracing::debug!("bootstrap API token already registered"),
        Err(e) => anyhow::bail!("registering the bootstrap API token failed: {e}"),
    }
    Ok(())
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
