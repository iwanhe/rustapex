//! Deployment packages (E10-006, ADR-0033): deploying to an empty environment, again as a
//! no-op, new versions, changed / failing / out-of-order scripts, tampered packages, the
//! catalogue check and the `apps:deploy` permission.
#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use http_body_util::BodyExt;
use rustapex_metadata::package::{Package, ScriptKind, SourceScript};
use rustapex_server::{AppState, EnvironmentConfig, StaticSecrets, router};
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;

mod common;

const SLUG: &str = "deploy-demo";

fn metadata(version: &str, columns: &[&str]) -> String {
    let columns = columns.join(", ");
    format!(
        r#"schema_version: "1.4"
application:
  id: app_deploy_demo
  name: Deploy Demo
  slug: {SLUG}
  version: {version}
  security: {{ authentication: false }}
datasources:
  primary: {{ type: postgres, connection_secret: RUSTAPEX_DB_PRIMARY }}
pages:
  - id: requests
    page_number: 1
    name: Requests
    path: /
    regions:
      - id: request_report
        type: report
        title: Requests
        source:
          datasource: primary
          table: requests
          primary_key: id
          columns: [{columns}]
"#
    )
}

fn script(kind: ScriptKind, name: &str, content: &str) -> SourceScript {
    SourceScript {
        kind,
        datasource: None,
        name: name.to_owned(),
        content: content.to_owned(),
    }
}

const CREATE: &str = "create table requests (id bigint generated always as identity primary key,
                       title text not null);";
const SEED: &str = "insert into requests (title) values ('first'), ('second');";
const ADD_AMOUNT: &str = "alter table requests add column amount numeric(12,2);";

fn package(version: &str, columns: &[&str], scripts: Vec<SourceScript>) -> Value {
    let p = Package::build("app.yaml", &metadata(version, columns), scripts, "test").unwrap();
    serde_json::to_value(p).unwrap()
}

fn v1() -> Value {
    package(
        "1.0.0",
        &["id", "title"],
        vec![
            script(ScriptKind::Migration, "0001_create_requests.sql", CREATE),
            script(ScriptKind::Seed, "0001_requests.sql", SEED),
        ],
    )
}

struct Reply {
    status: StatusCode,
    json: Value,
}

struct App {
    router: Router,
    pool: PgPool,
    deploy_token: String,
}

fn url_for(database: &str) -> String {
    let base = std::env::var("DATABASE_URL").unwrap();
    let (prefix, _) = base.rsplit_once('/').unwrap();
    format!("{prefix}/{database}")
}

impl App {
    /// An empty environment: platform database migrated, no application, an empty application
    /// datasource (the test database itself).
    async fn new(pool: PgPool) -> Self {
        Self::in_environment(pool, EnvironmentConfig::default()).await
    }

    async fn in_environment(pool: PgPool, environment: EnvironmentConfig) -> Self {
        let admin = common::seed_admin(&pool).await;
        let deploy_token = common::new_token();
        common::add_token(
            &pool,
            admin,
            &deploy_token,
            &["apps:read", "apps:write", "apps:deploy"],
            None,
        )
        .await;
        let db: String = sqlx::query_scalar("select current_database()::text")
            .fetch_one(&pool)
            .await
            .unwrap();
        let secrets = StaticSecrets::new([("RUSTAPEX_DB_PRIMARY", url_for(&db))]);
        Self {
            router: router(
                AppState::builder(pool.clone())
                    .secrets(Arc::new(secrets))
                    .environment(environment)
                    .build(),
            ),
            pool,
            deploy_token,
        }
    }

    async fn call(&self, method: Method, uri: &str, token: &str, body: Option<String>) -> Reply {
        let req = Request::builder()
            .method(method)
            .uri(uri)
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(body.map_or_else(Body::empty, Body::from))
            .unwrap();
        let res = self.router.clone().oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        Reply {
            status,
            json: serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        }
    }

    async fn deploy(&self, package: &Value) -> Reply {
        self.call(
            Method::POST,
            "/api/v1/deployments",
            &self.deploy_token,
            Some(package.to_string()),
        )
        .await
    }

    async fn count(&self, sql: &str) -> i64 {
        sqlx::query_scalar(sqlx::AssertSqlSafe(sql.to_owned()))
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }

    async fn deployments(&self) -> Vec<Value> {
        let r = self
            .call(
                Method::GET,
                &format!("/api/v1/deployments?application={SLUG}"),
                common::TOKEN,
                None,
            )
            .await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.json);
        r.json["deployments"].as_array().unwrap().clone()
    }

    async fn audit_actions(&self) -> Vec<String> {
        sqlx::query_scalar(
            "select action::text from audit_logs where object_type = 'application_deployment'
              order by created_at",
        )
        .fetch_all(&self.pool)
        .await
        .unwrap()
    }
}

fn outcomes(reply: &Reply) -> Vec<(String, String)> {
    reply.json["deployment"]["scripts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            (
                s["name"].as_str().unwrap().to_owned(),
                s["outcome"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn deploys_to_an_empty_environment_and_again_as_a_no_op(pool: PgPool) {
    let app = App::new(pool).await;
    let first = app.deploy(&v1()).await;
    assert_eq!(first.status, StatusCode::OK, "{}", first.json);
    let d = &first.json["deployment"];
    assert_eq!(d["status"], "succeeded");
    assert_eq!(d["created"], true);
    assert_eq!(d["published"], true);
    assert_eq!(d["revision"], 1);
    assert_eq!(
        outcomes(&first),
        [
            ("0001_create_requests.sql".into(), "applied".into()),
            ("0001_requests.sql".into(), "applied".into())
        ]
    );
    assert_eq!(app.count("select count(*) from requests").await, 2);
    assert_eq!(
        app.count("select count(*) from rustapex_schema_history")
            .await,
        2
    );

    // The application is live: published revision 1 from the package's document.
    let detail = app
        .call(
            Method::GET,
            &format!("/api/v1/applications/{SLUG}"),
            common::TOKEN,
            None,
        )
        .await;
    assert_eq!(detail.status, StatusCode::OK, "{}", detail.json);
    assert_eq!(
        detail.json["application"]["published_revision"], 1,
        "{}",
        detail.json
    );

    // The same package again: nothing runs, nothing new goes live, the seed is not repeated.
    let again = app.deploy(&v1()).await;
    assert_eq!(again.status, StatusCode::OK, "{}", again.json);
    assert_eq!(again.json["deployment"]["published"], false);
    assert_eq!(again.json["deployment"]["created"], false);
    assert_eq!(again.json["deployment"]["revision"], 1);
    assert!(outcomes(&again).iter().all(|(_, o)| o == "already_applied"));
    assert_eq!(app.count("select count(*) from requests").await, 2);

    let list = app.deployments().await;
    assert_eq!(list.len(), 2);
    assert!(list.iter().all(|d| d["status"] == "succeeded"));
    assert_eq!(app.audit_actions().await, ["deploy", "deploy"]);
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn a_new_version_runs_only_its_new_scripts_and_rolls_back_metadata_only(pool: PgPool) {
    let app = App::new(pool).await;
    assert_eq!(app.deploy(&v1()).await.status, StatusCode::OK);
    let v2 = package(
        "1.1.0",
        &["id", "title", "amount"],
        vec![
            script(ScriptKind::Migration, "0001_create_requests.sql", CREATE),
            script(ScriptKind::Migration, "0002_add_amount.sql", ADD_AMOUNT),
            script(ScriptKind::Seed, "0001_requests.sql", SEED),
        ],
    );
    let r = app.deploy(&v2).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.json);
    assert_eq!(r.json["deployment"]["revision"], 2);
    assert_eq!(
        outcomes(&r)
            .into_iter()
            .filter(|(_, o)| o == "applied")
            .map(|(n, _)| n)
            .collect::<Vec<_>>(),
        ["0002_add_amount.sql"]
    );
    let version: String = sqlx::query_scalar(
        "select version::text from rustapex_schema_history where name = '0002_add_amount.sql'",
    )
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(version, "1.1.0");

    // Rolling back restores the metadata of 1.0.0; the column stays (expand/contract).
    let back = app
        .call(
            Method::POST,
            &format!("/api/v1/applications/{SLUG}/rollback"),
            common::TOKEN,
            Some(json!({ "revision": 1 }).to_string()),
        )
        .await;
    assert_eq!(back.status, StatusCode::OK, "{}", back.json);
    assert_eq!(
        app.count(
            "select count(*) from information_schema.columns
              where table_name = 'requests' and column_name = 'amount'"
        )
        .await,
        1
    );
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn a_changed_applied_script_stops_the_deployment_before_anything_runs(pool: PgPool) {
    let app = App::new(pool).await;
    assert_eq!(app.deploy(&v1()).await.status, StatusCode::OK);
    let changed = package(
        "1.1.0",
        &["id", "title", "amount"],
        vec![
            script(
                ScriptKind::Migration,
                "0001_create_requests.sql",
                &format!("{CREATE} -- edited"),
            ),
            script(ScriptKind::Migration, "0002_add_amount.sql", ADD_AMOUNT),
        ],
    );
    let r = app.deploy(&changed).await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY, "{}", r.json);
    assert_eq!(r.json["error"]["code"], "deployment_failed");
    let message = r.json["error"]["message"].as_str().unwrap();
    assert!(
        message.contains("changed after it was applied"),
        "{message}"
    );
    // 0002 did not run, and the live revision is still 1.
    assert_eq!(
        app.count(
            "select count(*) from information_schema.columns
              where table_name = 'requests' and column_name = 'amount'"
        )
        .await,
        0
    );
    let list = app.deployments().await;
    assert_eq!(list[0]["status"], "failed");
    assert_eq!(list[0]["revision"], 1, "what stayed live");
    assert!(
        list[0]["error"]
            .as_str()
            .unwrap()
            .contains("0001_create_requests.sql")
    );
    assert_eq!(app.audit_actions().await, ["deploy", "deploy_failed"]);
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn a_failing_script_rolls_its_datasource_back(pool: PgPool) {
    let app = App::new(pool).await;
    let broken = package(
        "1.0.0",
        &["id", "title"],
        vec![
            script(ScriptKind::Migration, "0001_create_requests.sql", CREATE),
            script(
                ScriptKind::Migration,
                "0002_broken.sql",
                "alter table nowhere add x int;",
            ),
        ],
    );
    let r = app.deploy(&broken).await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY, "{}", r.json);
    assert!(
        r.json["error"]["message"]
            .as_str()
            .unwrap()
            .contains("0002_broken.sql"),
        "{}",
        r.json
    );
    // Neither the table of 0001 nor the history table exists; no application was created.
    assert_eq!(
        app.count("select count(*) from pg_tables where tablename in ('requests', 'rustapex_schema_history')")
            .await,
        0
    );
    let detail = app
        .call(
            Method::GET,
            &format!("/api/v1/applications/{SLUG}"),
            common::TOKEN,
            None,
        )
        .await;
    assert_eq!(detail.status, StatusCode::NOT_FOUND);
    assert_eq!(app.deployments().await[0]["status"], "failed");
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn a_new_script_numbered_below_an_applied_one_is_refused(pool: PgPool) {
    let app = App::new(pool).await;
    let first = package(
        "1.0.0",
        &["id", "title"],
        vec![
            script(ScriptKind::Migration, "0001_create_requests.sql", CREATE),
            script(ScriptKind::Migration, "0003_add_amount.sql", ADD_AMOUNT),
        ],
    );
    assert_eq!(app.deploy(&first).await.status, StatusCode::OK);
    let late = package(
        "1.0.1",
        &["id", "title"],
        vec![
            script(ScriptKind::Migration, "0001_create_requests.sql", CREATE),
            script(
                ScriptKind::Migration,
                "0002_index.sql",
                "create index on requests (title);",
            ),
            script(ScriptKind::Migration, "0003_add_amount.sql", ADD_AMOUNT),
        ],
    );
    let r = app.deploy(&late).await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY, "{}", r.json);
    assert!(
        r.json["error"]["message"]
            .as_str()
            .unwrap()
            .contains("numbered below"),
        "{}",
        r.json
    );
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn metadata_that_does_not_fit_the_migrated_model_is_not_published(pool: PgPool) {
    let app = App::new(pool).await;
    // The report names a column no script creates.
    let p = package(
        "1.0.0",
        &["id", "title", "missing"],
        vec![script(
            ScriptKind::Migration,
            "0001_create_requests.sql",
            CREATE,
        )],
    );
    let r = app.deploy(&p).await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY, "{}", r.json);
    assert_eq!(r.json["error"]["code"], "invalid_metadata", "{}", r.json);
    // Migrations are forward-only: they stay; the application is created but not published.
    assert_eq!(
        app.count("select count(*) from rustapex_schema_history")
            .await,
        1
    );
    assert_eq!(app.deployments().await[0]["status"], "failed");
    let detail = app
        .call(
            Method::GET,
            &format!("/api/v1/applications/{SLUG}"),
            common::TOKEN,
            None,
        )
        .await;
    assert_eq!(
        detail.json["application"]["published_revision"],
        Value::Null
    );
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn tampered_or_malformed_packages_are_refused_without_a_trace(pool: PgPool) {
    let app = App::new(pool).await;
    let mut tampered = v1();
    tampered["migrations"][0]["content"] = "drop table platform_users;".into();
    let r = app.deploy(&tampered).await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY, "{}", r.json);
    assert_eq!(r.json["error"]["code"], "invalid_package");

    let mut wrong_digest = v1();
    wrong_digest["digest"] = "sha256:00".into();
    assert_eq!(
        app.deploy(&wrong_digest).await.json["error"]["code"],
        "invalid_package"
    );

    let r = app
        .call(
            Method::POST,
            "/api/v1/deployments",
            &app.deploy_token,
            Some("not json".to_owned()),
        )
        .await;
    assert_eq!(r.json["error"]["code"], "invalid_package");

    assert!(app.deployments().await.is_empty());
    assert_eq!(
        app.count("select count(*) from pg_tables where tablename = 'requests'")
            .await,
        0
    );
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn deploying_needs_the_apps_deploy_permission(pool: PgPool) {
    let app = App::new(pool).await;
    let dev_token = common::new_token();
    common::seed_user(
        &app.pool,
        "dev",
        &["DEVELOPER"],
        Some((&dev_token, &["apps:read", "apps:write"])),
    )
    .await;
    let as_dev = app
        .call(
            Method::POST,
            "/api/v1/deployments",
            &dev_token,
            Some(v1().to_string()),
        )
        .await;
    assert_eq!(as_dev.status, StatusCode::FORBIDDEN, "{}", as_dev.json);
    assert!(
        as_dev.json["error"]["message"]
            .as_str()
            .unwrap()
            .contains("apps:deploy")
    );
    // An ADMIN token without the scope is refused too.
    let no_scope = app
        .call(
            Method::POST,
            "/api/v1/deployments",
            common::TOKEN,
            Some(v1().to_string()),
        )
        .await;
    assert_eq!(no_scope.status, StatusCode::FORBIDDEN);
    // Nothing ran, and each refusal left an `access_denied` event.
    assert_eq!(
        app.count("select count(*) from pg_tables where tablename = 'requests'")
            .await,
        0
    );
    assert_eq!(
        app.count("select count(*) from audit_logs where action = 'access_denied'")
            .await,
        2
    );
    // Reading the deployments needs only apps:read.
    let list = app
        .call(Method::GET, "/api/v1/deployments", &dev_token, None)
        .await;
    assert_eq!(list.status, StatusCode::OK, "{}", list.json);
}

// --- Environments and approval (E10-007, ADR-0034) ----------------------------------------

const APPROVER_TOKEN: &str = "rpx_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

async fn production(pool: PgPool) -> App {
    let app = App::in_environment(pool, EnvironmentConfig::new("production", true).unwrap()).await;
    common::seed_user(
        &app.pool,
        "approver",
        &["ADMIN"],
        Some((
            APPROVER_TOKEN,
            &["apps:read", "apps:write", "deployments:approve"],
        )),
    )
    .await;
    app
}

impl App {
    async fn decide(&self, id: &Value, what: &str, token: &str, comment: Option<&str>) -> Reply {
        let body = comment.map(|c| json!({ "comment": c }).to_string());
        self.call(
            Method::POST,
            &format!("/api/v1/deployments/{}/{what}", id.as_str().unwrap()),
            token,
            body,
        )
        .await
    }

    async fn live_revision(&self) -> Value {
        let detail = self
            .call(
                Method::GET,
                &format!("/api/v1/applications/{SLUG}"),
                common::TOKEN,
                None,
            )
            .await;
        detail.json["application"]["published_revision"].clone()
    }

    async fn requests_table(&self) -> i64 {
        self.count("select count(*) from pg_tables where tablename = 'requests'")
            .await
    }
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn production_deployments_wait_for_another_users_approval(pool: PgPool) {
    let app = production(pool).await;
    let env = app
        .call(Method::GET, "/api/v1/environment", common::TOKEN, None)
        .await;
    assert_eq!(env.status, StatusCode::OK, "{}", env.json);
    assert_eq!(env.json["name"], "production");
    assert_eq!(env.json["deploy_approval"], "required");

    let requested = app.deploy(&v1()).await;
    assert_eq!(requested.status, StatusCode::ACCEPTED, "{}", requested.json);
    let d = &requested.json["deployment"];
    assert_eq!(d["status"], "pending");
    assert_eq!(d["environment"], "production");
    let id = d["id"].clone();
    // Nothing ran yet.
    assert_eq!(app.requests_table().await, 0);
    // One pending deployment per application.
    let second = app.deploy(&v1()).await;
    assert_eq!(second.status, StatusCode::CONFLICT, "{}", second.json);

    // The requester cannot approve their own deployment, even as ADMIN with the scope.
    let own_token = common::new_token();
    let admin_id: uuid::Uuid =
        sqlx::query_scalar("select id from platform_users where username = $1")
            .bind(common::ADMIN_USER)
            .fetch_one(&app.pool)
            .await
            .unwrap();
    common::add_token(
        &app.pool,
        admin_id,
        &own_token,
        &["apps:read", "apps:write", "deployments:approve"],
        None,
    )
    .await;
    let own = app.decide(&id, "approve", &own_token, None).await;
    assert_eq!(own.status, StatusCode::FORBIDDEN, "{}", own.json);
    // Approving needs the permission: the deploy token lacks it.
    let no_scope = app.decide(&id, "approve", &app.deploy_token, None).await;
    assert_eq!(no_scope.status, StatusCode::FORBIDDEN);

    let approved = app
        .decide(&id, "approve", APPROVER_TOKEN, Some("checked in QA"))
        .await;
    assert_eq!(approved.status, StatusCode::OK, "{}", approved.json);
    let d = &approved.json["deployment"];
    assert_eq!(d["status"], "succeeded");
    assert_eq!(d["decided_by"], "approver");
    assert_eq!(d["published"], true);
    assert_eq!(app.requests_table().await, 1);
    assert_eq!(app.count("select count(*) from requests").await, 2);
    assert_eq!(app.live_revision().await, 1);

    let stored = app.deployments().await;
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0]["status"], "succeeded");
    assert_eq!(stored[0]["decided_by"], "approver");
    assert_eq!(stored[0]["decision_comment"], "checked in QA");
    assert_eq!(
        app.audit_actions().await,
        ["deploy_requested", "deploy_approved", "deploy"]
    );
    // Decided once only.
    let again = app.decide(&id, "approve", APPROVER_TOKEN, None).await;
    assert_eq!(again.status, StatusCode::CONFLICT);
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn production_metadata_changes_only_through_approved_deployments(pool: PgPool) {
    let app = production(pool).await;
    for package in [
        v1(),
        package(
            "1.1.0",
            &["id", "title", "amount"],
            vec![
                script(ScriptKind::Migration, "0001_create_requests.sql", CREATE),
                script(ScriptKind::Migration, "0002_add_amount.sql", ADD_AMOUNT),
                script(ScriptKind::Seed, "0001_requests.sql", SEED),
            ],
        ),
    ] {
        let r = app.deploy(&package).await;
        assert_eq!(r.status, StatusCode::ACCEPTED, "{}", r.json);
        let ok = app
            .decide(&r.json["deployment"]["id"], "approve", APPROVER_TOKEN, None)
            .await;
        assert_eq!(ok.status, StatusCode::OK, "{}", ok.json);
    }
    assert_eq!(app.live_revision().await, 2);

    // Direct changes are refused, also for ADMIN.
    for (method, uri, body) in [
        (
            Method::POST,
            format!("/api/v1/applications/{SLUG}/publish"),
            None,
        ),
        (
            Method::PUT,
            format!("/api/v1/applications/{SLUG}/draft"),
            Some(json!({}).to_string()),
        ),
        (
            Method::POST,
            "/api/v1/applications".to_owned(),
            Some(json!({}).to_string()),
        ),
        (Method::DELETE, format!("/api/v1/applications/{SLUG}"), None),
    ] {
        let r = app.call(method.clone(), &uri, common::TOKEN, body).await;
        assert_eq!(r.status, StatusCode::CONFLICT, "{method} {uri}: {}", r.json);
        assert_eq!(r.json["error"]["code"], "protected_environment");
    }

    // A rollback is a deployment too: requested, then approved by someone else.
    let requested = app
        .call(
            Method::POST,
            &format!("/api/v1/applications/{SLUG}/rollback"),
            &app.deploy_token,
            Some(json!({ "revision": 1 }).to_string()),
        )
        .await;
    assert_eq!(requested.status, StatusCode::ACCEPTED, "{}", requested.json);
    let d = &requested.json["deployment"];
    assert_eq!(d["kind"], "rollback");
    assert_eq!(d["target_revision"], 1);
    assert_eq!(
        app.live_revision().await,
        2,
        "nothing changed before approval"
    );
    // A rollback has no package to fetch.
    let none = app
        .call(
            Method::GET,
            &format!("/api/v1/deployments/{}/package", d["id"].as_str().unwrap()),
            common::TOKEN,
            None,
        )
        .await;
    assert_eq!(none.status, StatusCode::NOT_FOUND);
    let done = app.decide(&d["id"], "approve", APPROVER_TOKEN, None).await;
    assert_eq!(done.status, StatusCode::OK, "{}", done.json);
    assert_eq!(done.json["deployment"]["revision"], 1);
    assert_eq!(app.live_revision().await, 1);
    // Metadata only: the column of 1.1.0 stays.
    assert_eq!(
        app.count(
            "select count(*) from information_schema.columns
              where table_name = 'requests' and column_name = 'amount'"
        )
        .await,
        1
    );
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn a_pending_deployment_can_be_withdrawn_or_rejected(pool: PgPool) {
    let app = production(pool).await;
    let first = app.deploy(&v1()).await;
    let id = first.json["deployment"]["id"].clone();
    // The requester withdraws it.
    let withdrawn = app.decide(&id, "reject", &app.deploy_token, None).await;
    assert_eq!(withdrawn.status, StatusCode::OK, "{}", withdrawn.json);
    assert_eq!(withdrawn.json["deployment"]["status"], "rejected");

    let second = app.deploy(&v1()).await;
    assert_eq!(second.status, StatusCode::ACCEPTED, "{}", second.json);
    let id = second.json["deployment"]["id"].clone();
    // Someone else without the permission may not reject it.
    let dev_token = common::new_token();
    common::seed_user(
        &app.pool,
        "dev",
        &["DEVELOPER"],
        Some((&dev_token, &["apps:read", "apps:write"])),
    )
    .await;
    let by_dev = app.decide(&id, "reject", &dev_token, None).await;
    assert_eq!(by_dev.status, StatusCode::FORBIDDEN, "{}", by_dev.json);
    let rejected = app
        .decide(&id, "reject", APPROVER_TOKEN, Some("not this week"))
        .await;
    assert_eq!(rejected.status, StatusCode::OK, "{}", rejected.json);
    assert_eq!(app.requests_table().await, 0);
    let list = app.deployments().await;
    assert!(list.iter().all(|d| d["status"] == "rejected"));
    assert_eq!(list[0]["decision_comment"], "not this week");
    let late = app.decide(&id, "approve", APPROVER_TOKEN, None).await;
    assert_eq!(late.status, StatusCode::CONFLICT);
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn a_deployed_package_can_be_fetched_and_promoted(pool: PgPool) {
    let app = App::new(pool).await;
    let sent = v1();
    let first = app.deploy(&sent).await;
    assert_eq!(first.status, StatusCode::OK, "{}", first.json);
    let id = first.json["deployment"]["id"].as_str().unwrap().to_owned();
    // The stored package is the one that was sent, so it can go to the next environment.
    let fetched = app
        .call(
            Method::GET,
            &format!("/api/v1/deployments/{id}/package"),
            common::TOKEN,
            None,
        )
        .await;
    assert_eq!(fetched.status, StatusCode::OK);
    assert_eq!(fetched.json, sent);

    // Promotion: the same package with where it came from.
    let promoted = app
        .call(
            Method::POST,
            "/api/v1/deployments",
            &app.deploy_token,
            Some(
                json!({
                    "package": fetched.json,
                    "promoted_from": { "environment": "qa", "deployment": id }
                })
                .to_string(),
            ),
        )
        .await;
    assert_eq!(promoted.status, StatusCode::OK, "{}", promoted.json);
    let detail = app
        .call(
            Method::GET,
            &format!(
                "/api/v1/deployments/{}",
                promoted.json["deployment"]["id"].as_str().unwrap()
            ),
            common::TOKEN,
            None,
        )
        .await;
    assert_eq!(
        detail.json["deployment"]["promoted_from"]["environment"],
        "qa"
    );
    assert_eq!(detail.json["deployment"]["environment"], "development");

    // Unknown wrapper fields and malformed origins are refused.
    let extra = app
        .call(
            Method::POST,
            "/api/v1/deployments",
            &app.deploy_token,
            Some(json!({ "package": sent, "approved": true }).to_string()),
        )
        .await;
    assert_eq!(
        extra.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        extra.json
    );
    let bad_origin = app
        .call(
            Method::POST,
            "/api/v1/deployments",
            &app.deploy_token,
            Some(json!({ "package": sent, "promoted_from": { "environment": "qa" } }).to_string()),
        )
        .await;
    assert_eq!(
        bad_origin.status,
        StatusCode::BAD_REQUEST,
        "{}",
        bad_origin.json
    );
    // Filters.
    let pending = app
        .call(
            Method::GET,
            "/api/v1/deployments?status=pending",
            common::TOKEN,
            None,
        )
        .await;
    assert_eq!(pending.json["deployments"].as_array().unwrap().len(), 0);
    let bad = app
        .call(
            Method::GET,
            "/api/v1/deployments?status=nope",
            common::TOKEN,
            None,
        )
        .await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);
    let unknown = app
        .call(
            Method::GET,
            &format!("/api/v1/deployments/{}", uuid::Uuid::new_v4()),
            common::TOKEN,
            None,
        )
        .await;
    assert_eq!(unknown.status, StatusCode::NOT_FOUND);
}
