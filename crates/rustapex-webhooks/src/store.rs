//! Webhook registrations and deliveries in PostgreSQL.

use rustapex_auth::AuditActor;
use rustapex_jobs::NewJob;
use rustapex_outbound::OutboundPolicy;
use serde::{Deserialize, Serialize};
use serde_json::{Value as Json, json};
use sqlx::postgres::PgRow;
use sqlx::{PgPool, Postgres, Row, Transaction};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use uuid::Uuid;

use crate::{
    DELIVER_JOB, DELIVERY_ATTEMPTS, EVENT_TYPES, MAX_WEBHOOKS_PER_APPLICATION, PING, WebhookError,
    event_type_for_action, new_secret,
};

const MAX_URL_CHARS: usize = 2000;
const MAX_DESCRIPTION_CHARS: usize = 200;
const WEBHOOK_COLUMNS: &str =
    "id, url, description, events, enabled, created_by, created_at, updated_at";

/// A registered webhook, without its secret.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Webhook {
    pub id: Uuid,
    pub url: String,
    pub description: Option<String>,
    pub events: Vec<String>,
    pub enabled: bool,
    pub created_by: String,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}

/// A registration request.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewWebhook {
    pub url: String,
    pub events: Vec<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub enabled: Option<bool>,
}

/// A change to a webhook; absent fields stay as they are, an empty description clears it.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WebhookPatch {
    pub url: Option<String>,
    pub events: Option<Vec<String>>,
    pub description: Option<String>,
    pub enabled: Option<bool>,
}

/// One delivery of an event to a webhook.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Delivery {
    pub id: Uuid,
    pub event_type: String,
    /// `pending`, `delivered`, `failed` (the latest attempt failed; retries continue while
    /// its job lives) or `skipped` (the webhook was disabled).
    pub status: String,
    pub attempts: i32,
    pub response_status: Option<i32>,
    pub last_error: Option<String>,
    pub payload: Json,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    pub delivered_at: Option<OffsetDateTime>,
}

/// What a delivery job sends.
#[derive(Debug, Clone)]
pub struct Outgoing {
    pub delivery_id: Uuid,
    pub url: String,
    pub secret: String,
    /// The JSON body, byte for byte as signed.
    pub body: Vec<u8>,
}

/// Webhook registrations, deliveries and the fan-out of workflow events.
#[derive(Debug, Clone)]
pub struct WebhookStore {
    pool: PgPool,
    policy: OutboundPolicy,
}

fn webhook(r: &PgRow) -> Result<Webhook, sqlx::Error> {
    Ok(Webhook {
        id: r.try_get("id")?,
        url: r.try_get("url")?,
        description: r.try_get("description")?,
        events: r.try_get("events")?,
        enabled: r.try_get("enabled")?,
        created_by: r.try_get("created_by")?,
        created_at: r.try_get("created_at")?,
        updated_at: r.try_get("updated_at")?,
    })
}

fn delivery(r: &PgRow) -> Result<Delivery, sqlx::Error> {
    Ok(Delivery {
        id: r.try_get("id")?,
        event_type: r.try_get("event_type")?,
        status: r.try_get("status")?,
        attempts: r.try_get("attempts")?,
        response_status: r.try_get("response_status")?,
        last_error: r.try_get("last_error")?,
        payload: r.try_get("payload")?,
        created_at: r.try_get("created_at")?,
        delivered_at: r.try_get("delivered_at")?,
    })
}

fn rfc3339(t: OffsetDateTime) -> String {
    t.format(&Rfc3339).unwrap_or_default()
}

/// What an audit row records about a webhook: never the secret.
fn audited(w: &Webhook) -> Json {
    json!({ "url": w.url, "events": w.events, "enabled": w.enabled, "description": w.description })
}

async fn audit(
    tx: &mut Transaction<'_, Postgres>,
    actor: &AuditActor,
    action: &str,
    application_id: Uuid,
    webhook_id: Uuid,
    old: Option<Json>,
    new: Option<Json>,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "insert into audit_logs
            (id, workspace_id, application_id, actor, actor_id, action, object_type, object_id,
             old_data, new_data, ip_address, correlation_id)
         values ($1, (select workspace_id from applications where id = $2), $2, $3, $4, $5,
                 'webhook', $6, $7, $8, $9::inet, $10)",
    )
    .bind(rustapex_core::new_id())
    .bind(application_id)
    .bind(&actor.name)
    .bind(actor.id)
    .bind(action)
    .bind(webhook_id.to_string())
    .bind(old)
    .bind(new)
    .bind(actor.ip_address.as_deref())
    .bind(actor.correlation_id.as_deref())
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Queues the delivery job for a new delivery row, in the caller's transaction.
async fn enqueue_delivery(
    tx: &mut Transaction<'_, Postgres>,
    delivery_id: Uuid,
) -> Result<(), WebhookError> {
    rustapex_jobs::enqueue_in(
        tx,
        NewJob::new(DELIVER_JOB, json!({ "delivery_id": delivery_id }))
            .dedupe(format!("{DELIVER_JOB}:{delivery_id}"))
            .attempts(DELIVERY_ATTEMPTS),
    )
    .await?;
    Ok(())
}

impl WebhookStore {
    #[must_use]
    pub fn new(pool: PgPool, policy: OutboundPolicy) -> Self {
        Self { pool, policy }
    }

    fn check_url(&self, url: &str) -> Result<String, WebhookError> {
        let url = url.trim();
        if url.chars().count() > MAX_URL_CHARS {
            return Err(WebhookError::Invalid(format!(
                "url must be at most {MAX_URL_CHARS} characters"
            )));
        }
        self.policy
            .check_url(url)
            .map_err(|e| WebhookError::Invalid(format!("url: {e}")))?;
        Ok(url.to_owned())
    }

    fn check_events(events: &[String]) -> Result<Vec<String>, WebhookError> {
        let mut out: Vec<String> = Vec::new();
        for e in events {
            let e = e.trim();
            if !EVENT_TYPES.contains(&e) {
                return Err(WebhookError::Invalid(format!(
                    "unknown event `{e}`; use {}",
                    EVENT_TYPES.join(", ")
                )));
            }
            if !out.iter().any(|x| x == e) {
                out.push(e.to_owned());
            }
        }
        if out.is_empty() {
            return Err(WebhookError::Invalid(
                "events must name at least one event".to_owned(),
            ));
        }
        Ok(out)
    }

    fn check_description(d: Option<&str>) -> Result<Option<String>, WebhookError> {
        let d = d.map(str::trim).filter(|d| !d.is_empty());
        if d.is_some_and(|d| d.chars().count() > MAX_DESCRIPTION_CHARS) {
            return Err(WebhookError::Invalid(format!(
                "description must be at most {MAX_DESCRIPTION_CHARS} characters"
            )));
        }
        Ok(d.map(str::to_owned))
    }

    /// Registers a webhook and returns it with its secret, which is never shown again.
    pub async fn create(
        &self,
        application_id: Uuid,
        new: &NewWebhook,
        actor: &AuditActor,
    ) -> Result<(Webhook, String), WebhookError> {
        let url = self.check_url(&new.url)?;
        let events = Self::check_events(&new.events)?;
        let description = Self::check_description(new.description.as_deref())?;
        let secret = new_secret()?;
        let mut tx = self.pool.begin().await?;
        // Serialises registrations per application, so the limit holds under concurrency.
        sqlx::query("select id from applications where id = $1 for update")
            .bind(application_id)
            .execute(&mut *tx)
            .await?;
        let count: i64 =
            sqlx::query_scalar("select count(*) from webhooks where application_id = $1")
                .bind(application_id)
                .fetch_one(&mut *tx)
                .await?;
        if count >= MAX_WEBHOOKS_PER_APPLICATION {
            return Err(WebhookError::Conflict(format!(
                "an application can have at most {MAX_WEBHOOKS_PER_APPLICATION} webhooks"
            )));
        }
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "insert into webhooks
                (id, application_id, url, description, events, secret, enabled, created_by)
             values ($1, $2, $3, $4, $5, $6, $7, $8)
             returning {WEBHOOK_COLUMNS}"
        )))
        .bind(rustapex_core::new_id())
        .bind(application_id)
        .bind(&url)
        .bind(&description)
        .bind(&events)
        .bind(&secret)
        .bind(new.enabled.unwrap_or(true))
        .bind(&actor.name)
        .fetch_one(&mut *tx)
        .await?;
        let hook = webhook(&row)?;
        audit(
            &mut tx,
            actor,
            "webhook_created",
            application_id,
            hook.id,
            None,
            Some(audited(&hook)),
        )
        .await?;
        tx.commit().await?;
        Ok((hook, secret))
    }

    /// The application's webhooks, oldest first.
    pub async fn list(&self, application_id: Uuid) -> Result<Vec<Webhook>, WebhookError> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "select {WEBHOOK_COLUMNS} from webhooks
              where application_id = $1 order by created_at, id"
        )))
        .bind(application_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.iter().map(webhook).collect::<Result<_, _>>()?)
    }

    /// One webhook of the application.
    pub async fn get(&self, application_id: Uuid, id: Uuid) -> Result<Webhook, WebhookError> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "select {WEBHOOK_COLUMNS} from webhooks where application_id = $1 and id = $2"
        )))
        .bind(application_id)
        .bind(id)
        .fetch_optional(&self.pool)
        .await?
        .ok_or(WebhookError::NotFound)?;
        Ok(webhook(&row)?)
    }

    /// Changes the URL, events, description or enabled flag.
    pub async fn update(
        &self,
        application_id: Uuid,
        id: Uuid,
        patch: &WebhookPatch,
        actor: &AuditActor,
    ) -> Result<Webhook, WebhookError> {
        let url = patch
            .url
            .as_deref()
            .map(|u| self.check_url(u))
            .transpose()?;
        let events = patch
            .events
            .as_deref()
            .map(Self::check_events)
            .transpose()?;
        let description = Self::check_description(patch.description.as_deref())?;
        let mut tx = self.pool.begin().await?;
        let old = sqlx::query(sqlx::AssertSqlSafe(format!(
            "select {WEBHOOK_COLUMNS} from webhooks
              where application_id = $1 and id = $2 for update"
        )))
        .bind(application_id)
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(WebhookError::NotFound)?;
        let old = webhook(&old)?;
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "update webhooks
                set url = coalesce($3, url),
                    events = coalesce($4, events),
                    description = case when $5 then $6 else description end,
                    enabled = coalesce($7, enabled),
                    updated_at = now()
              where application_id = $1 and id = $2
              returning {WEBHOOK_COLUMNS}"
        )))
        .bind(application_id)
        .bind(id)
        .bind(url)
        .bind(events)
        .bind(patch.description.is_some())
        .bind(description)
        .bind(patch.enabled)
        .fetch_one(&mut *tx)
        .await?;
        let hook = webhook(&row)?;
        audit(
            &mut tx,
            actor,
            "webhook_updated",
            application_id,
            id,
            Some(audited(&old)),
            Some(audited(&hook)),
        )
        .await?;
        tx.commit().await?;
        Ok(hook)
    }

    /// Deletes a webhook and its deliveries; queued delivery jobs then find nothing to send.
    pub async fn delete(
        &self,
        application_id: Uuid,
        id: Uuid,
        actor: &AuditActor,
    ) -> Result<(), WebhookError> {
        let mut tx = self.pool.begin().await?;
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "delete from webhooks where application_id = $1 and id = $2
             returning {WEBHOOK_COLUMNS}"
        )))
        .bind(application_id)
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(WebhookError::NotFound)?;
        let hook = webhook(&row)?;
        audit(
            &mut tx,
            actor,
            "webhook_deleted",
            application_id,
            id,
            Some(audited(&hook)),
            None,
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Replaces the secret and returns the new one. Requests sent from now on use it, retries
    /// of earlier deliveries included.
    pub async fn rotate_secret(
        &self,
        application_id: Uuid,
        id: Uuid,
        actor: &AuditActor,
    ) -> Result<String, WebhookError> {
        let secret = new_secret()?;
        let mut tx = self.pool.begin().await?;
        let done = sqlx::query(
            "update webhooks set secret = $3, updated_at = now()
              where application_id = $1 and id = $2",
        )
        .bind(application_id)
        .bind(id)
        .bind(&secret)
        .execute(&mut *tx)
        .await?;
        if done.rows_affected() == 0 {
            return Err(WebhookError::NotFound);
        }
        audit(
            &mut tx,
            actor,
            "webhook_secret_rotated",
            application_id,
            id,
            None,
            None,
        )
        .await?;
        tx.commit().await?;
        Ok(secret)
    }

    /// Queues a `ping` delivery to test the endpoint, even when the webhook is disabled.
    pub async fn ping(&self, application_id: Uuid, id: Uuid) -> Result<Delivery, WebhookError> {
        let mut tx = self.pool.begin().await?;
        let slug: String = sqlx::query_scalar(
            "select a.slug from webhooks w join applications a on a.id = w.application_id
              where w.application_id = $1 and w.id = $2",
        )
        .bind(application_id)
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(WebhookError::NotFound)?;
        let delivery_id = rustapex_core::new_id();
        let payload = json!({
            "type": PING,
            "timestamp": rfc3339(OffsetDateTime::now_utc()),
            "data": { "application": slug, "webhook_id": id },
        });
        let row = sqlx::query(
            "insert into webhook_deliveries (id, webhook_id, event_type, event_key, payload)
             values ($1, $2, $3, $4, $5)
             returning id, event_type, status, attempts, response_status, last_error, payload,
                       created_at, delivered_at",
        )
        .bind(delivery_id)
        .bind(id)
        .bind(PING)
        .bind(format!("{PING}:{delivery_id}"))
        .bind(&payload)
        .fetch_one(&mut *tx)
        .await?;
        enqueue_delivery(&mut tx, delivery_id).await?;
        tx.commit().await?;
        Ok(delivery(&row)?)
    }

    /// A webhook's deliveries, newest first.
    pub async fn deliveries(
        &self,
        application_id: Uuid,
        id: Uuid,
        limit: i64,
    ) -> Result<Vec<Delivery>, WebhookError> {
        self.get(application_id, id).await?;
        let rows = sqlx::query(
            "select id, event_type, status, attempts, response_status, last_error, payload,
                    created_at, delivered_at
               from webhook_deliveries where webhook_id = $1
              order by created_at desc, id desc limit $2",
        )
        .bind(id)
        .bind(limit.clamp(1, 200))
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.iter().map(delivery).collect::<Result<_, _>>()?)
    }

    /// Fans one `workflow_events` row out to the enabled webhooks subscribed to its event:
    /// a delivery and a delivery job each, in one transaction. Running it twice for the same
    /// event adds nothing. Returns how many deliveries were queued.
    pub async fn fan_out(&self, event_id: i64) -> Result<usize, WebhookError> {
        let mut tx = self.pool.begin().await?;
        let Some(e) = sqlx::query(
            "select e.id, e.action, e.actor, e.comment, e.from_step, e.to_step, e.on_behalf_of,
                    e.created_at, i.id as instance_id, i.application_id, i.workflow_id,
                    i.business_key, a.slug,
                    -- An instance ends with its last event: only that event reports the end.
                    case when i.status <> 'running'
                          and e.id = (select max(id) from workflow_events
                                       where instance_id = i.id)
                         then i.status else 'running' end as status
               from workflow_events e
               join workflow_instances i on i.id = e.instance_id
               join applications a on a.id = i.application_id
              where e.id = $1",
        )
        .bind(event_id)
        .fetch_optional(&mut *tx)
        .await?
        else {
            return Ok(0);
        };
        let action: String = e.try_get("action")?;
        let Some(event_type) = event_type_for_action(&action) else {
            return Ok(0);
        };
        let to_step: Option<String> = e.try_get("to_step")?;
        let created_at: OffsetDateTime = e.try_get("created_at")?;
        let payload = json!({
            "type": event_type,
            "timestamp": rfc3339(created_at),
            "data": {
                "event_id": event_id,
                "application": e.try_get::<String, _>("slug")?,
                "workflow": e.try_get::<String, _>("workflow_id")?,
                "instance_id": e.try_get::<Uuid, _>("instance_id")?,
                "key": e.try_get::<String, _>("business_key")?,
                "status": e.try_get::<String, _>("status")?,
                "from_step": e.try_get::<Option<String>, _>("from_step")?,
                "to_step": to_step,
                "actor": e.try_get::<String, _>("actor")?,
                "on_behalf_of": e.try_get::<Option<String>, _>("on_behalf_of")?,
                "comment": e.try_get::<Option<String>, _>("comment")?,
            },
        });
        let application_id: Uuid = e.try_get("application_id")?;
        let hooks: Vec<Uuid> = sqlx::query_scalar(
            "select id from webhooks
              where application_id = $1 and enabled and $2 = any (events)
              order by id",
        )
        .bind(application_id)
        .bind(event_type)
        .fetch_all(&mut *tx)
        .await?;
        let mut queued = 0;
        for hook in hooks {
            let inserted: Option<Uuid> = sqlx::query_scalar(
                "insert into webhook_deliveries (id, webhook_id, event_type, event_key, payload)
                 values ($1, $2, $3, $4, $5)
                 on conflict (webhook_id, event_key) do nothing
                 returning id",
            )
            .bind(rustapex_core::new_id())
            .bind(hook)
            .bind(event_type)
            .bind(format!("workflow_event:{event_id}"))
            .bind(&payload)
            .fetch_optional(&mut *tx)
            .await?;
            if let Some(id) = inserted {
                enqueue_delivery(&mut tx, id).await?;
                queued += 1;
            }
        }
        tx.commit().await?;
        Ok(queued)
    }

    /// What to send for a delivery, or `None` when there is nothing to send: the webhook was
    /// deleted, the delivery already succeeded, or the webhook is disabled (then the delivery
    /// is marked `skipped`; pings are sent anyway).
    pub async fn outgoing(&self, delivery_id: Uuid) -> Result<Option<Outgoing>, WebhookError> {
        let Some(r) = sqlx::query(
            "select d.payload, d.status, d.event_type, w.url, w.secret, w.enabled
               from webhook_deliveries d join webhooks w on w.id = d.webhook_id
              where d.id = $1",
        )
        .bind(delivery_id)
        .fetch_optional(&self.pool)
        .await?
        else {
            return Ok(None);
        };
        let status: String = r.try_get("status")?;
        if status == "delivered" || status == "skipped" {
            return Ok(None);
        }
        let event_type: String = r.try_get("event_type")?;
        if !r.try_get::<bool, _>("enabled")? && event_type != PING {
            sqlx::query(
                "update webhook_deliveries
                    set status = 'skipped', last_error = 'webhook disabled', updated_at = now()
                  where id = $1 and status <> 'delivered'",
            )
            .bind(delivery_id)
            .execute(&self.pool)
            .await?;
            return Ok(None);
        }
        let payload: Json = r.try_get("payload")?;
        Ok(Some(Outgoing {
            delivery_id,
            url: r.try_get("url")?,
            secret: r.try_get("secret")?,
            body: serde_json::to_vec(&payload)
                .map_err(|e| WebhookError::Invalid(format!("payload: {e}")))?,
        }))
    }

    /// Records one attempt: the receiver's status code, or why no response arrived.
    pub async fn record_attempt(
        &self,
        delivery_id: Uuid,
        outcome: Result<u16, &str>,
    ) -> Result<(), WebhookError> {
        let (status, code, error) = match outcome {
            Ok(code) if (200..300).contains(&code) => ("delivered", Some(i32::from(code)), None),
            Ok(code) => (
                "failed",
                Some(i32::from(code)),
                Some(format!("HTTP {code}")),
            ),
            Err(e) => (
                "failed",
                None,
                Some(e.chars().take(500).collect::<String>()),
            ),
        };
        sqlx::query(
            "update webhook_deliveries
                set status = $2, attempts = attempts + 1, response_status = $3, last_error = $4,
                    delivered_at = case when $2 = 'delivered' then now() end, updated_at = now()
              where id = $1 and status <> 'delivered'",
        )
        .bind(delivery_id)
        .bind(status)
        .bind(code)
        .bind(error)
        .execute(&self.pool)
        .await?;
        Ok(())
    }
}
