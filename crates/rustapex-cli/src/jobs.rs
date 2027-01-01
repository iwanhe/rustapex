//! `rustapex jobs`: read background jobs and queue a dead one again through the API (E02-008,
//! ADR-0049). Reading needs `apps:read`; `requeue` needs `apps:write` and `jobs:manage`
//! (ADMIN), and is audited.

use clap::Subcommand;
use serde_json::{Value, json};

use crate::RemoteArgs;
use crate::client::{Client, encode};

#[derive(Debug, Subcommand)]
pub enum JobsCommand {
    /// List the newest jobs, optionally of one status, kind or application.
    List {
        /// queued, running, succeeded or dead.
        #[arg(long)]
        status: Option<String>,
        /// A job kind, e.g. `app.job` or `plugin.invoke`.
        #[arg(long)]
        kind: Option<String>,
        /// Only the jobs of this application (slug).
        #[arg(long)]
        application: Option<String>,
        #[arg(long, default_value_t = 50)]
        limit: i64,
        #[command(flatten)]
        remote: RemoteArgs,
    },
    /// Show a job and its trail.
    Show {
        id: String,
        #[command(flatten)]
        remote: RemoteArgs,
    },
    /// Queue a dead job again: due now, its attempts counted afresh.
    Requeue {
        id: String,
        /// Attempts for the new run (1–100); default: the job's old budget.
        #[arg(long)]
        max_attempts: Option<i32>,
        #[command(flatten)]
        remote: RemoteArgs,
    },
}

const JOBS: &str = "/api/v1/jobs";

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or("-")
}

fn print_job(j: &Value) {
    println!(
        "{}  {:<9} {:<28} attempts {}/{}  {}{}",
        text(j, "id"),
        text(j, "status"),
        text(j, "kind"),
        j["attempts"].as_i64().unwrap_or(0),
        j["max_attempts"].as_i64().unwrap_or(0),
        text(j, "created_at"),
        j["last_error"]
            .as_str()
            .map(|e| format!("  error: {e}"))
            .unwrap_or_default(),
    );
}

/// The query string of `jobs list`.
fn list_query(
    status: Option<&str>,
    kind: Option<&str>,
    application: Option<&str>,
    limit: i64,
) -> String {
    let mut q = vec![format!("limit={limit}")];
    for (name, value) in [
        ("status", status),
        ("kind", kind),
        ("application", application),
    ] {
        if let Some(v) = value {
            q.push(format!("{name}={}", encode(v)));
        }
    }
    format!("{JOBS}?{}", q.join("&"))
}

pub async fn run(cmd: JobsCommand) -> anyhow::Result<()> {
    match cmd {
        JobsCommand::List {
            status,
            kind,
            application,
            limit,
            remote,
        } => {
            let client = Client::new(&remote.url, remote.token.as_deref())?;
            let body = client
                .get_json(&list_query(
                    status.as_deref(),
                    kind.as_deref(),
                    application.as_deref(),
                    limit,
                ))
                .await?;
            let jobs = body["jobs"].as_array().cloned().unwrap_or_default();
            if jobs.is_empty() {
                println!("no jobs");
            }
            jobs.iter().for_each(print_job);
        }
        JobsCommand::Show { id, remote } => {
            let client = Client::new(&remote.url, remote.token.as_deref())?;
            let body = client.get_json(&format!("{JOBS}/{}", encode(&id))).await?;
            print_job(&body["job"]);
            println!("  payload {}", body["job"]["payload"]);
            for e in body["events"].as_array().cloned().unwrap_or_default() {
                println!(
                    "  {}  attempt {}  {:<9} {}{}",
                    text(&e, "created_at"),
                    e["attempt"].as_i64().unwrap_or(0),
                    text(&e, "event"),
                    e["worker"].as_str().unwrap_or(""),
                    e["error"]
                        .as_str()
                        .map(|m| format!("  {m}"))
                        .unwrap_or_default(),
                );
            }
        }
        JobsCommand::Requeue {
            id,
            max_attempts,
            remote,
        } => {
            let client = Client::new(&remote.url, remote.token.as_deref())?;
            let body = max_attempts.map(|n| json!({ "max_attempts": n }));
            let reply = client
                .post_json(&format!("{JOBS}/{}/requeue", encode(&id)), body.as_ref())
                .await?;
            print_job(&reply["job"]);
            println!("queued again");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_query_encodes_its_filters() {
        assert_eq!(list_query(None, None, None, 50), "/api/v1/jobs?limit=50");
        assert_eq!(
            list_query(Some("dead"), Some("app.job"), Some("purchase-request"), 10),
            "/api/v1/jobs?limit=10&status=dead&kind=app.job&application=purchase-request"
        );
    }
}
