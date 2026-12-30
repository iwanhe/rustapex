//! `rustapex plugin`: install and manage action plugins through the API (E12-001). Listing
//! needs `apps:read`; everything else `plugins:manage` (ADMIN).

use std::path::PathBuf;

use anyhow::Context as _;
use clap::Subcommand;
use rustapex_metadata::Format;
use serde_json::{Value, json};

use crate::RemoteArgs;
use crate::client::{Client, encode};

#[derive(Debug, Subcommand)]
pub enum PluginCommand {
    /// List the installed plugins.
    List {
        #[command(flatten)]
        remote: RemoteArgs,
    },
    /// Show a plugin with its actions and permissions.
    Show {
        id: String,
        #[command(flatten)]
        remote: RemoteArgs,
    },
    /// Install a plugin from its manifest (YAML or JSON). Prints its signing secret once.
    Install {
        /// The manifest file (`plugin.yaml`).
        manifest: PathBuf,
        /// Where the server sends the plugin's requests; on a host the manifest declares.
        #[arg(long)]
        endpoint: String,
        /// Permission to grant (repeatable): outbound_http, item_values, user_identity. Only
        /// what the manifest declares; `outbound_http` is needed for the plugin to be called.
        #[arg(long = "grant", required = true)]
        grant: Vec<String>,
        /// Install it disabled.
        #[arg(long)]
        disabled: bool,
        #[command(flatten)]
        remote: RemoteArgs,
    },
    /// Upgrade a plugin to a new manifest, or change its endpoint or granted permissions.
    Update {
        id: String,
        /// A new manifest for the same plugin id.
        #[arg(long)]
        manifest: Option<PathBuf>,
        #[arg(long)]
        endpoint: Option<String>,
        /// The permissions granted from now on (repeatable; replaces the current grant).
        #[arg(long = "grant")]
        grant: Vec<String>,
        #[command(flatten)]
        remote: RemoteArgs,
    },
    /// Start calling a plugin again.
    Enable {
        id: String,
        #[command(flatten)]
        remote: RemoteArgs,
    },
    /// Stop calling a plugin; queued invocations are skipped.
    Disable {
        id: String,
        #[command(flatten)]
        remote: RemoteArgs,
    },
    /// Uninstall a plugin; its invocations are kept.
    Remove {
        id: String,
        #[command(flatten)]
        remote: RemoteArgs,
    },
    /// Replace a plugin's signing secret. Prints the new secret once.
    RotateSecret {
        id: String,
        #[command(flatten)]
        remote: RemoteArgs,
    },
    /// Show a plugin's latest invocations.
    Invocations {
        id: String,
        #[arg(long, default_value_t = 20)]
        limit: i64,
        #[command(flatten)]
        remote: RemoteArgs,
    },
}

const PLUGINS: &str = "/api/v1/plugins";

fn path(id: &str) -> String {
    format!("{PLUGINS}/{}", encode(id))
}

fn read_manifest(file: &PathBuf) -> anyhow::Result<Value> {
    let text =
        std::fs::read_to_string(file).with_context(|| format!("reading {}", file.display()))?;
    rustapex_metadata::parse(&text, Format::Yaml)
        .map_err(|e| anyhow::anyhow!("{}: {e}", file.display()))
}

fn names(v: &Value) -> String {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default()
}

fn print_plugin(p: &Value) {
    println!(
        "{} {}  {:<8} {}  granted [{}]",
        p["id"].as_str().unwrap_or("?"),
        p["version"].as_str().unwrap_or("?"),
        if p["enabled"].as_bool().unwrap_or(false) {
            "enabled"
        } else {
            "disabled"
        },
        p["endpoint"].as_str().unwrap_or("?"),
        names(&p["granted"]),
    );
}

async fn set_enabled(id: &str, remote: &RemoteArgs, enabled: bool) -> anyhow::Result<()> {
    let client = Client::new(&remote.url, remote.token.as_deref())?;
    let body = client
        .patch_json(&path(id), &json!({ "enabled": enabled }))
        .await?;
    print_plugin(&body["plugin"]);
    Ok(())
}

pub async fn run(cmd: PluginCommand) -> anyhow::Result<()> {
    match cmd {
        PluginCommand::List { remote } => {
            let client = Client::new(&remote.url, remote.token.as_deref())?;
            let body = client.get_json(PLUGINS).await?;
            let plugins = body["plugins"].as_array().cloned().unwrap_or_default();
            if plugins.is_empty() {
                println!("no plugins are installed");
            }
            plugins.iter().for_each(print_plugin);
        }
        PluginCommand::Show { id, remote } => {
            let client = Client::new(&remote.url, remote.token.as_deref())?;
            let body = client.get_json(&path(&id)).await?;
            let p = &body["plugin"];
            print_plugin(p);
            println!("  declares [{}]", names(&p["manifest"]["permissions"]));
            for a in p["manifest"]["actions"]
                .as_array()
                .cloned()
                .unwrap_or_default()
            {
                let inputs: Vec<String> = a["inputs"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default()
                    .iter()
                    .map(|i| {
                        format!(
                            "{}: {}{}",
                            i["name"].as_str().unwrap_or("?"),
                            i["type"].as_str().unwrap_or("?"),
                            if i["required"].as_bool().unwrap_or(false) {
                                " (required)"
                            } else {
                                ""
                            }
                        )
                    })
                    .collect();
                println!(
                    "  action {}  {}  ({})",
                    a["id"].as_str().unwrap_or("?"),
                    a["name"].as_str().unwrap_or(""),
                    inputs.join(", ")
                );
            }
        }
        PluginCommand::Install {
            manifest,
            endpoint,
            grant,
            disabled,
            remote,
        } => {
            let manifest = read_manifest(&manifest)?;
            let client = Client::new(&remote.url, remote.token.as_deref())?;
            let body = client
                .post_json(
                    PLUGINS,
                    Some(&json!({
                        "manifest": manifest,
                        "endpoint": endpoint,
                        "grant": grant,
                        "enabled": !disabled,
                    })),
                )
                .await?;
            print_plugin(&body["plugin"]);
            println!(
                "signing secret (shown once): {}",
                body["secret"].as_str().unwrap_or("?")
            );
        }
        PluginCommand::Update {
            id,
            manifest,
            endpoint,
            grant,
            remote,
        } => {
            let mut patch = serde_json::Map::new();
            if let Some(file) = &manifest {
                patch.insert("manifest".to_owned(), read_manifest(file)?);
            }
            if let Some(e) = endpoint {
                patch.insert("endpoint".to_owned(), json!(e));
            }
            if !grant.is_empty() {
                patch.insert("grant".to_owned(), json!(grant));
            }
            if patch.is_empty() {
                anyhow::bail!("nothing to change: give --manifest, --endpoint or --grant");
            }
            let client = Client::new(&remote.url, remote.token.as_deref())?;
            let body = client.patch_json(&path(&id), &Value::Object(patch)).await?;
            print_plugin(&body["plugin"]);
        }
        PluginCommand::Enable { id, remote } => set_enabled(&id, &remote, true).await?,
        PluginCommand::Disable { id, remote } => set_enabled(&id, &remote, false).await?,
        PluginCommand::Remove { id, remote } => {
            let client = Client::new(&remote.url, remote.token.as_deref())?;
            client.delete(&path(&id)).await?;
            println!("✔ plugin {id} uninstalled");
        }
        PluginCommand::RotateSecret { id, remote } => {
            let client = Client::new(&remote.url, remote.token.as_deref())?;
            let body = client
                .post_json(&format!("{}/rotate-secret", path(&id)), None)
                .await?;
            println!(
                "new signing secret (shown once): {}",
                body["secret"].as_str().unwrap_or("?")
            );
        }
        PluginCommand::Invocations { id, limit, remote } => {
            let client = Client::new(&remote.url, remote.token.as_deref())?;
            let body = client
                .get_json(&format!("{}/invocations?limit={limit}", path(&id)))
                .await?;
            for i in body["invocations"].as_array().cloned().unwrap_or_default() {
                println!(
                    "{}  {:<20} {:<9} attempts={} {}",
                    i["created_at"].as_str().unwrap_or("?"),
                    i["action"].as_str().unwrap_or("?"),
                    i["status"].as_str().unwrap_or("?"),
                    i["attempts"],
                    i["last_error"].as_str().unwrap_or("")
                );
            }
        }
    }
    Ok(())
}
