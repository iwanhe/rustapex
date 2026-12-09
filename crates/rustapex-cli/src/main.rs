//! `rustapex` — one binary for the server, migrations and metadata tooling.

mod client;

use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Context as _, bail};
use clap::{Args, Parser, Subcommand, ValueEnum};
use rustapex_metadata::Format;
use rustapex_server::{AdminToken, LogFormat, ServerConfig};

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
    /// Run the HTTP server (platform API, runtime API, probes).
    Server(ServerArgs),
    /// Platform database operations.
    #[command(subcommand)]
    Db(DbCommand),
    /// Application metadata operations.
    #[command(subcommand)]
    App(AppCommand),
    /// Platform user administration (direct database access).
    #[command(subcommand)]
    User(UserCommand),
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
    /// Bearer token protecting the platform API (min. 32 chars). Unset = API disabled.
    #[arg(long, env = "RUSTAPEX_ADMIN_TOKEN", hide_env_values = true)]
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

#[derive(Debug, Subcommand)]
enum DbCommand {
    /// Apply pending platform migrations.
    Migrate {
        #[arg(long, env = "DATABASE_URL", hide_env_values = true)]
        database_url: String,
    },
}

#[derive(Debug, Args)]
struct RemoteArgs {
    /// Base URL of the RustAPEX server.
    #[arg(long, env = "RUSTAPEX_URL", default_value = "http://localhost:8080")]
    url: String,
    /// Admin token for the platform API.
    #[arg(long, env = "RUSTAPEX_ADMIN_TOKEN", hide_env_values = true)]
    token: Option<String>,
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
            rustapex_server::init_tracing(log_format);
            let admin_token = args
                .admin_token
                .filter(|t| !t.is_empty())
                .map(AdminToken::new)
                .transpose()
                .map_err(anyhow::Error::msg)?;
            rustapex_server::serve(ServerConfig {
                bind: args.bind,
                database_url: args.database_url,
                migrate: args.migrate,
                admin_token,
                log_format,
                bootstrap_admin: bootstrap_admin(
                    args.bootstrap_admin_username,
                    args.bootstrap_admin_password,
                )?,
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

/// Actor recorded in the audit trail for CLI user administration.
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

async fn user(cmd: UserCommand) -> anyhow::Result<ExitCode> {
    use rustapex_auth::{NewUser, SessionConfig, SessionStore, UserStatus, UserStore};
    let db_url = match &cmd {
        UserCommand::Create { db, .. }
        | UserCommand::List { db }
        | UserCommand::Disable { db, .. }
        | UserCommand::Enable { db, .. }
        | UserCommand::ResetPassword { db, .. }
        | UserCommand::SignOut { db, .. } => db.database_url.clone(),
    };
    let pool = rustapex_db_postgres::connect(&db_url, &Default::default()).await?;
    let users = UserStore::new(pool.clone());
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
            for u in users.list().await? {
                let last = u
                    .last_login_at
                    .map_or_else(|| "never".to_owned(), |t| t.to_string());
                println!(
                    "{:<24} {:<9} {:<32} last login {last}",
                    u.username,
                    format!("{:?}", u.status).to_lowercase(),
                    u.email.unwrap_or_default()
                );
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
            println!("✔ {slug} now serves r{}", res["version"]["revision"]);
            Ok(ExitCode::SUCCESS)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::bootstrap_admin;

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
