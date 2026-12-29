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
use rustapex_server::{AppState, StaticSecrets, router};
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
            router: router(AppState::with_secrets(pool.clone(), Arc::new(secrets))),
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
