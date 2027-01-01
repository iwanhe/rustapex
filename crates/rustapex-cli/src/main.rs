//! `rustapex` — one binary for the server, migrations and metadata tooling.

mod apex;
mod client;
mod init;
mod jobs;
mod package;
mod plugin;

use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Context as _, bail};
use clap::{Args, Parser, Subcommand, ValueEnum};
use rustapex_metadata::Format;
use rustapex_server::{LogFormat, ServerConfig};
use serde_json::Value;

use crate::client::Client;

#[derive(Debug, Parser)]
#[command(
    name = "rustapex",
    version,
    about = "RustAPEX — metadata-driven enterprise application platform"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Create a metadata repository: app.yaml, .env.example, compose.yaml, README, CI workflow.
    /// Never overwrites existing files.
    Init {
        /// Directory to create the project in (created if missing).
        dir: PathBuf,
        /// Application slug (default: derived from the directory name).
        #[arg(long)]
        slug: Option<String>,
        /// Application display name (default: derived from the slug).
        #[arg(long)]
        name: Option<String>,
    },
    /// Run the HTTP server (platform API, runtime API, probes).
    Server(Box<ServerArgs>),
    /// Platform database operations.
    #[command(subcommand)]
    Db(DbCommand),
    /// Application metadata operations.
    #[command(subcommand)]
    App(AppCommand),
    /// Platform user and platform role administration (direct database access).
    #[command(subcommand)]
    User(UserCommand),
    /// Personal API tokens for the CLI and CI (direct database access).
    #[command(subcommand)]
    Token(TokenCommand),
    /// Outgoing webhooks of an application (through the API; needs `webhooks:manage`).
    #[command(subcommand)]
    Webhook(WebhookCommand),
    /// Action plugins of this server (through the API; changing them needs `plugins:manage`).
    #[command(subcommand)]
    Plugin(plugin::PluginCommand),
    /// Background jobs of this server: list them, show one, queue a dead one again (through the
    /// API; requeueing needs `jobs:manage`).
    #[command(subcommand)]
    Jobs(jobs::JobsCommand),
    /// Oracle APEX migration: analyse an APEX export (no server needed).
    #[command(subcommand)]
    Apex(apex::ApexCommand),
    /// Print the metadata JSON Schema (v1) for editor integration.
    Schema,
    /// Check that a running server is healthy and ready.
    Doctor {
        #[command(flatten)]
        remote: RemoteArgs,
        /// Only check liveness (used as the container health check).
        #[arg(long)]
        health_only: bool,
    },
}

#[derive(Debug, Args)]
struct ServerArgs {
    #[arg(long, env = "RUSTAPEX_BIND", default_value = "0.0.0.0:8080")]
    bind: SocketAddr,
    #[arg(long, env = "DATABASE_URL", hide_env_values = true)]
    database_url: String,
    /// Apply pending platform migrations before serving.
    #[arg(long, env = "RUSTAPEX_MIGRATE")]
    migrate: bool,
    /// Deprecated, ignored: replaced by sign-in, roles and personal API tokens (ADR-0012).
    #[arg(
        long,
        env = "RUSTAPEX_ADMIN_TOKEN",
        hide_env_values = true,
        hide = true
    )]
    admin_token: Option<String>,
    #[arg(long, env = "RUSTAPEX_LOG_FORMAT", value_enum, default_value_t = LogFormatArg::Pretty)]
    log_format: LogFormatArg,
    /// Username of the initial user, created on first start only (when no users exist).
    #[arg(long, env = "RUSTAPEX_BOOTSTRAP_ADMIN_USERNAME")]
    bootstrap_admin_username: Option<String>,
    /// Password of the initial user (from a secret; never pass it on the command line).
    #[arg(
        long,
        env = "RUSTAPEX_BOOTSTRAP_ADMIN_PASSWORD",
        hide_env_values = true,
        hide = true
    )]
    bootstrap_admin_password: Option<String>,
    /// Personal API token (`rpx_` + 64 hex) registered for the bootstrap user with scopes
    /// apps:read and apps:write, for automation. Generate with `echo rpx_$(openssl rand -hex 32)`.
    #[arg(
        long,
        env = "RUSTAPEX_BOOTSTRAP_API_TOKEN",
        hide_env_values = true,
        hide = true
    )]
    bootstrap_api_token: Option<String>,
    /// Proxies whose X-Forwarded-For is trusted (comma-separated IPs/CIDRs, e.g. the web app).
    #[arg(long, env = "RUSTAPEX_TRUSTED_PROXIES", default_value = "")]
    trusted_proxies: String,
    /// Extra origins allowed to send state-changing requests (comma-separated).
    #[arg(long, env = "RUSTAPEX_ALLOWED_ORIGINS", default_value = "")]
    allowed_origins: String,
    /// Sustained requests per second per client IP (0 disables the limit).
    #[arg(long, env = "RUSTAPEX_RATE_LIMIT_PER_SECOND", default_value_t = 50)]
    rate_limit_per_second: u32,
    /// Burst size per client IP.
    #[arg(long, env = "RUSTAPEX_RATE_LIMIT_BURST", default_value_t = 100)]
    rate_limit_burst: u32,
    /// Milliseconds a replica trusts a cached published definition without checking the
    /// database (0 disables the cache). Publishes reach every replica at once through
    /// PostgreSQL notifications; this is the bound when a notification is lost.
    #[arg(long, env = "RUSTAPEX_METADATA_CACHE_TTL_MS", default_value_t = 5000)]
    metadata_cache_ttl_ms: u64,
    /// Seconds between scheduled runs of the job that escalates overdue workflow tasks (0:
    /// this replica schedules none). Every replica may schedule; each slot is one job.
    #[arg(long, env = "RUSTAPEX_WORKFLOW_SWEEP_SECONDS", default_value_t = 60)]
    workflow_sweep_seconds: u64,
    /// Background job workers on this replica (0: run no jobs here).
    #[arg(long, env = "RUSTAPEX_JOB_WORKERS", default_value_t = 2)]
    job_workers: usize,
    /// Days to keep succeeded jobs before the daily prune deletes them (dead jobs are kept).
    #[arg(long, env = "RUSTAPEX_JOBS_RETENTION_DAYS", default_value_t = 30)]
    jobs_retention_days: u64,
    /// Days to keep finished webhook deliveries (delivered, skipped or failed) before the
    /// daily clean-up deletes them.
    #[arg(long, env = "RUSTAPEX_WEBHOOK_RETENTION_DAYS", default_value_t = 30)]
    webhook_retention_days: u64,
    /// Requests per minute a webhook receives when it sets no limit of its own (1-600);
    /// deliveries over it wait for their slot.
    #[arg(
        long,
        env = "RUSTAPEX_WEBHOOK_RATE_LIMIT_PER_MINUTE",
        default_value_t = 60,
        value_parser = clap::value_parser!(i32).range(1..=600)
    )]
    webhook_rate_limit_per_minute: i32,
    /// SMTP server for email notifications: smtp://host:port (add ?tls=required for STARTTLS)
    /// or smtps://host:port. Unset: no email is sent.
    #[arg(long, env = "RUSTAPEX_SMTP_URL")]
    smtp_url: Option<String>,
    /// SMTP user name (needs an encrypted connection).
    #[arg(long, env = "RUSTAPEX_SMTP_USERNAME")]
    smtp_username: Option<String>,
    /// SMTP password (needs an encrypted connection). Never logged.
    #[arg(long, env = "RUSTAPEX_SMTP_PASSWORD", hide_env_values = true)]
    smtp_password: Option<String>,
    /// Sender of notification emails, `Name <address>` or `address`.
    #[arg(long, env = "RUSTAPEX_MAIL_FROM")]
    mail_from: Option<String>,
    /// Public address of the web app, for links in emails (https://apps.example.com).
    #[arg(long, env = "RUSTAPEX_PUBLIC_URL")]
    public_url: Option<String>,
    /// Name of the environment this server serves (development, qa, uat, production …),
    /// recorded on every deployment.
    #[arg(long, env = "RUSTAPEX_ENVIRONMENT", default_value = "development")]
    environment: String,
    /// `required`: deployments and rollbacks wait for another user's approval, and metadata
    /// changes only through them (use it in production). `none`: deployments run at once.
    #[arg(long, env = "RUSTAPEX_DEPLOY_APPROVAL", value_enum, default_value_t = DeployApprovalArg::None)]
    deploy_approval: DeployApprovalArg,
    /// Hosts outbound requests such as webhooks may reach (comma-separated host names,
    /// `*.example.com` patterns or IP addresses). Empty: any public HTTPS host.
    #[arg(long, env = "RUSTAPEX_OUTBOUND_ALLOWED_HOSTS", default_value = "")]
    outbound_allowed_hosts: String,
    /// Hosts that may resolve to private, loopback or link-local addresses and may use plain
    /// http (comma-separated). For development and tests; leave empty in production.
    #[arg(long, env = "RUSTAPEX_OUTBOUND_PRIVATE_HOSTS", default_value = "")]
    outbound_private_hosts: String,
    /// Seconds before an outbound request is abandoned (1–60).
    /// Internal address for Prometheus metrics (`GET /metrics`), e.g. `0.0.0.0:9464`. Keep it
    /// off the public network; empty serves no metrics.
    #[arg(long, env = "RUSTAPEX_METRICS_BIND", default_value = "")]
    metrics_bind: String,
    #[arg(long, env = "RUSTAPEX_OUTBOUND_TIMEOUT_SECONDS", default_value_t = 10)]
    outbound_timeout_seconds: u64,
    #[command(flatten)]
    files: FileArgs,
    #[command(flatten)]
    ai: AiArgs,
}

/// AI drafts of application metadata (E13-001, ADR-0042). Off unless a provider is set.
#[derive(Debug, clap::Args)]
struct AiArgs {
    /// `anthropic` (Claude, through Anthropic's SDK; its credential comes from
    /// ANTHROPIC_API_KEY), `openai` (any OpenAI-compatible Chat Completions API, including
    /// Ollama and vLLM), or `off`.
    #[arg(long, env = "RUSTAPEX_AI_PROVIDER", default_value = "off")]
    ai_provider: String,
    /// The model. Empty: claude-opus-5-6 for anthropic; required for openai.
    #[arg(long, env = "RUSTAPEX_AI_MODEL", default_value = "")]
    ai_model: String,
    /// Anthropic only: low, medium, high, xhigh or max.
    #[arg(long, env = "RUSTAPEX_AI_EFFORT", default_value = "medium")]
    ai_effort: String,
    /// openai only: the API's base address, e.g. https://api.openai.com/v1 or
    /// http://localhost:11434/v1 (Ollama).
    #[arg(long, env = "RUSTAPEX_AI_BASE_URL", default_value = "")]
    ai_base_url: String,
    /// openai only: the API key, if the server needs one. Never logged.
    #[arg(long, env = "RUSTAPEX_AI_API_KEY", hide_env_values = true)]
    ai_api_key: Option<String>,
    /// Seconds one request to the provider may take (10–1800).
    #[arg(long, env = "RUSTAPEX_AI_TIMEOUT_SECONDS", default_value_t = 300)]
    ai_timeout_seconds: u64,
}

/// File storage of file items (E06-015, ADR-0037).
#[derive(Debug, clap::Args)]
struct FileArgs {
    /// Where uploaded files are stored: `local` (a directory) or `s3` (an S3-compatible bucket
    /// such as AWS S3 or MinIO).
    #[arg(long, env = "RUSTAPEX_STORAGE", value_enum, default_value_t = StorageArg::Local)]
    storage: StorageArg,
    /// The directory of `local` storage (shared by every replica, e.g. a volume).
    #[arg(long, env = "RUSTAPEX_STORAGE_PATH", default_value = "data/files")]
    storage_path: std::path::PathBuf,
    /// The S3 endpoint, e.g. `https://s3.eu-central-1.amazonaws.com` or `http://minio:9000`.
    #[arg(long, env = "RUSTAPEX_S3_ENDPOINT")]
    s3_endpoint: Option<String>,
    #[arg(long, env = "RUSTAPEX_S3_BUCKET")]
    s3_bucket: Option<String>,
    #[arg(long, env = "RUSTAPEX_S3_REGION", default_value = "us-east-1")]
    s3_region: String,
    #[arg(long, env = "RUSTAPEX_S3_ACCESS_KEY_ID", hide_env_values = true)]
    s3_access_key_id: Option<String>,
    #[arg(long, env = "RUSTAPEX_S3_SECRET_ACCESS_KEY", hide_env_values = true)]
    s3_secret_access_key: Option<String>,
    /// `true`: `endpoint/bucket/key` (MinIO); `false`: `bucket.endpoint/key` (AWS).
    #[arg(long, env = "RUSTAPEX_S3_PATH_STYLE", default_value_t = true, action = clap::ArgAction::Set)]
    s3_path_style: bool,
    /// Objects are stored under this prefix in the bucket.
    #[arg(long, env = "RUSTAPEX_S3_PREFIX", default_value = "")]
    s3_prefix: String,
    /// Largest upload in bytes; a file item's `max_size_mb` can only lower it.
    #[arg(long, env = "RUSTAPEX_UPLOAD_MAX_BYTES", default_value_t = 10 * 1024 * 1024)]
    upload_max_bytes: usize,
    /// ClamAV daemon (`host:port`) that scans every upload; unset: no scanning. When set and
    /// unreachable, uploads are refused.
    #[arg(long, env = "RUSTAPEX_CLAMAV_ADDR")]
    clamav_addr: Option<String>,
    /// Secret (32 bytes or more) that signs download links; every replica needs the same one.
    /// Unset: a random secret, so links work on this replica only.
    #[arg(long, env = "RUSTAPEX_FILE_LINK_SECRET", hide_env_values = true)]
    file_link_secret: Option<String>,
    /// Seconds a download link stays valid.
    #[arg(long, env = "RUSTAPEX_FILE_LINK_TTL_SECONDS", default_value_t = 300)]
    file_link_ttl_seconds: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
enum StorageArg {
    Local,
    S3,
}

#[derive(Debug, Subcommand)]
enum WebhookCommand {
    /// List an application's webhooks.
    List {
        slug: String,
        #[command(flatten)]
        remote: RemoteArgs,
    },
    /// Register a webhook. Prints its signing secret once.
    Create {
        slug: String,
        /// Where to send events (https).
        #[arg(long)]
        url: String,
        /// Event to send (repeatable): workflow.submitted, workflow.approved,
        /// workflow.rejected, workflow.returned, workflow.cancelled, workflow.escalated.
        #[arg(long = "event", required = true)]
        events: Vec<String>,
        #[arg(long)]
        description: Option<String>,
        /// Register it disabled.
        #[arg(long)]
        disabled: bool,
        /// Requests per minute it receives at most (1-600); default: the server's.
        #[arg(long, value_parser = clap::value_parser!(i32).range(1..=600))]
        rate_limit: Option<i32>,
        #[command(flatten)]
        remote: RemoteArgs,
    },
    /// Set how many requests per minute a webhook receives at most; deliveries over it wait.
    RateLimit {
        slug: String,
        id: String,
        /// Requests per minute (1-600).
        #[arg(
            long,
            value_parser = clap::value_parser!(i32).range(1..=600),
            required_unless_present = "server_default",
            conflicts_with = "server_default"
        )]
        per_minute: Option<i32>,
        /// Go back to the server's default (RUSTAPEX_WEBHOOK_RATE_LIMIT_PER_MINUTE).
        #[arg(long)]
        server_default: bool,
        #[command(flatten)]
        remote: RemoteArgs,
    },
    /// Start sending events to a webhook again.
    Enable {
        slug: String,
        id: String,
        #[command(flatten)]
        remote: RemoteArgs,
    },
    /// Stop sending events to a webhook; queued deliveries are skipped.
    Disable {
        slug: String,
        id: String,
        #[command(flatten)]
        remote: RemoteArgs,
    },
    /// Delete a webhook and its deliveries.
    Delete {
        slug: String,
        id: String,
        #[command(flatten)]
        remote: RemoteArgs,
    },
    /// Replace a webhook's signing secret. Prints the new secret once.
    RotateSecret {
        slug: String,
        id: String,
        #[command(flatten)]
        remote: RemoteArgs,
    },
    /// Send a `ping` event to test the endpoint.
    Ping {
        slug: String,
        id: String,
        #[command(flatten)]
        remote: RemoteArgs,
    },
    /// Show a webhook's latest deliveries.
    Deliveries {
        slug: String,
        id: String,
        #[arg(long, default_value_t = 20)]
        limit: i64,
        #[command(flatten)]
        remote: RemoteArgs,
    },
}

#[derive(Debug, Subcommand)]
enum UserCommand {
    /// Create a user. The password is read from standard input.
    Create {
        username: String,
        #[arg(long)]
        email: Option<String>,
        #[arg(long)]
        display_name: Option<String>,
        /// Read the password from stdin (required: passwords are never accepted as arguments).
        #[arg(long, required = true)]
        password_stdin: bool,
        #[command(flatten)]
        db: DbArgs,
    },
    /// List users.
    List {
        #[command(flatten)]
        db: DbArgs,
    },
    /// Disable a user and end all of their sessions.
    Disable {
        username: String,
        #[command(flatten)]
        db: DbArgs,
    },
    /// Re-enable a disabled user.
    Enable {
        username: String,
        #[command(flatten)]
        db: DbArgs,
    },
    /// Set a new password (read from stdin) and end all of the user's sessions.
    ResetPassword {
        username: String,
        #[arg(long, required = true)]
        password_stdin: bool,
        #[command(flatten)]
        db: DbArgs,
    },
    /// End all sessions of a user (forced sign-out).
    SignOut {
        username: String,
        #[command(flatten)]
        db: DbArgs,
    },
    /// Grant a platform role (ADMIN, DEVELOPER or AUDITOR).
    Grant {
        username: String,
        role: String,
        #[command(flatten)]
        db: DbArgs,
    },
    /// Remove a platform role. The last active ADMIN cannot lose the role.
    Revoke {
        username: String,
        role: String,
        #[command(flatten)]
        db: DbArgs,
    },
}

#[derive(Debug, Subcommand)]
enum TokenCommand {
    /// Create a personal API token for a user. The token is printed once; store it as a secret.
    Create {
        username: String,
        /// A name that says where the token is used (e.g. `ci-deploy`).
        #[arg(long)]
        name: String,
        /// Scopes (repeatable): apps:read, apps:write, apps:deploy, roles:manage,
        /// webhooks:manage, plugins:manage, deployments:approve, ai:generate, jobs:manage,
        /// audit:read, data:api.
        /// Default: everything the user may do.
        #[arg(long = "scope")]
        scopes: Vec<String>,
        /// Days until the token expires (1–365).
        #[arg(long, default_value_t = 90)]
        expires_days: u64,
        #[command(flatten)]
        db: DbArgs,
    },
    /// List a user's tokens (never shows the secret).
    List {
        username: String,
        #[command(flatten)]
        db: DbArgs,
    },
    /// Revoke a token by id. Effective on the next request.
    Revoke {
        id: uuid::Uuid,
        #[command(flatten)]
        db: DbArgs,
    },
}

#[derive(Debug, Args)]
struct DbArgs {
    #[arg(long, env = "DATABASE_URL", hide_env_values = true)]
    database_url: String,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum LogFormatArg {
    Pretty,
    Json,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum DeployApprovalArg {
    None,
    Required,
}

#[derive(Debug, Subcommand)]
enum DbCommand {
    /// Apply pending platform migrations.
    Migrate {
        #[arg(long, env = "DATABASE_URL", hide_env_values = true)]
        database_url: String,
    },
}

#[derive(Debug, Args)]
pub(crate) struct RemoteArgs {
    /// Base URL of the RustAPEX server.
    #[arg(long, env = "RUSTAPEX_URL", default_value = "http://localhost:8080")]
    pub(crate) url: String,
    /// Personal API token (`rpx_…`) for the platform API; create one with `rustapex token create`.
    #[arg(long, env = "RUSTAPEX_TOKEN", hide_env_values = true)]
    pub(crate) token: Option<String>,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum FormatArg {
    Yaml,
    Json,
}

impl From<FormatArg> for Format {
    fn from(value: FormatArg) -> Self {
        match value {
            FormatArg::Yaml => Self::Yaml,
            FormatArg::Json => Self::Json,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
enum DatasourceTypeArg {
    Postgres,
    Oracle,
}

#[derive(Debug, Subcommand)]
enum AppCommand {
    /// Validate metadata files locally (no server needed). Exit code 1 on any error.
    Validate {
        #[arg(required = true)]
        files: Vec<PathBuf>,
    },
    /// List applications on the server.
    List {
        #[command(flatten)]
        remote: RemoteArgs,
    },
    /// Import a metadata file: creates the application or saves it as the new draft.
    Import {
        file: PathBuf,
        /// Publish the draft right after importing.
        #[arg(long)]
        publish: bool,
        #[command(flatten)]
        remote: RemoteArgs,
    },
    /// Export an application (published version by default, else latest draft).
    Export {
        slug: String,
        #[arg(long, value_enum, default_value_t = FormatArg::Yaml)]
        format: FormatArg,
        #[arg(long)]
        revision: Option<i32>,
        /// Write to this file instead of stdout.
        #[arg(long, short)]
        output: Option<PathBuf>,
        #[command(flatten)]
        remote: RemoteArgs,
    },
    /// Publish the current draft.
    Publish {
        slug: String,
        #[command(flatten)]
        remote: RemoteArgs,
    },
    /// Make a previously published revision live again.
    Rollback {
        slug: String,
        #[arg(long)]
        revision: i32,
        #[command(flatten)]
        remote: RemoteArgs,
    },
    /// Create a report page and a form page from a table and save them to the draft.
    Generate {
        slug: String,
        /// Datasource of the application to read the table from.
        #[arg(long, default_value = "primary")]
        datasource: String,
        /// Table (or view) to build the pages for.
        #[arg(long)]
        table: String,
        /// Schema of the table (default: public).
        #[arg(long)]
        schema: Option<String>,
        /// Declares the datasource with this connection secret when the application has none
        /// of that name yet (e.g. RUSTAPEX_DB_PRIMARY).
        #[arg(long)]
        connection_secret: Option<String>,
        /// A table (in the same schema) whose foreign key points to `--table`'s key: the form
        /// page lists the open record's rows of it (master-detail).
        #[arg(long)]
        detail: Option<String>,
        #[command(flatten)]
        remote: RemoteArgs,
    },
    /// Ask the server's AI provider for a draft (E13-001): changes the application `--app`, or
    /// drafts a new one. The result has passed validation; it is printed (or written to
    /// --output) as a proposal, and saved as the draft only with --save. AI never publishes.
    /// Needs the `ai:generate` and `apps:write` scopes.
    Ai {
        /// What you want, in your own words (up to 4000 characters).
        prompt: String,
        /// The application to change; without it a new application is drafted.
        #[arg(long)]
        app: Option<String>,
        /// The datasource the tables are in.
        #[arg(long)]
        datasource: Option<String>,
        /// With --app: change only this page (for example, add regions to it); nothing else
        /// in the application may change.
        #[arg(long)]
        page: Option<String>,
        /// A table whose structure (columns, types, keys; never rows) the AI may see. Repeat
        /// for more tables (up to 20).
        #[arg(long = "table")]
        tables: Vec<String>,
        /// Schema of the tables (default: public, or the user's own schema on Oracle).
        #[arg(long)]
        schema: Option<String>,
        /// A new application's datasource: its connection secret (e.g. RUSTAPEX_DB_PRIMARY).
        #[arg(long)]
        connection_secret: Option<String>,
        /// A new application's datasource type.
        #[arg(long, value_enum, default_value_t = DatasourceTypeArg::Postgres)]
        datasource_type: DatasourceTypeArg,
        /// Save a valid draft (a new application, or the application's draft).
        #[arg(long)]
        save: bool,
        #[arg(long, value_enum, default_value_t = FormatArg::Yaml)]
        format: FormatArg,
        /// Write the proposal to this file instead of stdout (also the last attempt when it is
        /// still invalid).
        #[arg(long, short)]
        output: Option<PathBuf>,
        /// Seconds to wait for the server (the AI may take minutes).
        #[arg(long, default_value_t = 900)]
        wait_seconds: u64,
        #[command(flatten)]
        remote: RemoteArgs,
    },
    /// Upgrade metadata files to the latest schema version (E03-010). Prints the upgraded
    /// document, or with --write rewrites the files; --check only reports, with exit code 1 when
    /// a file is not current (for CI). Object IDs are kept; comments and key order are not.
    Migrate {
        #[arg(required = true)]
        files: Vec<PathBuf>,
        #[arg(long, conflicts_with = "check")]
        write: bool,
        #[arg(long)]
        check: bool,
    },
    /// Build a deployment package (`dist/<slug>-<version>.rpx.json`) from a project directory:
    /// the metadata file plus the SQL scripts in migrations/ and seed/ (E10-006).
    Package {
        /// Project directory.
        #[arg(default_value = ".")]
        dir: PathBuf,
        /// Metadata file inside the directory.
        #[arg(long, default_value = "app.yaml")]
        file: String,
        /// Where to write the package (default: <dir>/dist/<slug>-<version>.rpx.json).
        #[arg(long, short)]
        output: Option<PathBuf>,
    },
    /// Deploy a package: run its pending migrations and seed scripts, then import and publish
    /// its metadata (needs `apps:deploy`). Deploying the same package again changes nothing.
    Deploy {
        package: PathBuf,
        #[command(flatten)]
        remote: RemoteArgs,
    },
    /// List deployments, newest first.
    Deployments {
        /// Only this application.
        slug: Option<String>,
        /// Only deployments in this state: pending, rejected, succeeded, failed.
        #[arg(long)]
        status: Option<String>,
        #[arg(long, default_value_t = 20)]
        limit: u32,
        #[command(flatten)]
        remote: RemoteArgs,
    },
    /// Deploy to this server the package that is live for an application on another server
    /// (e.g. QA → production), exactly as it was deployed there (E10-007).
    Promote {
        slug: String,
        /// Server the package comes from.
        #[arg(long, env = "RUSTAPEX_FROM_URL")]
        from: String,
        /// Personal API token (`apps:read`) on the server the package comes from.
        #[arg(long, env = "RUSTAPEX_FROM_TOKEN", hide_env_values = true)]
        from_token: Option<String>,
        #[command(flatten)]
        remote: RemoteArgs,
    },
    /// Approve a pending deployment or rollback and run it (needs `deployments:approve`;
    /// nobody approves their own request).
    Approve {
        deployment: String,
        #[arg(long)]
        comment: Option<String>,
        #[command(flatten)]
        remote: RemoteArgs,
    },
    /// Reject a pending deployment or rollback, or withdraw your own.
    Reject {
        deployment: String,
        #[arg(long)]
        comment: Option<String>,
        #[command(flatten)]
        remote: RemoteArgs,
    },
    /// Show the server's environment and whether deployments need approval.
    Environment {
        #[command(flatten)]
        remote: RemoteArgs,
    },
    /// List the application's roles and the users assigned to them.
    Roles {
        slug: String,
        #[command(flatten)]
        remote: RemoteArgs,
    },
    /// Assign an application role to a user (needs the `roles:manage` permission).
    Assign {
        slug: String,
        role: String,
        username: String,
        #[command(flatten)]
        remote: RemoteArgs,
    },
    /// Remove an application role from a user (effective on the user's next request).
    Unassign {
        slug: String,
        role: String,
        username: String,
        #[command(flatten)]
        remote: RemoteArgs,
    },
    /// List the attributes of the application's users, which its row policies use.
    Attributes {
        slug: String,
        #[command(flatten)]
        remote: RemoteArgs,
    },
    /// Set an attribute of a user, replacing its values (needs the `roles:manage` permission).
    /// Without values the attribute is removed.
    SetAttribute {
        slug: String,
        username: String,
        /// Attribute name declared by the application, e.g. department.
        name: String,
        values: Vec<String>,
        #[command(flatten)]
        remote: RemoteArgs,
    },
}

#[tokio::main]
async fn main() -> ExitCode {
    match run(Cli::parse()).await {
        Ok(code) => code,
        Err(e) => {
            eprintln!("error: {e:#}");
            ExitCode::FAILURE
        }
    }
}

async fn run(cli: Cli) -> anyhow::Result<ExitCode> {
    match cli.command {
        Command::Server(args) => {
            let log_format = match args.log_format {
                LogFormatArg::Pretty => LogFormat::Pretty,
                LogFormatArg::Json => LogFormat::Json,
            };
            let _telemetry = rustapex_server::init_tracing(log_format);
            if args.admin_token.as_deref().is_some_and(|t| !t.is_empty()) {
                tracing::warn!(
                    "RUSTAPEX_ADMIN_TOKEN is no longer used and is ignored: sign in, or use a personal API token (see ADR-0012)"
                );
            }
            let bootstrap_api_token = bootstrap_api_token(args.bootstrap_api_token.as_deref())?;
            let bootstrap_username = args
                .bootstrap_admin_username
                .as_deref()
                .map(str::trim)
                .filter(|u| !u.is_empty())
                .map(str::to_owned);
            rustapex_server::serve(ServerConfig {
                bind: args.bind,
                database_url: args.database_url,
                migrate: args.migrate,
                log_format,
                bootstrap_admin: bootstrap_admin(
                    args.bootstrap_admin_username,
                    args.bootstrap_admin_password,
                )?,
                bootstrap_username,
                bootstrap_api_token,
                security: rustapex_server::security::SecurityConfig {
                    trusted_proxies: rustapex_server::security::TrustedProxies::parse(
                        &args.trusted_proxies,
                    )
                    .map_err(anyhow::Error::msg)
                    .context("RUSTAPEX_TRUSTED_PROXIES")?,
                    allowed_origins: args
                        .allowed_origins
                        .split(',')
                        .map(str::trim)
                        .filter(|o| !o.is_empty())
                        .map(str::to_owned)
                        .collect(),
                    rate_limit: rustapex_server::security::RateLimitConfig {
                        per_second: args.rate_limit_per_second,
                        burst: args.rate_limit_burst,
                    },
                    ..Default::default()
                },
                metadata_cache_ttl: std::time::Duration::from_millis(args.metadata_cache_ttl_ms),
                workflow_sweep_interval: std::time::Duration::from_secs(
                    args.workflow_sweep_seconds,
                ),
                job_workers: args.job_workers,
                mail: mail_config(
                    args.smtp_url.clone(),
                    args.smtp_username.clone(),
                    args.smtp_password.clone(),
                    args.mail_from.clone(),
                )?,
                public_url: public_url(args.public_url.clone())?,
                outbound: outbound_policy(
                    &args.outbound_allowed_hosts,
                    &args.outbound_private_hosts,
                    args.outbound_timeout_seconds,
                )?,
                jobs_retention: std::time::Duration::from_secs(
                    args.jobs_retention_days.saturating_mul(86_400),
                ),
                webhook_retention: std::time::Duration::from_secs(
                    args.webhook_retention_days.saturating_mul(86_400),
                ),
                webhook_rate_limit_per_minute: args.webhook_rate_limit_per_minute,
                environment: rustapex_server::EnvironmentConfig::new(
                    &args.environment,
                    args.deploy_approval == DeployApprovalArg::Required,
                )
                .map_err(anyhow::Error::msg)
                .context("RUSTAPEX_ENVIRONMENT")?,
                metrics_bind: metrics_bind(&args.metrics_bind)?,
                files: Some(file_store(&args.files)?),
                ai: ai_provider(&args.ai)?,
            })
            .await?;
            Ok(ExitCode::SUCCESS)
        }
        Command::Db(DbCommand::Migrate { database_url }) => {
            let pool = rustapex_db_postgres::connect(&database_url, &Default::default()).await?;
            rustapex_db_postgres::migrate(&pool).await?;
            println!("platform migrations are up to date");
            Ok(ExitCode::SUCCESS)
        }
        Command::Init { dir, slug, name } => {
            let options = init::InitOptions { dir, slug, name };
            let written = init::run(&options)?;
            println!("✔ created a RustAPEX project in {}", options.dir.display());
            for file in written {
                println!("    {}", file.display());
            }
            println!(
                "next: cd {} && rustapex app validate app.yaml (see README.md)",
                options.dir.display()
            );
            Ok(ExitCode::SUCCESS)
        }
        Command::Schema => {
            print!("{}", rustapex_metadata::SCHEMA_V1);
            Ok(ExitCode::SUCCESS)
        }
        Command::Doctor {
            remote,
            health_only,
        } => doctor(&remote, health_only).await,
        Command::App(cmd) => app(cmd).await,
        Command::User(cmd) => user(cmd).await,
        Command::Token(cmd) => token(cmd).await,
        Command::Webhook(cmd) => webhook(cmd).await,
        Command::Plugin(cmd) => plugin::run(cmd).await.map(|()| ExitCode::SUCCESS),
        Command::Jobs(cmd) => jobs::run(cmd).await.map(|()| ExitCode::SUCCESS),
        Command::Apex(cmd) => apex::run(cmd),
    }
}

fn webhooks_path(slug: &str) -> String {
    format!("/api/v1/applications/{slug}/webhooks")
}

fn print_webhook(w: &Value) {
    println!(
        "{}  {:<8} {}  [{}]  {}{}",
        w["id"].as_str().unwrap_or("?"),
        if w["enabled"].as_bool().unwrap_or(false) {
            "enabled"
        } else {
            "disabled"
        },
        w["url"].as_str().unwrap_or("?"),
        w["events"]
            .as_array()
            .map(|e| e
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(", "))
            .unwrap_or_default(),
        w["rate_limit_per_minute"]
            .as_i64()
            .map_or_else(|| "default rate".to_owned(), |n| format!("{n}/min")),
        w["description"]
            .as_str()
            .map(|d| format!("  {d}"))
            .unwrap_or_default()
    );
}

async fn set_enabled(
    slug: &str,
    id: &str,
    remote: &RemoteArgs,
    enabled: bool,
) -> anyhow::Result<()> {
    let client = Client::new(&remote.url, remote.token.as_deref())?;
    let body = client
        .patch_json(
            &format!("{}/{id}", webhooks_path(slug)),
            &serde_json::json!({ "enabled": enabled }),
        )
        .await?;
    print_webhook(&body["webhook"]);
    Ok(())
}

async fn webhook(cmd: WebhookCommand) -> anyhow::Result<ExitCode> {
    match cmd {
        WebhookCommand::List { slug, remote } => {
            let client = Client::new(&remote.url, remote.token.as_deref())?;
            let body = client.get_json(&webhooks_path(&slug)).await?;
            let hooks = body["webhooks"].as_array().cloned().unwrap_or_default();
            if hooks.is_empty() {
                println!("{slug} has no webhooks");
            }
            hooks.iter().for_each(print_webhook);
        }
        WebhookCommand::Create {
            slug,
            url,
            events,
            description,
            disabled,
            rate_limit,
            remote,
        } => {
            let client = Client::new(&remote.url, remote.token.as_deref())?;
            let body = client
                .post_json(
                    &webhooks_path(&slug),
                    Some(&serde_json::json!({
                        "url": url,
                        "events": events,
                        "description": description,
                        "enabled": !disabled,
                        "rate_limit_per_minute": rate_limit,
                    })),
                )
                .await?;
            print_webhook(&body["webhook"]);
            println!(
                "signing secret (shown once): {}",
                body["secret"].as_str().unwrap_or("?")
            );
        }
        WebhookCommand::RateLimit {
            slug,
            id,
            per_minute,
            server_default: _,
            remote,
        } => {
            let client = Client::new(&remote.url, remote.token.as_deref())?;
            let body = client
                .patch_json(
                    &format!("{}/{id}", webhooks_path(&slug)),
                    &serde_json::json!({ "rate_limit_per_minute": per_minute }),
                )
                .await?;
            print_webhook(&body["webhook"]);
        }
        WebhookCommand::Enable { slug, id, remote } => {
            set_enabled(&slug, &id, &remote, true).await?;
        }
        WebhookCommand::Disable { slug, id, remote } => {
            set_enabled(&slug, &id, &remote, false).await?;
        }
        WebhookCommand::Delete { slug, id, remote } => {
            let client = Client::new(&remote.url, remote.token.as_deref())?;
            client
                .delete(&format!("{}/{id}", webhooks_path(&slug)))
                .await?;
            println!("✔ webhook {id} deleted");
        }
        WebhookCommand::RotateSecret { slug, id, remote } => {
            let client = Client::new(&remote.url, remote.token.as_deref())?;
            let body = client
                .post_json(
                    &format!("{}/{id}/rotate-secret", webhooks_path(&slug)),
                    None,
                )
                .await?;
            println!(
                "new signing secret (shown once): {}",
                body["secret"].as_str().unwrap_or("?")
            );
        }
        WebhookCommand::Ping { slug, id, remote } => {
            let client = Client::new(&remote.url, remote.token.as_deref())?;
            let body = client
                .post_json(&format!("{}/{id}/ping", webhooks_path(&slug)), None)
                .await?;
            println!(
                "✔ ping queued as delivery {}; see `rustapex webhook deliveries {slug} {id}`",
                body["delivery"]["id"].as_str().unwrap_or("?")
            );
        }
        WebhookCommand::Deliveries {
            slug,
            id,
            limit,
            remote,
        } => {
            let client = Client::new(&remote.url, remote.token.as_deref())?;
            let body = client
                .get_json(&format!(
                    "{}/{id}/deliveries?limit={limit}",
                    webhooks_path(&slug)
                ))
                .await?;
            for d in body["deliveries"].as_array().cloned().unwrap_or_default() {
                let waiting = d["deferred_until"]
                    .as_str()
                    .map(|t| format!("waits for its slot until {t} "))
                    .unwrap_or_default();
                println!(
                    "{}  {:<20} {:<9} attempts={} {waiting}{}",
                    d["created_at"].as_str().unwrap_or("?"),
                    d["event_type"].as_str().unwrap_or("?"),
                    d["status"].as_str().unwrap_or("?"),
                    d["attempts"],
                    d["last_error"].as_str().unwrap_or("")
                );
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}

/// Parses `RUSTAPEX_BOOTSTRAP_API_TOKEN`; unset or empty means "not configured". The value is
/// never echoed in errors.
fn bootstrap_api_token(value: Option<&str>) -> anyhow::Result<Option<rustapex_auth::ApiToken>> {
    match value.map(str::trim).filter(|v| !v.is_empty()) {
        None => Ok(None),
        Some(v) => rustapex_auth::ApiToken::parse(v).map(Some).ok_or_else(|| {
            anyhow::anyhow!(
                "RUSTAPEX_BOOTSTRAP_API_TOKEN must be `rpx_` followed by 64 hex characters (generate one with `echo rpx_$(openssl rand -hex 32)`)"
            )
        }),
    }
}

/// Reads one line from stdin as a password (without the trailing newline).
/// Builds the bootstrap-user settings. Unset and empty values (as produced by
/// `${VAR:-}` in compose files) both mean "not configured". A password without a
/// username is a configuration error; a username without a password is ignored,
/// so copying `.env.example` unchanged keeps working.
fn bootstrap_admin(
    username: Option<String>,
    password: Option<String>,
) -> anyhow::Result<Option<rustapex_server::BootstrapAdmin>> {
    let username = username.filter(|u| !u.trim().is_empty());
    let password = password.filter(|p| !p.is_empty());
    match (username, password) {
        (Some(username), Some(password)) => Ok(Some(rustapex_server::BootstrapAdmin {
            username,
            password: rustapex_auth::Password::new(password),
        })),
        (None, Some(_)) => bail!(
            "RUSTAPEX_BOOTSTRAP_ADMIN_PASSWORD is set but RUSTAPEX_BOOTSTRAP_ADMIN_USERNAME is empty"
        ),
        _ => Ok(None),
    }
}

fn read_password() -> anyhow::Result<rustapex_auth::Password> {
    let mut line = String::new();
    std::io::stdin()
        .read_line(&mut line)
        .context("reading the password from stdin")?;
    let password = line.trim_end_matches(['\n', '\r']);
    if password.is_empty() {
        bail!("no password on stdin");
    }
    Ok(rustapex_auth::Password::new(password))
}

/// Actor recorded in the audit trail for CLI administration (direct database access).
fn cli_actor() -> String {
    let os_user = std::env::var("USER")
        .or_else(|_| std::env::var("USERNAME"))
        .unwrap_or_default();
    if os_user.is_empty() {
        "cli".to_owned()
    } else {
        format!("cli:{os_user}")
    }
}

async fn token(cmd: TokenCommand) -> anyhow::Result<ExitCode> {
    use rustapex_auth::{
        ApiTokenStore, AuditActor, NewApiToken, Permission, RoleStore, UserStore, permissions_of,
    };
    let db_url = match &cmd {
        TokenCommand::Create { db, .. }
        | TokenCommand::List { db, .. }
        | TokenCommand::Revoke { db, .. } => db.database_url.clone(),
    };
    let pool = rustapex_db_postgres::connect(&db_url, &Default::default()).await?;
    let tokens = ApiTokenStore::new(pool.clone());
    let users = UserStore::new(pool.clone());
    let actor = AuditActor::named(cli_actor());
    let find = |username: String| {
        let users = users.clone();
        async move {
            users
                .find(&username)
                .await?
                .ok_or_else(|| anyhow::anyhow!("user `{username}` not found"))
        }
    };
    match cmd {
        TokenCommand::Create {
            username,
            name,
            scopes,
            expires_days,
            ..
        } => {
            if !(1..=365).contains(&expires_days) {
                bail!("--expires-days must be between 1 and 365");
            }
            let user = find(username).await?;
            let mut granted = permissions_of(&RoleStore::new(pool).platform_roles(user.id).await?);
            // Every user may call application REST APIs (`data:api`, ADR-0031).
            granted.extend(Permission::BASELINE);
            let scopes: Vec<Permission> = if scopes.is_empty() {
                granted.iter().copied().collect()
            } else {
                scopes.iter().map(|s| s.parse()).collect::<Result<_, _>>()?
            };
            if scopes.is_empty() {
                bail!(
                    "{} has no platform role; grant one first with `rustapex user grant`",
                    user.username
                );
            }
            if let Some(extra) = scopes.iter().find(|s| !granted.contains(s)) {
                bail!(
                    "{} has no platform role that allows `{extra}`",
                    user.username
                );
            }
            let new = NewApiToken {
                name,
                scopes,
                lifetime: Some(std::time::Duration::from_secs(expires_days * 24 * 3600)),
            };
            let (secret, info) = tokens.create(user.id, &new, &actor).await?;
            eprintln!(
                "✔ created token {} `{}` for {} (scopes {}, expires {})",
                info.id,
                info.name,
                user.username,
                scope_list(&info.scopes.0),
                info.expires_at
                    .map_or_else(|| "never".to_owned(), |t| t.date().to_string())
            );
            eprintln!("  store it now as a secret (e.g. RUSTAPEX_TOKEN); it is not shown again:");
            println!("{}", secret.expose());
        }
        TokenCommand::List { username, .. } => {
            let user = find(username).await?;
            for t in tokens.list(user.id).await? {
                let state = if t.revoked_at.is_some() {
                    "revoked".to_owned()
                } else {
                    t.expires_at.map_or_else(
                        || "active, no expiry".to_owned(),
                        |e| format!("active until {}", e.date()),
                    )
                };
                println!(
                    "{}  {:<24} {:<36} {state}",
                    t.id,
                    t.name,
                    scope_list(&t.scopes.0)
                );
            }
        }
        TokenCommand::Revoke { id, .. } => {
            if tokens.revoke(id, None, &actor).await? {
                println!("✔ revoked token {id}");
            } else {
                bail!("no active token with id {id}");
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn scope_list(scopes: &[rustapex_auth::Permission]) -> String {
    scopes
        .iter()
        .map(|s| s.as_str())
        .collect::<Vec<_>>()
        .join(",")
}

async fn user(cmd: UserCommand) -> anyhow::Result<ExitCode> {
    use rustapex_auth::{
        AuditActor, NewUser, PlatformRole, RoleStore, SessionConfig, SessionStore, UserStatus,
        UserStore,
    };
    let db_url = match &cmd {
        UserCommand::Create { db, .. }
        | UserCommand::List { db }
        | UserCommand::Disable { db, .. }
        | UserCommand::Enable { db, .. }
        | UserCommand::ResetPassword { db, .. }
        | UserCommand::SignOut { db, .. }
        | UserCommand::Grant { db, .. }
        | UserCommand::Revoke { db, .. } => db.database_url.clone(),
    };
    let pool = rustapex_db_postgres::connect(&db_url, &Default::default()).await?;
    let users = UserStore::new(pool.clone());
    let roles = RoleStore::new(pool.clone());
    let actor = cli_actor();
    match cmd {
        UserCommand::Create {
            username,
            email,
            display_name,
            ..
        } => {
            let password = read_password()?;
            let u = users
                .create(
                    &NewUser {
                        username,
                        email,
                        display_name,
                        password,
                    },
                    &actor,
                )
                .await?;
            println!("✔ created user {} ({})", u.username, u.id);
        }
        UserCommand::List { .. } => {
            let platform: std::collections::HashMap<String, Vec<PlatformRole>> =
                roles.list_platform().await?.into_iter().collect();
            for u in users.list().await? {
                let last = u
                    .last_login_at
                    .map_or_else(|| "never".to_owned(), |t| t.to_string());
                let user_roles = platform
                    .get(&u.username)
                    .filter(|r| !r.is_empty())
                    .map_or_else(
                        || "-".to_owned(),
                        |r| r.iter().map(|x| x.as_str()).collect::<Vec<_>>().join(","),
                    );
                println!(
                    "{:<24} {:<9} {:<26} {:<32} last login {last}",
                    u.username,
                    format!("{:?}", u.status).to_lowercase(),
                    user_roles,
                    u.email.unwrap_or_default()
                );
            }
        }
        UserCommand::Grant { username, role, .. } => {
            let role: PlatformRole = role.parse()?;
            if roles
                .grant_platform(&username, role, &AuditActor::named(&actor))
                .await?
            {
                println!("✔ granted {role} to {username}");
            } else {
                println!("✔ {username} already has {role}");
            }
        }
        UserCommand::Revoke { username, role, .. } => {
            let role: PlatformRole = role.parse()?;
            if roles
                .revoke_platform(&username, role, &AuditActor::named(&actor))
                .await?
            {
                println!("✔ removed {role} from {username}; effective on their next request");
            } else {
                println!("✔ {username} did not have {role}");
            }
        }
        UserCommand::Disable { username, .. } => {
            let u = users
                .set_status(&username, UserStatus::Disabled, &actor)
                .await?;
            println!("✔ disabled {} and ended all of their sessions", u.username);
        }
        UserCommand::Enable { username, .. } => {
            let u = users
                .set_status(&username, UserStatus::Active, &actor)
                .await?;
            println!("✔ enabled {}", u.username);
        }
        UserCommand::ResetPassword { username, .. } => {
            let password = read_password()?;
            let u = users.reset_password(&username, &password, &actor).await?;
            println!(
                "✔ password changed for {}; all of their sessions ended",
                u.username
            );
        }
        UserCommand::SignOut { username, .. } => {
            let u = users
                .find(&username)
                .await?
                .ok_or_else(|| anyhow::anyhow!("user not found"))?;
            let n = SessionStore::new(pool, SessionConfig::default())
                .revoke_user(u.id, "admin", &actor)
                .await?;
            println!("✔ ended {n} session(s) of {}", u.username);
        }
    }
    Ok(ExitCode::SUCCESS)
}

async fn doctor(remote: &RemoteArgs, health_only: bool) -> anyhow::Result<ExitCode> {
    let client = Client::new(&remote.url, remote.token.as_deref())?;
    let probes: &[&str] = if health_only {
        &["/health"]
    } else {
        &["/health", "/ready"]
    };
    let mut ok = true;
    for probe in probes {
        let (status, body) = client.probe(probe).await?;
        let good = status.is_success();
        ok &= good;
        println!("{} {probe} {status} {body}", if good { "✔" } else { "✘" });
    }
    Ok(if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

async fn app(cmd: AppCommand) -> anyhow::Result<ExitCode> {
    match cmd {
        AppCommand::Validate { files } => {
            let mut failed = 0;
            for file in &files {
                let text = std::fs::read_to_string(file)
                    .with_context(|| format!("reading {}", file.display()))?;
                match rustapex_metadata::load(&text, Format::from_path(&file.to_string_lossy())) {
                    Ok(v) => println!(
                        "✔ {} — {} v{} ({} page(s), sha256 {})",
                        file.display(),
                        v.definition.application.slug,
                        v.definition.application.version,
                        v.definition.pages.len(),
                        &v.checksum[..12]
                    ),
                    Err(e) => {
                        failed += 1;
                        println!("✘ {} — {e}", file.display());
                        for issue in &e.issues {
                            println!("    {issue}");
                        }
                    }
                }
            }
            Ok(if failed == 0 {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            })
        }
        AppCommand::Migrate {
            files,
            write,
            check,
        } => package::migrate_files(&files, write, check),
        AppCommand::Package { dir, file, output } => package::build(&dir, &file, output),
        AppCommand::Deploy {
            package: file,
            remote,
        } => {
            let client = Client::new(&remote.url, remote.token.as_deref())?;
            package::deploy(&client, &file).await
        }
        AppCommand::Deployments {
            slug,
            status,
            limit,
            remote,
        } => {
            let client = Client::new(&remote.url, remote.token.as_deref())?;
            package::list(&client, slug.as_deref(), status.as_deref(), limit).await
        }
        AppCommand::Promote {
            slug,
            from,
            from_token,
            remote,
        } => {
            let source = Client::new(&from, from_token.as_deref())?;
            let target = Client::new(&remote.url, remote.token.as_deref())?;
            package::promote(&source, &target, &slug).await
        }
        AppCommand::Approve {
            deployment,
            comment,
            remote,
        } => {
            let client = Client::new(&remote.url, remote.token.as_deref())?;
            package::decide(&client, &deployment, "approve", comment).await
        }
        AppCommand::Reject {
            deployment,
            comment,
            remote,
        } => {
            let client = Client::new(&remote.url, remote.token.as_deref())?;
            package::decide(&client, &deployment, "reject", comment).await
        }
        AppCommand::Environment { remote } => {
            let client = Client::new(&remote.url, remote.token.as_deref())?;
            let env = client.get_json("/api/v1/environment").await?;
            println!(
                "{} (deploy approval: {}, RustAPEX {})",
                env["name"].as_str().unwrap_or("?"),
                env["deploy_approval"].as_str().unwrap_or("?"),
                env["version"].as_str().unwrap_or("?")
            );
            Ok(ExitCode::SUCCESS)
        }
        AppCommand::List { remote } => {
            let client = Client::new(&remote.url, remote.token.as_deref())?;
            let body = client.get_json("/api/v1/applications").await?;
            let apps = body["applications"].as_array().cloned().unwrap_or_default();
            if apps.is_empty() {
                println!("no applications");
            }
            for a in apps {
                println!(
                    "{:<24} {:<10} published r{:<4} draft r{:<4} {}",
                    a["slug"].as_str().unwrap_or("?"),
                    a["status"].as_str().unwrap_or("?"),
                    a["published_revision"]
                        .as_i64()
                        .map_or("-".into(), |r| r.to_string()),
                    a["draft_revision"]
                        .as_i64()
                        .map_or("-".into(), |r| r.to_string()),
                    a["name"].as_str().unwrap_or(""),
                );
            }
            Ok(ExitCode::SUCCESS)
        }
        AppCommand::Import {
            file,
            publish,
            remote,
        } => {
            let text = std::fs::read_to_string(&file)
                .with_context(|| format!("reading {}", file.display()))?;
            let format = Format::from_path(&file.to_string_lossy());
            // Validate locally first: fast feedback, no network round trip for bad files.
            let v = rustapex_metadata::load(&text, format).map_err(|e| {
                let details: Vec<String> = e.issues.iter().map(ToString::to_string).collect();
                anyhow::anyhow!("{e}\n  {}", details.join("\n  "))
            })?;
            let slug = v.definition.application.slug.clone();
            let client = Client::new(&remote.url, remote.token.as_deref())?;
            let version = client.import(&slug, &text, format).await?;
            let revision = &version["revision"];
            let status = version["status"].as_str().unwrap_or_default();
            if version["unchanged"].as_bool().unwrap_or(false) {
                println!("✔ {slug} is unchanged (r{revision}, {status})");
            } else {
                let checksum = version["checksum"].as_str().unwrap_or_default();
                println!(
                    "✔ imported {slug} as draft r{revision} (sha256 {})",
                    checksum.get(..12).unwrap_or_default()
                );
            }
            if publish {
                if status == "published" {
                    println!("✔ {slug} r{revision} is already live");
                } else {
                    let path = format!("/api/v1/applications/{slug}/publish");
                    let published = client.post_json(&path, None).await?;
                    println!("✔ published {slug} r{}", published["version"]["revision"]);
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        AppCommand::Export {
            slug,
            format,
            revision,
            output,
            remote,
        } => {
            let client = Client::new(&remote.url, remote.token.as_deref())?;
            let format_name = match format {
                FormatArg::Yaml => "yaml",
                FormatArg::Json => "json",
            };
            let mut path = format!("/api/v1/applications/{slug}/export?format={format_name}");
            if let Some(r) = revision {
                path.push_str(&format!("&revision={r}"));
            }
            let text = client.get_text(&path).await?;
            match output {
                Some(out) => {
                    if let Some(dir) = out.parent().filter(|d| !d.as_os_str().is_empty()) {
                        std::fs::create_dir_all(dir)?;
                    }
                    std::fs::write(&out, text)
                        .with_context(|| format!("writing {}", out.display()))?;
                    eprintln!("✔ exported {slug} to {}", out.display());
                }
                None => print!("{text}"),
            }
            Ok(ExitCode::SUCCESS)
        }
        AppCommand::Ai {
            prompt,
            app,
            datasource,
            page,
            tables,
            schema,
            connection_secret,
            datasource_type,
            save,
            format,
            output,
            wait_seconds,
            remote,
        } => {
            let client = Client::with_timeout(
                &remote.url,
                remote.token.as_deref(),
                std::time::Duration::from_secs(wait_seconds.max(30)),
            )?;
            let mut body = serde_json::json!({ "prompt": prompt, "tables": tables, "save": save });
            if let Some(schema) = schema {
                body["schema"] = schema.into();
            }
            let path = match &app {
                Some(slug) => {
                    if connection_secret.is_some() {
                        bail!(
                            "--connection-secret is for a new application; --app uses its own datasources"
                        );
                    }
                    if let Some(ds) = &datasource {
                        body["datasource"] = ds.clone().into();
                    }
                    if let Some(page) = &page {
                        body["page"] = page.clone().into();
                    }
                    format!("/api/v1/applications/{}/ai", client::encode(slug))
                }
                None => {
                    if page.is_some() {
                        bail!("--page changes a page of an existing application; add --app");
                    }
                    if let Some(secret) = connection_secret {
                        let name = datasource.clone().unwrap_or_else(|| "primary".to_owned());
                        let kind = match datasource_type {
                            DatasourceTypeArg::Postgres => "postgres",
                            DatasourceTypeArg::Oracle => "oracle",
                        };
                        body["datasources"] = serde_json::json!({
                            name.clone(): { "type": kind, "connection_secret": secret }
                        });
                        body["datasource"] = name.into();
                    } else if datasource.is_some()
                        || !body["tables"].as_array().is_none_or(Vec::is_empty)
                    {
                        bail!(
                            "a new application needs --connection-secret for the datasource its tables are in"
                        );
                    }
                    "/api/v1/ai/applications".to_owned()
                }
            };
            eprintln!("… asking the AI provider (this can take a few minutes)");
            let (status, res) = client.post_json_or_invalid(&path, &body).await?;
            let attempts = res["ai"]["attempts"].as_array().map_or(0, Vec::len);
            let model = res["ai"]["model"].as_str().unwrap_or("?");
            let write = |document: &serde_json::Value| -> anyhow::Result<()> {
                let typed = serde_json::from_value::<rustapex_metadata::ApplicationDefinition>(
                    document.clone(),
                );
                let text = match (format, typed) {
                    (FormatArg::Yaml, Ok(definition)) => {
                        rustapex_metadata::to_string(&definition, Format::Yaml)
                            .map_err(anyhow::Error::msg)?
                    }
                    // JSON, or a last attempt that does not even fit the model.
                    _ => {
                        let mut s = serde_json::to_string_pretty(document)?;
                        s.push('\n');
                        s
                    }
                };
                match &output {
                    Some(out) => {
                        std::fs::write(out, text)
                            .with_context(|| format!("writing {}", out.display()))?;
                        eprintln!("  written to {}", out.display());
                    }
                    None => print!("{text}"),
                }
                Ok(())
            };
            if status == reqwest::StatusCode::UNPROCESSABLE_ENTITY {
                eprintln!(
                    "✘ {} ({model}, {attempts} attempt(s)); nothing was saved",
                    res["error"]["message"]
                        .as_str()
                        .unwrap_or("the draft is invalid")
                );
                for i in res["error"]["issues"].as_array().into_iter().flatten() {
                    eprintln!(
                        "  [{}] {}: {}",
                        i["kind"].as_str().unwrap_or("?"),
                        i["path"].as_str().unwrap_or(""),
                        i["message"].as_str().unwrap_or("")
                    );
                }
                if !res["document"].is_null() && output.is_some() {
                    write(&res["document"])?;
                }
                return Ok(ExitCode::FAILURE);
            }
            let slug = res["slug"].as_str().unwrap_or_default();
            if res["saved"].as_bool() == Some(true) {
                eprintln!(
                    "✔ {slug} draft r{} saved from an AI draft ({model}, {attempts} attempt(s)); review it, then publish",
                    res["version"]["revision"]
                );
                if output.is_some() {
                    write(&res["document"])?;
                }
            } else {
                eprintln!(
                    "✔ valid proposal for {slug} ({model}, {attempts} attempt(s)); not saved (add --save, or import the file)"
                );
                write(&res["document"])?;
            }
            Ok(ExitCode::SUCCESS)
        }
        AppCommand::Publish { slug, remote } => {
            let client = Client::new(&remote.url, remote.token.as_deref())?;
            let res = client
                .post_json(&format!("/api/v1/applications/{slug}/publish"), None)
                .await?;
            println!("✔ published {slug} r{}", res["version"]["revision"]);
            Ok(ExitCode::SUCCESS)
        }
        AppCommand::Rollback {
            slug,
            revision,
            remote,
        } => {
            if revision < 1 {
                bail!("revision must be positive");
            }
            let client = Client::new(&remote.url, remote.token.as_deref())?;
            let body = serde_json::json!({ "revision": revision });
            let res = client
                .post_json(
                    &format!("/api/v1/applications/{slug}/rollback"),
                    Some(&body),
                )
                .await?;
            if res["deployment"].is_object() {
                package::print_pending(&res["deployment"]);
            } else {
                println!("✔ {slug} now serves r{}", res["version"]["revision"]);
            }
            Ok(ExitCode::SUCCESS)
        }
        AppCommand::Generate {
            slug,
            datasource,
            table,
            schema,
            connection_secret,
            detail,
            remote,
        } => {
            let plain = |v: &str| {
                !v.is_empty()
                    && v.len() <= 63
                    && v.bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
            };
            if !plain(&table)
                || schema.as_deref().is_some_and(|s| !plain(s))
                || detail.as_deref().is_some_and(|d| !plain(d))
            {
                bail!("table and schema names are lowercase letters, digits and underscores");
            }
            let client = Client::new(&remote.url, remote.token.as_deref())?;
            let mut body = serde_json::json!({ "datasource": datasource, "table": table });
            if let Some(schema) = schema {
                body["schema"] = schema.into();
            }
            if let Some(secret) = connection_secret {
                body["connection_secret"] = secret.into();
            }
            if let Some(detail) = detail {
                body["detail"] = detail.into();
            }
            let res = client
                .post_json(
                    &format!("/api/v1/applications/{slug}/generate"),
                    Some(&body),
                )
                .await?;
            println!(
                "✔ {slug} draft r{}: report page `{}`, form page `{}`",
                res["version"]["revision"],
                res["report_page"].as_str().unwrap_or_default(),
                res["form_page"].as_str().unwrap_or_default()
            );
            if let Some(region) = res["detail_region"].as_str() {
                println!("  the form page lists the record's detail rows in `{region}`");
            }
            for skipped in res["skipped"].as_array().into_iter().flatten() {
                println!("  skipped {}", skipped.as_str().unwrap_or_default());
            }
            Ok(ExitCode::SUCCESS)
        }
        AppCommand::Roles { slug, remote } => {
            let client = Client::new(&remote.url, remote.token.as_deref())?;
            let body = client
                .get_json(&format!("/api/v1/applications/{slug}/roles"))
                .await?;
            let roles = body["roles"].as_array().cloned().unwrap_or_default();
            if roles.is_empty() {
                println!("{slug} declares no roles");
            }
            for r in roles {
                let users: Vec<&str> = r["users"]
                    .as_array()
                    .map(|u| u.iter().filter_map(Value::as_str).collect())
                    .unwrap_or_default();
                println!(
                    "{:<24} {:<8} {}",
                    r["name"].as_str().unwrap_or("?"),
                    r["status"].as_str().unwrap_or("?"),
                    if users.is_empty() {
                        "-".to_owned()
                    } else {
                        users.join(", ")
                    }
                );
            }
            Ok(ExitCode::SUCCESS)
        }
        AppCommand::Assign {
            slug,
            role,
            username,
            remote,
        } => {
            let client = Client::new(&remote.url, remote.token.as_deref())?;
            client.put(&role_path(&slug, &role, &username)).await?;
            println!("✔ {username} has role {role} in {slug}");
            Ok(ExitCode::SUCCESS)
        }
        AppCommand::Unassign {
            slug,
            role,
            username,
            remote,
        } => {
            let client = Client::new(&remote.url, remote.token.as_deref())?;
            client.delete(&role_path(&slug, &role, &username)).await?;
            println!(
                "✔ {username} no longer has role {role} in {slug} (effective on their next request)"
            );
            Ok(ExitCode::SUCCESS)
        }
        AppCommand::Attributes { slug, remote } => {
            let client = Client::new(&remote.url, remote.token.as_deref())?;
            let body = client
                .get_json(&format!("/api/v1/applications/{slug}/attributes"))
                .await?;
            let texts = |v: &Value| {
                v.as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(Value::as_str)
                            .collect::<Vec<_>>()
                            .join(", ")
                    })
                    .unwrap_or_default()
            };
            let declared = texts(&body["declared"]);
            println!(
                "{slug} declares {}",
                if declared.is_empty() {
                    "no attributes"
                } else {
                    &declared
                }
            );
            for a in body["attributes"].as_array().into_iter().flatten() {
                println!(
                    "{:<24} {:<24} {}",
                    a["username"].as_str().unwrap_or("?"),
                    a["name"].as_str().unwrap_or("?"),
                    texts(&a["values"])
                );
            }
            Ok(ExitCode::SUCCESS)
        }
        AppCommand::SetAttribute {
            slug,
            username,
            name,
            values,
            remote,
        } => {
            let client = Client::new(&remote.url, remote.token.as_deref())?;
            let path = format!("/api/v1/applications/{slug}/attributes/{name}/users/{username}");
            if values.is_empty() {
                client.delete(&path).await?;
                println!("✔ {username} has no {name} in {slug} (effective on their next request)");
            } else {
                client
                    .put_json(&path, &serde_json::json!({ "values": values }))
                    .await?;
                println!(
                    "✔ {username} has {name} = {} in {slug} (effective on their next request)",
                    values.join(", ")
                );
            }
            Ok(ExitCode::SUCCESS)
        }
    }
}

fn role_path(slug: &str, role: &str, username: &str) -> String {
    format!(
        "/api/v1/applications/{}/roles/{}/users/{}",
        client::encode(slug),
        client::encode(role),
        client::encode(username)
    )
}

/// `RUSTAPEX_METRICS_BIND`: empty serves no metrics, anything else must be `host:port`.
/// The file store from `RUSTAPEX_STORAGE` and friends (E06-015).
fn file_store(args: &FileArgs) -> anyhow::Result<rustapex_server::files::FileStore> {
    use std::sync::Arc;

    use rustapex_storage::{
        ClamdScanner, LinkSigner, LocalStorage, NoScanner, S3Config, S3Storage,
    };
    let storage: Arc<dyn rustapex_storage::Storage> = match args.storage {
        StorageArg::Local => Arc::new(LocalStorage::new(&args.storage_path)),
        StorageArg::S3 => {
            let need = |v: &Option<String>, name: &str| {
                v.clone()
                    .filter(|s| !s.trim().is_empty())
                    .ok_or_else(|| anyhow::anyhow!("RUSTAPEX_STORAGE=s3 needs {name}"))
            };
            Arc::new(S3Storage::new(S3Config {
                endpoint: need(&args.s3_endpoint, "RUSTAPEX_S3_ENDPOINT")?,
                bucket: need(&args.s3_bucket, "RUSTAPEX_S3_BUCKET")?,
                region: args.s3_region.clone(),
                access_key_id: need(&args.s3_access_key_id, "RUSTAPEX_S3_ACCESS_KEY_ID")?,
                secret_access_key: need(
                    &args.s3_secret_access_key,
                    "RUSTAPEX_S3_SECRET_ACCESS_KEY",
                )?,
                path_style: args.s3_path_style,
                prefix: args.s3_prefix.clone(),
            })?)
        }
    };
    let scanner: Arc<dyn rustapex_storage::Scanner> =
        match args.clamav_addr.as_deref().map(str::trim) {
            Some(addr) if !addr.is_empty() => Arc::new(ClamdScanner::new(addr)),
            _ => Arc::new(NoScanner),
        };
    let ttl = std::time::Duration::from_secs(args.file_link_ttl_seconds.clamp(30, 24 * 3600));
    let signer = match args.file_link_secret.as_deref().filter(|s| !s.is_empty()) {
        Some(secret) => LinkSigner::new(secret.as_bytes(), ttl)?,
        None => {
            tracing::warn!(
                "RUSTAPEX_FILE_LINK_SECRET is not set: download links work on this replica only"
            );
            LinkSigner::random(ttl)
        }
    };
    if args.upload_max_bytes == 0 {
        anyhow::bail!("RUSTAPEX_UPLOAD_MAX_BYTES must be more than 0");
    }
    Ok(rustapex_server::files::FileStore::new(
        storage,
        scanner,
        signer,
        args.upload_max_bytes,
    ))
}

fn metrics_bind(value: &str) -> anyhow::Result<Option<SocketAddr>> {
    let value = value.trim();
    if value.is_empty() {
        return Ok(None);
    }
    value.parse().map(Some).with_context(|| {
        format!("RUSTAPEX_METRICS_BIND: `{value}` is not an address like 0.0.0.0:9464")
    })
}

/// Email settings from the environment: none without an SMTP URL; an SMTP URL needs a sender.
fn mail_config(
    url: Option<String>,
    username: Option<String>,
    password: Option<String>,
    from: Option<String>,
) -> anyhow::Result<Option<rustapex_mail::MailConfig>> {
    let blank = |v: Option<String>| v.filter(|s| !s.trim().is_empty());
    let Some(smtp_url) = blank(url) else {
        return Ok(None);
    };
    let from = blank(from).ok_or_else(|| {
        anyhow::anyhow!("RUSTAPEX_SMTP_URL is set but RUSTAPEX_MAIL_FROM (the sender) is not")
    })?;
    Ok(Some(rustapex_mail::MailConfig {
        smtp_url,
        from,
        username: blank(username),
        password: blank(password),
    }))
}

/// Outbound request settings (E11-003): comma-separated host lists and a timeout of 1–60 s.
fn outbound_policy(
    allowed_hosts: &str,
    private_hosts: &str,
    timeout_seconds: u64,
) -> anyhow::Result<rustapex_outbound::OutboundPolicy> {
    if !(1..=60).contains(&timeout_seconds) {
        anyhow::bail!("RUSTAPEX_OUTBOUND_TIMEOUT_SECONDS must be between 1 and 60");
    }
    let list = |s: &str| s.split(',').map(str::to_owned).collect::<Vec<_>>();
    let policy = rustapex_outbound::OutboundPolicy::new(list(allowed_hosts), list(private_hosts))
        .context("RUSTAPEX_OUTBOUND_ALLOWED_HOSTS / RUSTAPEX_OUTBOUND_PRIVATE_HOSTS")?;
    Ok(policy.with_timeout(std::time::Duration::from_secs(timeout_seconds)))
}

/// The AI provider of the server settings; `None` when AI is off.
fn ai_provider(args: &AiArgs) -> anyhow::Result<Option<std::sync::Arc<dyn rustapex_ai::Provider>>> {
    if !(10..=1800).contains(&args.ai_timeout_seconds) {
        anyhow::bail!("RUSTAPEX_AI_TIMEOUT_SECONDS must be between 10 and 1800");
    }
    let settings = rustapex_ai::Settings {
        kind: args.ai_provider.parse()?,
        model: args.ai_model.clone(),
        effort: args.ai_effort.clone(),
        base_url: args.ai_base_url.clone(),
        timeout: std::time::Duration::from_secs(args.ai_timeout_seconds),
    };
    Ok(rustapex_ai::provider(
        &settings,
        args.ai_api_key.as_deref(),
    )?)
}

/// The web app's public address: http(s), without a trailing slash.
fn public_url(url: Option<String>) -> anyhow::Result<Option<String>> {
    match url.filter(|s| !s.trim().is_empty()) {
        None => Ok(None),
        Some(u) if u.starts_with("https://") || u.starts_with("http://") => {
            Ok(Some(u.trim_end_matches('/').to_owned()))
        }
        Some(u) => anyhow::bail!("RUSTAPEX_PUBLIC_URL `{u}` must start with https:// or http://"),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn metrics_bind_is_off_when_empty_and_checked_otherwise() {
        assert_eq!(super::metrics_bind("").unwrap(), None);
        assert_eq!(super::metrics_bind("  ").unwrap(), None);
        assert_eq!(
            super::metrics_bind("0.0.0.0:9464").unwrap(),
            Some("0.0.0.0:9464".parse().unwrap())
        );
        assert!(super::metrics_bind("localhost").is_err());
        assert!(super::metrics_bind("0.0.0.0:99999").is_err());
    }

    #[test]
    fn ai_settings_are_checked() {
        let args = |provider: &str, base: &str, model: &str, timeout: u64| super::AiArgs {
            ai_provider: provider.to_owned(),
            ai_model: model.to_owned(),
            ai_effort: "medium".to_owned(),
            ai_base_url: base.to_owned(),
            ai_api_key: None,
            ai_timeout_seconds: timeout,
        };
        assert!(
            super::ai_provider(&args("off", "", "", 300))
                .unwrap()
                .is_none()
        );
        let local =
            super::ai_provider(&args("openai", "http://localhost:11434/v1", "llama3.3", 60))
                .unwrap()
                .unwrap();
        assert_eq!((local.name(), local.model()), ("openai", "llama3.3"));
        assert!(super::ai_provider(&args("openai", "", "llama3.3", 60)).is_err());
        assert!(super::ai_provider(&args("openai", "http://x/v1", "", 60)).is_err());
        assert!(super::ai_provider(&args("gemini", "", "", 60)).is_err());
        assert!(super::ai_provider(&args("off", "", "", 5)).is_err());
    }

    #[test]
    fn outbound_settings_are_checked() {
        let p = super::outbound_policy("", "", 10).unwrap();
        assert!(p.allowed_hosts().is_empty() && p.private_hosts().is_empty());
        let p =
            super::outbound_policy(" hooks.example.com, *.partner.test ", "receiver", 5).unwrap();
        assert_eq!(p.allowed_hosts(), ["hooks.example.com", "*.partner.test"]);
        assert_eq!(p.private_hosts(), ["receiver"]);
        assert_eq!(p.timeout(), std::time::Duration::from_secs(5));
        assert!(super::outbound_policy("https://x.test", "", 10).is_err());
        assert!(super::outbound_policy("", "", 0).is_err());
        assert!(super::outbound_policy("", "", 61).is_err());
    }

    #[test]
    fn email_settings_need_a_sender_and_links_need_http() {
        let some = |v: &str| Some(v.to_owned());
        assert!(
            super::mail_config(None, None, None, None)
                .unwrap()
                .is_none()
        );
        assert!(
            super::mail_config(some("  "), None, None, some("a@b.c"))
                .unwrap()
                .is_none()
        );
        let c = super::mail_config(
            some("smtp://smtp.gmail.com:587?tls=required"),
            some("iwan@example.com"),
            some("pw"),
            some("RustAPEX <iwan@example.com>"),
        )
        .unwrap()
        .unwrap();
        assert_eq!(c.username.as_deref(), Some("iwan@example.com"));
        assert!(super::mail_config(some("smtp://mailpit:1025"), None, None, None).is_err());
        assert!(
            super::mail_config(
                some("smtp://mailpit:1025"),
                some(""),
                some(""),
                some("a@b.c")
            )
            .unwrap()
            .unwrap()
            .username
            .is_none()
        );
        assert_eq!(
            super::public_url(some("https://apps.example.com/"))
                .unwrap()
                .as_deref(),
            Some("https://apps.example.com")
        );
        assert!(super::public_url(some("")).unwrap().is_none());
        assert!(super::public_url(some("apps.example.com")).is_err());
    }

    use super::{bootstrap_admin, bootstrap_api_token};

    #[test]
    fn bootstrap_api_token_is_validated_without_echo() {
        assert!(bootstrap_api_token(None).unwrap().is_none());
        assert!(bootstrap_api_token(Some("")).unwrap().is_none());
        let good = format!("rpx_{}", "ab".repeat(32));
        assert!(bootstrap_api_token(Some(&good)).unwrap().is_some());
        let err = bootstrap_api_token(Some("not-a-secret-token-value")).unwrap_err();
        assert!(!err.to_string().contains("not-a-secret-token-value"));
    }

    fn s(v: &str) -> Option<String> {
        Some(v.to_owned())
    }

    #[test]
    fn bootstrap_unset_or_empty_is_not_configured() {
        assert!(bootstrap_admin(None, None).unwrap().is_none());
        assert!(bootstrap_admin(s(""), s("")).unwrap().is_none());
        // `.env.example` ships a username with an empty password.
        assert!(bootstrap_admin(s("admin"), s("")).unwrap().is_none());
        assert!(bootstrap_admin(s("admin"), None).unwrap().is_none());
    }

    #[test]
    fn bootstrap_password_without_username_is_rejected() {
        let err = bootstrap_admin(s(" "), s("a-long-enough-password")).unwrap_err();
        assert!(!err.to_string().contains("a-long-enough-password"));
        assert!(bootstrap_admin(None, s("x")).is_err());
    }

    #[test]
    fn bootstrap_configured() {
        let b = bootstrap_admin(s("admin"), s("a-long-enough-password"))
            .unwrap()
            .unwrap();
        assert_eq!(b.username, "admin");
    }
}
