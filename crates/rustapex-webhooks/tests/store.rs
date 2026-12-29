//! Registrations: validation, the per-application limit, audit without secrets, pings and
//! delivery bookkeeping.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use rustapex_auth::AuditActor;
use rustapex_outbound::OutboundPolicy;
use rustapex_webhooks::{
    DELIVER_JOB, MAX_WEBHOOKS_PER_APPLICATION, NewWebhook, WebhookError, WebhookPatch, WebhookStore,
};
use serde_json::Value;
use sqlx::PgPool;
use uuid::Uuid;

async fn application(pool: &PgPool, slug: &str) -> Uuid {
    let ws: Uuid = sqlx::query_scalar(
        "insert into workspaces (id, name, slug) values ($1, 'Test', $2)
         on conflict (slug) do update set name = excluded.name returning id",
    )
    .bind(Uuid::now_v7())
    .bind("test-ws")
    .fetch_one(pool)
    .await
    .unwrap();
    let id = Uuid::now_v7();
    sqlx::query(
        "insert into applications (id, workspace_id, app_key, name, slug) values ($1, $2, $3, $3, $3)",
    )
    .bind(id)
    .bind(ws)
    .bind(slug)
    .execute(pool)
    .await
    .unwrap();
    id
}

fn store(pool: &PgPool) -> WebhookStore {
    WebhookStore::new(pool.clone(), OutboundPolicy::default())
}

fn new(url: &str, events: &[&str]) -> NewWebhook {
    NewWebhook {
        url: url.to_owned(),
        events: events.iter().map(|e| (*e).to_owned()).collect(),
        description: Some(" ERP sync ".to_owned()),
        enabled: None,
    }
}

fn admin() -> AuditActor {
    AuditActor::named("admin")
}

async fn audit_rows(pool: &PgPool) -> Vec<(String, Option<Value>, Option<Value>)> {
    sqlx::query_as(
        "select action, old_data, new_data from audit_logs
          where object_type = 'webhook' order by created_at, id",
    )
    .fetch_all(pool)
    .await
    .unwrap()
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn registers_changes_and_deletes_with_audit(pool: PgPool) {
    let app = application(&pool, "orders").await;
    let s = store(&pool);
    let (hook, secret) = s
        .create(
            app,
            &new(
                "https://hooks.example.com/rustapex",
                &[
                    "workflow.approved",
                    "workflow.approved",
                    "workflow.rejected",
                ],
            ),
            &admin(),
        )
        .await
        .unwrap();
    assert!(secret.starts_with("whsec_"));
    assert_eq!(hook.events, ["workflow.approved", "workflow.rejected"]);
    assert_eq!(hook.description.as_deref(), Some("ERP sync"));
    assert!(hook.enabled);
    assert_eq!(s.list(app).await.unwrap(), vec![hook.clone()]);
    let json = serde_json::to_string(&hook).unwrap();
    assert!(
        !json.contains("whsec_"),
        "the listing never shows the secret"
    );

    let changed = s
        .update(
            app,
            hook.id,
            &WebhookPatch {
                enabled: Some(false),
                description: Some(String::new()),
                ..WebhookPatch::default()
            },
            &admin(),
        )
        .await
        .unwrap();
    assert!(!changed.enabled);
    assert_eq!(changed.description, None);
    assert_eq!(changed.url, hook.url);

    let rotated = s.rotate_secret(app, hook.id, &admin()).await.unwrap();
    assert_ne!(rotated, secret);
    s.delete(app, hook.id, &admin()).await.unwrap();
    assert!(matches!(
        s.get(app, hook.id).await,
        Err(WebhookError::NotFound)
    ));

    let audit = audit_rows(&pool).await;
    let actions: Vec<&str> = audit.iter().map(|(a, _, _)| a.as_str()).collect();
    assert_eq!(
        actions,
        [
            "webhook_created",
            "webhook_updated",
            "webhook_secret_rotated",
            "webhook_deleted"
        ]
    );
    let text = format!("{audit:?}");
    assert!(!text.contains(&secret) && !text.contains(&rotated));
    assert!(!text.contains("whsec_"), "audit rows never hold secrets");
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn refuses_unsafe_urls_and_unknown_events(pool: PgPool) {
    let app = application(&pool, "orders").await;
    let s = store(&pool);
    for url in [
        "http://hooks.example.com/",
        "https://169.254.169.254/latest/meta-data/",
        "https://127.0.0.1/",
        "https://10.0.0.5/hook",
        "https://localhost/hook",
        "https://user:secret@hooks.example.com/",
        "ftp://hooks.example.com/",
        "nonsense",
    ] {
        let refused = s
            .create(app, &new(url, &["workflow.approved"]), &admin())
            .await;
        assert!(
            matches!(&refused, Err(WebhookError::Invalid(m)) if m.starts_with("url:")),
            "{url}: {refused:?}"
        );
    }
    for events in [&[][..], &["record.created"][..], &["ping"][..]] {
        assert!(matches!(
            s.create(app, &new("https://hooks.example.com/", events), &admin())
                .await,
            Err(WebhookError::Invalid(_))
        ));
    }
    let mut long = new("https://hooks.example.com/", &["workflow.approved"]);
    long.description = Some("x".repeat(201));
    assert!(matches!(
        s.create(app, &long, &admin()).await,
        Err(WebhookError::Invalid(_))
    ));
    let (hook, _) = s
        .create(
            app,
            &new("https://hooks.example.com/", &["workflow.approved"]),
            &admin(),
        )
        .await
        .unwrap();
    assert!(matches!(
        s.update(
            app,
            hook.id,
            &WebhookPatch {
                url: Some("https://192.168.1.10/".to_owned()),
                ..WebhookPatch::default()
            },
            &admin()
        )
        .await,
        Err(WebhookError::Invalid(_))
    ));
    assert_eq!(s.get(app, hook.id).await.unwrap().url, hook.url);
    assert_eq!(audit_rows(&pool).await.len(), 1, "refusals are not audited");
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn an_allowlist_limits_registrations(pool: PgPool) {
    let app = application(&pool, "orders").await;
    let s = WebhookStore::new(
        pool.clone(),
        OutboundPolicy::new(["*.partner.test"], [""; 0]).unwrap(),
    );
    assert!(
        s.create(
            app,
            &new("https://erp.partner.test/hook", &["workflow.submitted"]),
            &admin()
        )
        .await
        .is_ok()
    );
    assert!(matches!(
        s.create(
            app,
            &new("https://hooks.example.com/", &["workflow.submitted"]),
            &admin()
        )
        .await,
        Err(WebhookError::Invalid(m)) if m.contains("allowlist")
    ));
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn webhooks_belong_to_one_application(pool: PgPool) {
    let orders = application(&pool, "orders").await;
    let other = application(&pool, "other").await;
    let s = store(&pool);
    let (hook, _) = s
        .create(
            orders,
            &new("https://hooks.example.com/", &["workflow.approved"]),
            &admin(),
        )
        .await
        .unwrap();
    assert!(matches!(
        s.get(other, hook.id).await,
        Err(WebhookError::NotFound)
    ));
    assert!(matches!(
        s.update(other, hook.id, &WebhookPatch::default(), &admin())
            .await,
        Err(WebhookError::NotFound)
    ));
    assert!(matches!(
        s.delete(other, hook.id, &admin()).await,
        Err(WebhookError::NotFound)
    ));
    assert!(matches!(
        s.rotate_secret(other, hook.id, &admin()).await,
        Err(WebhookError::NotFound)
    ));
    assert!(matches!(
        s.ping(other, hook.id).await,
        Err(WebhookError::NotFound)
    ));
    assert!(matches!(
        s.deliveries(other, hook.id, 10).await,
        Err(WebhookError::NotFound)
    ));
    assert!(s.list(other).await.unwrap().is_empty());
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn an_application_has_at_most_twenty_webhooks(pool: PgPool) {
    let app = application(&pool, "orders").await;
    let s = store(&pool);
    for i in 0..MAX_WEBHOOKS_PER_APPLICATION {
        s.create(
            app,
            &new(
                &format!("https://hooks.example.com/{i}"),
                &["workflow.approved"],
            ),
            &admin(),
        )
        .await
        .unwrap();
    }
    assert!(matches!(
        s.create(
            app,
            &new("https://hooks.example.com/extra", &["workflow.approved"]),
            &admin()
        )
        .await,
        Err(WebhookError::Conflict(_))
    ));
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn pings_queue_a_delivery_and_attempts_are_recorded(pool: PgPool) {
    let app = application(&pool, "orders").await;
    let s = store(&pool);
    let (hook, secret) = s
        .create(
            app,
            &new("https://hooks.example.com/", &["workflow.approved"]),
            &admin(),
        )
        .await
        .unwrap();
    let ping = s.ping(app, hook.id).await.unwrap();
    assert_eq!(ping.event_type, "ping");
    assert_eq!(ping.status, "pending");
    assert_eq!(ping.payload["data"]["application"], "orders");
    let jobs: Vec<(String, Value, i32)> =
        sqlx::query_as("select kind, payload, max_attempts from jobs")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].0, DELIVER_JOB);
    assert_eq!(jobs[0].1["delivery_id"], ping.id.to_string());
    assert!(
        !jobs[0].1.to_string().contains("whsec_"),
        "job payloads never carry the secret"
    );

    let out = s.outgoing(ping.id).await.unwrap().unwrap();
    assert_eq!(out.secret, secret);
    assert_eq!(out.url, hook.url);
    assert_eq!(
        serde_json::from_slice::<Value>(&out.body).unwrap(),
        ping.payload
    );

    s.record_attempt(ping.id, Err("timed out")).await.unwrap();
    s.record_attempt(ping.id, Ok(503)).await.unwrap();
    let d = &s.deliveries(app, hook.id, 10).await.unwrap()[0];
    assert_eq!((d.status.as_str(), d.attempts), ("failed", 2));
    assert_eq!(d.response_status, Some(503));
    assert_eq!(d.last_error.as_deref(), Some("HTTP 503"));

    s.record_attempt(ping.id, Ok(204)).await.unwrap();
    let d = &s.deliveries(app, hook.id, 10).await.unwrap()[0];
    assert_eq!((d.status.as_str(), d.attempts), ("delivered", 3));
    assert!(d.delivered_at.is_some() && d.last_error.is_none());
    assert!(
        s.outgoing(ping.id).await.unwrap().is_none(),
        "a delivered event is not sent again"
    );
    s.record_attempt(ping.id, Ok(500)).await.unwrap();
    assert_eq!(
        s.deliveries(app, hook.id, 10).await.unwrap()[0].status,
        "delivered",
        "a late attempt does not undo a delivery"
    );

    s.delete(app, hook.id, &admin()).await.unwrap();
    assert!(s.outgoing(ping.id).await.unwrap().is_none());
}
