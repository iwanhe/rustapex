//! Background jobs in the server (E11-004): the read-only jobs API and the server's worker.
#![allow(clippy::unwrap_used)]

use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use http_body_util::BodyExt;
use rustapex_jobs::{JobStatus, NewJob, Ran};
use rustapex_server::jobs::{
    APP_JOB, APP_JOB_SCHEDULE, ESCALATE_OVERDUE, JobOptions, PRUNE, worker,
};
use rustapex_server::{AppState, router};
use serde_json::{Value, json};
use sqlx::PgPool;
use std::time::Duration;
use time::OffsetDateTime;
use tower::ServiceExt;

mod common;
use common::TOKEN;

async fn get(app: &axum::Router, uri: &str, token: Option<&str>) -> (StatusCode, Value) {
    let mut req = Request::builder().method(Method::GET).uri(uri);
    if let Some(t) = token {
        req = req.header(header::AUTHORIZATION, format!("Bearer {t}"));
    }
    let res = app
        .clone()
        .oneshot(req.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn platform_users_read_jobs_and_their_trail(pool: PgPool) {
    common::seed_admin(&pool).await;
    let auditor = common::new_token();
    common::seed_user(
        &pool,
        "audrey",
        &["AUDITOR"],
        Some((&auditor, &["apps:read"])),
    )
    .await;
    let nobody = common::new_token();
    common::seed_user(&pool, "nina", &[], Some((&nobody, &["apps:read"]))).await;
    let state = AppState::new(pool.clone());
    let app = router(state.clone());

    let q = state.jobs();
    let ok = q
        .enqueue(NewJob::new("demo.ok", json!({ "n": 1 })))
        .await
        .unwrap()
        .unwrap();
    let bad = q
        .enqueue(NewJob::new("demo.bad", json!({})).attempts(1))
        .await
        .unwrap()
        .unwrap();
    let claimed = q
        .claim("t", &["demo.bad".to_owned()], Duration::from_secs(60))
        .await
        .unwrap()
        .unwrap();
    q.fail(&claimed, "t", "remote said no").await.unwrap();

    let (status, body) = get(&app, "/api/v1/jobs", Some(TOKEN)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let ids: Vec<&str> = body["jobs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|j| j["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, [bad.id.to_string(), ok.id.to_string()]);
    // An auditor reads too; filters by status and kind.
    let (status, body) = get(&app, "/api/v1/jobs?status=dead", Some(&auditor)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["jobs"][0]["id"], bad.id.to_string());
    assert_eq!(body["jobs"][0]["last_error"], "remote said no");
    assert_eq!(body["jobs"].as_array().unwrap().len(), 1);
    let (_, body) = get(&app, "/api/v1/jobs?kind=demo.ok&limit=5", Some(&auditor)).await;
    assert_eq!(body["jobs"][0]["status"], "queued");

    let (status, body) = get(&app, &format!("/api/v1/jobs/{}", bad.id), Some(&auditor)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["job"]["status"], "dead");
    let events: Vec<&str> = body["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["event"].as_str().unwrap())
        .collect();
    assert_eq!(events, ["enqueued", "started", "dead"]);

    // Negative: anonymous, no platform role, bad filters, unknown or malformed ids, writes.
    assert_eq!(
        get(&app, "/api/v1/jobs", None).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        get(&app, "/api/v1/jobs", Some(&nobody)).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        get(&app, "/api/v1/jobs?status=lost", Some(TOKEN)).await.0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        get(&app, "/api/v1/jobs?sort=x", Some(TOKEN)).await.0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        get(&app, "/api/v1/jobs/not-a-uuid", Some(TOKEN)).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        get(
            &app,
            &format!("/api/v1/jobs/{}", uuid::Uuid::now_v7()),
            Some(TOKEN)
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v1/jobs")
                .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from("{}"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::METHOD_NOT_ALLOWED);
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn the_server_worker_schedules_and_runs_its_jobs(pool: PgPool) {
    let state = AppState::new(pool.clone());
    let w = worker(&state, &JobOptions::default());
    assert_eq!(
        w.kinds(),
        [
            APP_JOB.to_owned(),
            APP_JOB_SCHEDULE.to_owned(),
            PRUNE.to_owned(),
            "mail.approval_request".to_owned(),
            "plugin.invoke".to_owned(),
            "webhook.deliver".to_owned(),
            "webhook.event".to_owned(),
            "webhook.prune".to_owned(),
            ESCALATE_OVERDUE.to_owned()
        ]
    );
    let now = OffsetDateTime::now_utc();
    // Escalation every minute, the daily prunes of jobs and webhook deliveries and the
    // applications' schedules every 30 seconds; a second replica adds nothing.
    assert_eq!(w.tick_schedules(now).await.unwrap(), 4);
    let other = worker(&state, &JobOptions::default());
    assert_eq!(other.tick_schedules(now).await.unwrap(), 0);
    let mut ran = Vec::new();
    loop {
        match w.run_once().await.unwrap() {
            Ran::Idle => break,
            Ran::Succeeded(job) => ran.push(job.kind),
            other => panic!("unexpected {other:?}"),
        }
    }
    ran.sort();
    assert_eq!(
        ran,
        [
            APP_JOB_SCHEDULE.to_owned(),
            PRUNE.to_owned(),
            "webhook.prune".to_owned(),
            ESCALATE_OVERDUE.to_owned()
        ]
    );
    let done = state
        .jobs()
        .list(Some(JobStatus::Succeeded), None, None, 10)
        .await
        .unwrap();
    assert_eq!(done.len(), 4);

    // Zero intervals schedule no escalation and no application jobs from this replica, only
    // the two prunes.
    let quiet = worker(
        &state,
        &JobOptions {
            sweep_every: Duration::ZERO,
            app_jobs_every: Duration::ZERO,
            ..JobOptions::default()
        },
    );
    let tomorrow = now + time::Duration::days(1);
    assert_eq!(quiet.tick_schedules(tomorrow).await.unwrap(), 2);
}
