//! Installed plugins and their invocations in PostgreSQL.

use std::collections::{BTreeSet, HashMap};

use rustapex_auth::AuditActor;
use rustapex_jobs::NewJob;
use rustapex_outbound::{OutboundPolicy, host_matches};
use serde::{Deserialize, Serialize};
use serde_json::{Value as Json, json};
use sqlx::postgres::PgRow;
use sqlx::{PgPool, Postgres, Row, Transaction};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::manifest::{Manifest, PluginPermission};
use crate::{INVOCATION_ATTEMPTS, INVOKE_JOB, MAX_PLUGINS, PluginError};

const MAX_URL_CHARS: usize = 2000;
const PLUGIN_COLUMNS: &str =
    "id, name, version, manifest, endpoint, granted, enabled, installed_by, created_at, updated_at";
const INVOCATION_COLUMNS: &str = "id, plugin_id, action, page_id, status, attempts, \
     response_status, last_error, payload, created_by, created_at, delivered_at";

/// An installed plugin, without its secret.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Plugin {
    pub id: String,
    pub name: String,
    pub version: String,
    pub manifest: Manifest,
    pub endpoint: String,
    /// The permissions an administrator granted: a subset of what the manifest declares.
    pub granted: Vec<PluginPermission>,
    pub enabled: bool,
    pub installed_by: String,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}

impl Plugin {
    #[must_use]
    pub fn has(&self, permission: PluginPermission) -> bool {
        self.granted.contains(&permission)
    }
}

/// An install request: the manifest, where the plugin listens, and what is granted.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Install {
    pub manifest: Json,
    pub endpoint: String,
    /// Permissions granted, by name. Each must be declared by the manifest; `outbound_http`
    /// is needed for the plugin to be called at all.
    pub grant: Vec<String>,
    #[serde(default)]
    pub enabled: Option<bool>,
}

/// A change to an installed plugin; absent fields stay as they are. A new manifest upgrades
/// (or downgrades) it; permissions it no longer declares are no longer granted.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PluginPatch {
    pub manifest: Option<Json>,
    pub endpoint: Option<String>,
    pub grant: Option<Vec<String>>,
    pub enabled: Option<bool>,
}

/// One run of a plugin action.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Invocation {
    pub id: Uuid,
    pub plugin_id: String,
    pub action: String,
    pub page_id: String,
    /// `pending`, `delivered`, `failed` (the latest attempt failed; retries continue while its
    /// job lives), `refused` (a permission it needs is no longer granted, or the endpoint is
    /// refused) or `skipped` (the plugin was disabled or removed).
    pub status: String,
    pub attempts: i32,
    pub response_status: Option<i32>,
    pub last_error: Option<String>,
    pub payload: Json,
    pub created_by: String,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    pub delivered_at: Option<OffsetDateTime>,
}

/// An invocation to queue: the request body is fixed now, so retries send the same bytes.
#[derive(Debug, Clone)]
pub struct NewInvocation {
    pub plugin_id: String,
    pub action: String,
    pub application_id: Uuid,
    pub page_id: String,
    /// The request body (`{type, timestamp, data}`), without the invocation id, which is
    /// added as `data.invocation_id`.
    pub payload: Json,
    pub created_by: String,
    /// The permissions this payload relies on (checked again before it is sent).
    pub needs: BTreeSet<PluginPermission>,
}

/// What an invocation job sends.
#[derive(Debug, Clone)]
pub struct Outgoing {
    pub invocation_id: Uuid,
    pub url: String,
    pub secret: String,
    /// The JSON body, byte for byte as signed.
    pub body: Vec<u8>,
}

/// Installed plugins and the queue of their invocations.
#[derive(Debug, Clone)]
pub struct PluginStore {
    pool: PgPool,
    policy: OutboundPolicy,
    server_version: semver::Version,
}

fn granted_of(raw: &[String]) -> Vec<PluginPermission> {
    raw.iter()
        .filter_map(|s| PluginPermission::parse(s))
        .collect()
}

fn plugin(r: &PgRow) -> Result<Plugin, PluginError> {
    let manifest: Json = r.try_get("manifest")?;
    let granted: Vec<String> = r.try_get("granted")?;
    Ok(Plugin {
        id: r.try_get("id")?,
        name: r.try_get("name")?,
        version: r.try_get("version")?,
        manifest: Manifest::from_json(&manifest).map_err(PluginError::Invalid)?,
        endpoint: r.try_get("endpoint")?,
        granted: granted_of(&granted),
        enabled: r.try_get("enabled")?,
        installed_by: r.try_get("installed_by")?,
        created_at: r.try_get("created_at")?,
        updated_at: r.try_get("updated_at")?,
    })
}

fn invocation(r: &PgRow) -> Result<Invocation, sqlx::Error> {
    Ok(Invocation {
        id: r.try_get("id")?,
        plugin_id: r.try_get("plugin_id")?,
        action: r.try_get("action")?,
        page_id: r.try_get("page_id")?,
        status: r.try_get("status")?,
        attempts: r.try_get("attempts")?,
        response_status: r.try_get("response_status")?,
        last_error: r.try_get("last_error")?,
        payload: r.try_get("payload")?,
        created_by: r.try_get("created_by")?,
        created_at: r.try_get("created_at")?,
        delivered_at: r.try_get("delivered_at")?,
    })
}

/// What an audit row records about a plugin: never the secret.
fn audited(p: &Plugin) -> Json {
    json!({
        "version": p.version,
        "endpoint": p.endpoint,
        "declared": p.manifest.permissions,
        "granted": p.granted,
        "enabled": p.enabled,
    })
}

async fn audit(
    tx: &mut Transaction<'_, Postgres>,
    actor: &AuditActor,
    action: &str,
    plugin_id: &str,
    old: Option<Json>,
    new: Option<Json>,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "insert into audit_logs
            (id, actor, actor_id, action, object_type, object_id, old_data, new_data,
             ip_address, correlation_id)
         values ($1, $2, $3, $4, 'plugin', $5, $6, $7, $8::inet, $9)",
    )
    .bind(rustapex_core::new_id())
    .bind(&actor.name)
    .bind(actor.id)
    .bind(action)
    .bind(plugin_id)
    .bind(old)
    .bind(new)
    .bind(actor.ip_address.as_deref())
    .bind(actor.correlation_id.as_deref())
    .execute(&mut **tx)
    .await?;
    Ok(())
}

impl PluginStore {
    /// `server_version` is checked against each manifest's `rustapex` requirement.
    #[must_use]
    pub fn new(pool: PgPool, policy: OutboundPolicy, server_version: semver::Version) -> Self {
        Self {
            pool,
            policy,
            server_version,
        }
    }

    fn manifest(&self, value: &Json) -> Result<Manifest, PluginError> {
        let manifest = Manifest::from_json(value).map_err(PluginError::Invalid)?;
        manifest
            .check(&self.server_version)
            .map_err(|issues| PluginError::Invalid(format!("manifest: {}", issues.join("; "))))?;
        Ok(manifest)
    }

    /// The endpoint, if the outbound policy allows it and it is on a host the manifest declares.
    fn endpoint(&self, manifest: &Manifest, raw: &str) -> Result<String, PluginError> {
        let url = raw.trim();
        if url.chars().count() > MAX_URL_CHARS {
            return Err(PluginError::Invalid(format!(
                "endpoint must be at most {MAX_URL_CHARS} characters"
            )));
        }
        let checked = self
            .policy
            .check_url(url)
            .map_err(|e| PluginError::Invalid(format!("endpoint: {e}")))?;
        if !manifest
            .host_patterns()
            .iter()
            .any(|p| host_matches(p, checked.host()))
        {
            return Err(PluginError::Invalid(format!(
                "endpoint: {} is not one of the hosts the manifest declares ({})",
                checked.host(),
                manifest.hosts.join(", ")
            )));
        }
        Ok(url.to_owned())
    }

    /// The granted permissions: declared by the manifest, `outbound_http` among them.
    fn grant(manifest: &Manifest, raw: &[String]) -> Result<Vec<String>, PluginError> {
        let mut out = BTreeSet::new();
        for name in raw {
            let p = PluginPermission::parse(name)
                .ok_or_else(|| PluginError::Invalid(format!("unknown permission `{name}`")))?;
            if !manifest.declares(p) {
                return Err(PluginError::Invalid(format!(
                    "the manifest does not declare `{name}`, so it cannot be granted"
                )));
            }
            out.insert(p);
        }
        if !out.contains(&PluginPermission::OutboundHttp) {
            return Err(PluginError::Invalid(
                "grant `outbound_http`: without it the plugin cannot be called".to_owned(),
            ));
        }
        Ok(out.into_iter().map(|p| p.as_str().to_owned()).collect())
    }

    /// Installs a plugin and returns it with its signing secret, which is never shown again.
    pub async fn install(
        &self,
        req: &Install,
        actor: &AuditActor,
    ) -> Result<(Plugin, String), PluginError> {
        let manifest = self.manifest(&req.manifest)?;
        let endpoint = self.endpoint(&manifest, &req.endpoint)?;
        let granted = Self::grant(&manifest, &req.grant)?;
        let secret = rustapex_webhooks::new_secret().map_err(|_| PluginError::Random)?;
        let stored =
            serde_json::to_value(&manifest).map_err(|e| PluginError::Invalid(e.to_string()))?;
        let mut tx = self.pool.begin().await?;
        // Serialises installs, so the limit holds under concurrency.
        sqlx::query("lock table plugins in share row exclusive mode")
            .execute(&mut *tx)
            .await?;
        let count: i64 = sqlx::query_scalar("select count(*) from plugins")
            .fetch_one(&mut *tx)
            .await?;
        if count >= MAX_PLUGINS {
            return Err(PluginError::Conflict(format!(
                "a server has at most {MAX_PLUGINS} plugins"
            )));
        }
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "insert into plugins
                (id, name, version, manifest, endpoint, granted, secret, enabled, installed_by)
             values ($1, $2, $3, $4, $5, $6, $7, $8, $9)
             on conflict (id) do nothing
             returning {PLUGIN_COLUMNS}"
        )))
        .bind(&manifest.id)
        .bind(&manifest.name)
        .bind(&manifest.version)
        .bind(&stored)
        .bind(&endpoint)
        .bind(&granted)
        .bind(&secret)
        .bind(req.enabled.unwrap_or(true))
        .bind(&actor.name)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| {
            PluginError::Conflict(format!(
                "plugin `{}` is installed already; change it instead",
                manifest.id
            ))
        })?;
        let installed = plugin(&row)?;
        audit(
            &mut tx,
            actor,
            "plugin_installed",
            &installed.id,
            None,
            Some(audited(&installed)),
        )
        .await?;
        tx.commit().await?;
        Ok((installed, secret))
    }

    /// Every installed plugin, by id.
    pub async fn list(&self) -> Result<Vec<Plugin>, PluginError> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "select {PLUGIN_COLUMNS} from plugins order by id"
        )))
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(plugin).collect()
    }

    pub async fn get(&self, id: &str) -> Result<Plugin, PluginError> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "select {PLUGIN_COLUMNS} from plugins where id = $1"
        )))
        .bind(id)
        .fetch_optional(&self.pool)
        .await?
        .ok_or(PluginError::NotFound)?;
        plugin(&row)
    }

    /// The installed plugins among `ids`, by id (enabled or not).
    pub async fn find(&self, ids: &[String]) -> Result<HashMap<String, Plugin>, PluginError> {
        if ids.is_empty() {
            return Ok(HashMap::new());
        }
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "select {PLUGIN_COLUMNS} from plugins where id = any ($1)"
        )))
        .bind(ids)
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|r| plugin(r).map(|p| (p.id.clone(), p)))
            .collect()
    }

    /// Changes the manifest, endpoint, granted permissions or enabled flag.
    pub async fn update(
        &self,
        id: &str,
        patch: &PluginPatch,
        actor: &AuditActor,
    ) -> Result<Plugin, PluginError> {
        let mut tx = self.pool.begin().await?;
        let old = sqlx::query(sqlx::AssertSqlSafe(format!(
            "select {PLUGIN_COLUMNS} from plugins where id = $1 for update"
        )))
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(PluginError::NotFound)?;
        let old = plugin(&old)?;
        let manifest = match &patch.manifest {
            Some(m) => {
                let m = self.manifest(m)?;
                if m.id != old.id {
                    return Err(PluginError::Invalid(format!(
                        "the manifest is for `{}`, not `{}`",
                        m.id, old.id
                    )));
                }
                m
            }
            None => old.manifest.clone(),
        };
        let endpoint = self.endpoint(
            &manifest,
            patch.endpoint.as_deref().unwrap_or(&old.endpoint),
        )?;
        let granted = match &patch.grant {
            Some(g) => Self::grant(&manifest, g)?,
            // What the new manifest no longer declares is no longer granted.
            None => Self::grant(
                &manifest,
                &old.granted
                    .iter()
                    .filter(|p| manifest.declares(**p))
                    .map(|p| p.as_str().to_owned())
                    .collect::<Vec<_>>(),
            )?,
        };
        let stored =
            serde_json::to_value(&manifest).map_err(|e| PluginError::Invalid(e.to_string()))?;
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "update plugins
                set name = $2, version = $3, manifest = $4, endpoint = $5, granted = $6,
                    enabled = coalesce($7, enabled), updated_at = now()
              where id = $1
              returning {PLUGIN_COLUMNS}"
        )))
        .bind(id)
        .bind(&manifest.name)
        .bind(&manifest.version)
        .bind(&stored)
        .bind(&endpoint)
        .bind(&granted)
        .bind(patch.enabled)
        .fetch_one(&mut *tx)
        .await?;
        let new = plugin(&row)?;
        audit(
            &mut tx,
            actor,
            "plugin_updated",
            id,
            Some(audited(&old)),
            Some(audited(&new)),
        )
        .await?;
        tx.commit().await?;
        Ok(new)
    }

    /// Removes a plugin. Its invocations stay as a record; queued ones are skipped. Published
    /// applications that still call it skip those steps until it is installed again.
    pub async fn uninstall(&self, id: &str, actor: &AuditActor) -> Result<(), PluginError> {
        let mut tx = self.pool.begin().await?;
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "delete from plugins where id = $1 returning {PLUGIN_COLUMNS}"
        )))
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(PluginError::NotFound)?;
        let removed = plugin(&row)?;
        audit(
            &mut tx,
            actor,
            "plugin_uninstalled",
            id,
            Some(audited(&removed)),
            None,
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Replaces the secret and returns the new one; retries of earlier invocations use it too.
    pub async fn rotate_secret(&self, id: &str, actor: &AuditActor) -> Result<String, PluginError> {
        let secret = rustapex_webhooks::new_secret().map_err(|_| PluginError::Random)?;
        let mut tx = self.pool.begin().await?;
        let done = sqlx::query("update plugins set secret = $2, updated_at = now() where id = $1")
            .bind(id)
            .bind(&secret)
            .execute(&mut *tx)
            .await?;
        if done.rows_affected() == 0 {
            return Err(PluginError::NotFound);
        }
        audit(&mut tx, actor, "plugin_secret_rotated", id, None, None).await?;
        tx.commit().await?;
        Ok(secret)
    }

    /// A plugin's invocations, newest first.
    pub async fn invocations(&self, id: &str, limit: i64) -> Result<Vec<Invocation>, PluginError> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "select {INVOCATION_COLUMNS} from plugin_invocations where plugin_id = $1
              order by created_at desc, id desc limit $2"
        )))
        .bind(id)
        .bind(limit.clamp(1, 200))
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.iter().map(invocation).collect::<Result<_, _>>()?)
    }

    /// Queues invocations, one row and one job each, in one transaction. Returns their ids.
    pub async fn enqueue(&self, new: Vec<NewInvocation>) -> Result<Vec<Uuid>, PluginError> {
        if new.is_empty() {
            return Ok(Vec::new());
        }
        let mut tx = self.pool.begin().await?;
        let mut ids = Vec::with_capacity(new.len());
        for inv in new {
            let id = rustapex_core::new_id();
            let mut payload = inv.payload;
            if let Some(data) = payload.get_mut("data").and_then(Json::as_object_mut) {
                data.insert("invocation_id".to_owned(), json!(id));
            }
            let needs: Vec<&str> = inv.needs.iter().map(|p| p.as_str()).collect();
            sqlx::query(
                "insert into plugin_invocations
                    (id, plugin_id, action, application_id, page_id, payload, created_by)
                 values ($1, $2, $3, $4, $5, $6, $7)",
            )
            .bind(id)
            .bind(&inv.plugin_id)
            .bind(&inv.action)
            .bind(inv.application_id)
            .bind(&inv.page_id)
            .bind(&payload)
            .bind(&inv.created_by)
            .execute(&mut *tx)
            .await?;
            rustapex_jobs::enqueue_in(
                &mut tx,
                NewJob::new(INVOKE_JOB, json!({ "invocation_id": id, "needs": needs }))
                    .dedupe(format!("{INVOKE_JOB}:{id}"))
                    .attempts(INVOCATION_ATTEMPTS),
            )
            .await?;
            ids.push(id);
        }
        tx.commit().await?;
        Ok(ids)
    }

    async fn mark(&self, id: Uuid, status: &str, error: &str) -> Result<(), PluginError> {
        sqlx::query(
            "update plugin_invocations
                set status = $2, last_error = $3, updated_at = now()
              where id = $1 and status <> 'delivered'",
        )
        .bind(id)
        .bind(status)
        .bind(error)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// What to send for an invocation, or `None` when there is nothing to send: it was
    /// delivered already, or the plugin was removed or disabled (`skipped`), or a permission
    /// the payload relies on is no longer granted, or its endpoint is no longer on a declared
    /// host (`refused`). The plugin's current endpoint and secret are used.
    pub async fn outgoing(
        &self,
        invocation_id: Uuid,
        needs: &BTreeSet<PluginPermission>,
    ) -> Result<Option<Outgoing>, PluginError> {
        let Some(r) = sqlx::query(
            "select i.payload, i.status, i.plugin_id, p.id as installed
               from plugin_invocations i left join plugins p on p.id = i.plugin_id
              where i.id = $1",
        )
        .bind(invocation_id)
        .fetch_optional(&self.pool)
        .await?
        else {
            return Ok(None);
        };
        let status: String = r.try_get("status")?;
        if matches!(status.as_str(), "delivered" | "skipped" | "refused") {
            return Ok(None);
        }
        if r.try_get::<Option<String>, _>("installed")?.is_none() {
            self.mark(invocation_id, "skipped", "the plugin is not installed")
                .await?;
            return Ok(None);
        }
        let plugin_id: String = r.try_get("plugin_id")?;
        let installed = self.get(&plugin_id).await?;
        if !installed.enabled {
            self.mark(invocation_id, "skipped", "the plugin is disabled")
                .await?;
            return Ok(None);
        }
        if let Some(missing) = needs.iter().find(|p| !installed.has(**p)) {
            self.mark(
                invocation_id,
                "refused",
                &format!("the plugin is not granted `{}`", missing.as_str()),
            )
            .await?;
            return Ok(None);
        }
        if let Err(e) = self.endpoint(&installed.manifest, &installed.endpoint) {
            self.mark(invocation_id, "refused", &e.to_string()).await?;
            return Ok(None);
        }
        let secret: String = sqlx::query_scalar("select secret from plugins where id = $1")
            .bind(&plugin_id)
            .fetch_one(&self.pool)
            .await?;
        let payload: Json = r.try_get("payload")?;
        Ok(Some(Outgoing {
            invocation_id,
            url: installed.endpoint,
            secret,
            body: serde_json::to_vec(&payload)
                .map_err(|e| PluginError::Invalid(format!("payload: {e}")))?,
        }))
    }

    /// Records one attempt: the plugin's status code, or why no response arrived. A refused
    /// destination is final (`refused`).
    pub async fn record_attempt(
        &self,
        invocation_id: Uuid,
        outcome: Result<u16, (&str, bool)>,
    ) -> Result<(), PluginError> {
        let (status, code, error) = match outcome {
            Ok(code) if (200..300).contains(&code) => ("delivered", Some(i32::from(code)), None),
            Ok(code) => (
                "failed",
                Some(i32::from(code)),
                Some(format!("HTTP {code}")),
            ),
            Err((e, refused)) => (
                if refused { "refused" } else { "failed" },
                None,
                Some(e.chars().take(500).collect::<String>()),
            ),
        };
        sqlx::query(
            "update plugin_invocations
                set status = $2, attempts = attempts + 1, response_status = $3, last_error = $4,
                    delivered_at = case when $2 = 'delivered' then now() end, updated_at = now()
              where id = $1 and status <> 'delivered'",
        )
        .bind(invocation_id)
        .bind(status)
        .bind(code)
        .bind(error)
        .execute(&self.pool)
        .await?;
        Ok(())
    }
}
