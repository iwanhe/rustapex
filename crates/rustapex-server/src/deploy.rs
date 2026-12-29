//! Deploying an application package (E10-006, ADR-0033).
//!
//! A deployment runs, in this order:
//!
//! 1. a per-application lock, so two deployments of one application never overlap (409);
//! 2. for every datasource with scripts, one transaction on that datasource: the data-model
//!    migrations, then the seed scripts, each at most once. What ran is recorded in the
//!    datasource's own `rustapex_schema_history` table in the same transaction, so a script and
//!    its record commit together. A script recorded with another checksum (changed after it was
//!    applied), or a new script numbered below one already applied, stops the deployment
//!    before anything runs on that datasource; a failing script rolls its datasource back;
//! 3. the metadata: the application is created, or the package's document becomes its draft,
//!    and the draft is verified against the catalogue and published — unless that document is
//!    already live, which makes deploying the same package twice a no-op;
//! 4. a row in `application_deployments` and an audit record, also for a failed deployment.
//!
//! Migrations are forward-only: rolling an application back restores its metadata, never its
//! data model, so scripts are written expand/contract (the previous version keeps working).
//! Several datasources cannot change atomically together; a failure on the second leaves the
//! first migrated, which expand/contract scripts tolerate, and the next deployment continues.

use std::collections::BTreeMap;

use rustapex_db::{DatabaseAdapter, DatabaseTransaction, QueryRequest, TransactionOptions, Value};
use rustapex_metadata::ValidatedDefinition;
use rustapex_metadata::package::{Package, PackageScript, ScriptKind};
use serde::Serialize;
use serde_json::json;
use sqlx::PgPool;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use crate::store::{self, AuditContext};

/// `rustapex_schema_history`: the table each application datasource keeps its applied scripts
/// in, created on the first deployment that has scripts for it.
const CREATE_HISTORY: &str = "create table if not exists rustapex_schema_history (
   kind           varchar(20)   not null,
   name           varchar(200)  not null,
   checksum       varchar(64)   not null,
   deployment_id  uuid          not null,
   version        varchar(64)   not null,
   applied_by     varchar(200)  not null,
   applied_at     timestamptz   not null default now(),
   primary key (kind, name)
)";

const LOCK_HISTORY: &str = "lock table rustapex_schema_history in exclusive mode";

const READ_HISTORY: &str =
    "select kind::text, name::text, checksum::text from rustapex_schema_history";

const RECORD_SCRIPT: &str = "insert into rustapex_schema_history
   (kind, name, checksum, deployment_id, version, applied_by) values ($1, $2, $3, $4, $5, $6)";

/// What happened to one script.
#[derive(Debug, Clone, Serialize)]
pub struct ScriptOutcome {
    pub kind: ScriptKind,
    pub datasource: String,
    pub name: String,
    /// `applied` or `already_applied`.
    pub outcome: &'static str,
}

/// Result of a deployment, as stored and returned.
#[derive(Debug, Clone, Serialize)]
pub struct Deployment {
    pub id: Uuid,
    pub slug: String,
    pub version: String,
    pub package_digest: String,
    /// `succeeded` or `failed`.
    pub status: &'static str,
    /// Live revision after the deployment.
    pub revision: Option<i32>,
    /// A new revision went live.
    pub published: bool,
    /// The application did not exist before.
    pub created: bool,
    pub scripts: Vec<ScriptOutcome>,
    pub error: Option<String>,
    pub deployed_by: String,
    #[serde(with = "time::serde::rfc3339")]
    pub started_at: OffsetDateTime,
}

/// Why a deployment stopped.
enum Failure {
    /// Reported as a failed deployment (422 `deployment_failed`).
    Script(String),
    /// Another error, passed through (catalogue issues, unavailable datasource, …), recorded
    /// with its message.
    Api(ApiError),
}

/// Deploys a verified package. A failure is recorded and then returned as the error.
pub async fn deploy(
    state: &AppState,
    package: &Package,
    validated: &ValidatedDefinition,
    ctx: &AuditContext,
) -> ApiResult<Deployment> {
    let pool = state.pool();
    let ws = store::default_workspace(pool).await?;
    let slug = validated.definition.application.slug.clone();

    // Held for the whole deployment; rolling the transaction back releases the lock.
    let mut lock = pool.begin().await?;
    let locked: bool =
        sqlx::query_scalar("select pg_try_advisory_xact_lock(hashtextextended($1, 0))")
            .bind(format!("rustapex.deploy:{ws}:{slug}"))
            .fetch_one(&mut *lock)
            .await?;
    if !locked {
        return Err(ApiError::Conflict(format!(
            "another deployment of `{slug}` is running; try again when it has finished"
        )));
    }

    let mut deployment = Deployment {
        id: rustapex_core::new_id(),
        slug: slug.clone(),
        version: package.application.version.clone(),
        package_digest: package.digest.clone(),
        status: "succeeded",
        revision: None,
        published: false,
        created: false,
        scripts: Vec::new(),
        error: None,
        deployed_by: ctx.actor.clone(),
        started_at: OffsetDateTime::now_utc(),
    };
    let result = run(state, ws, package, validated, ctx, &mut deployment).await;
    let failure = match result {
        Ok(()) => None,
        Err(Failure::Script(message)) => Some((
            message.clone(),
            ApiError::DeploymentFailed(format!(
                "deployment {} of `{slug}` failed: {message}",
                deployment.id
            )),
        )),
        Err(Failure::Api(e)) => Some((e.to_string(), e)),
    };
    if let Some((message, _)) = &failure {
        deployment.status = "failed";
        deployment.error = Some(message.clone());
    }
    let application = store::get_application(pool, ws, &slug).await.ok();
    if deployment.revision.is_none() {
        // A failed deployment reports what stayed live.
        deployment.revision = application.as_ref().and_then(|a| a.published_revision);
    }
    let application_id = application.map(|a| a.id);
    record(pool, ws, application_id, &deployment, ctx).await?;
    lock.rollback().await?;
    tracing::info!(%slug, id = %deployment.id, status = deployment.status, "deployment finished");
    match failure {
        Some((_, error)) => Err(error),
        None => Ok(deployment),
    }
}

async fn run(
    state: &AppState,
    ws: Uuid,
    package: &Package,
    validated: &ValidatedDefinition,
    ctx: &AuditContext,
    deployment: &mut Deployment,
) -> Result<(), Failure> {
    let pool = state.pool();
    let def = &validated.definition;
    let existing = match store::get_application(pool, ws, &def.application.slug).await {
        Ok(app) => Some(app),
        Err(ApiError::NotFound(_)) => None,
        Err(e) => return Err(Failure::Api(e)),
    };
    if let Some(app) = &existing
        && app.app_key != def.application.id
    {
        return Err(Failure::Api(ApiError::Conflict(format!(
            "application `{}` on this server has id `{}`, the package has `{}`",
            app.slug, app.app_key, def.application.id
        ))));
    }

    for name in package.script_datasources() {
        let ds = def.datasources.get(name).ok_or_else(|| {
            Failure::Script(format!("the application has no datasource `{name}`"))
        })?;
        let adapter = state
            .datasources()
            .adapter(ds)
            .map_err(|e| Failure::Api(e.into()))?;
        let outcomes = apply_scripts(adapter.as_ref(), package, name, deployment.id, ctx).await?;
        deployment.scripts.extend(outcomes);
        // Tables may have appeared: the next catalogue check must read them again.
        crate::catalog::invalidate(def, state.datasources());
    }

    // Metadata: create, or make the package's document the draft, then publish it.
    if existing.is_none() {
        store::create_application(pool, ws, validated, ctx)
            .await
            .map_err(Failure::Api)?;
        deployment.created = true;
    } else {
        store::save_draft(pool, ws, &def.application.slug, validated, None, ctx)
            .await
            .map_err(Failure::Api)?;
    }
    let app = store::get_application(pool, ws, &def.application.slug)
        .await
        .map_err(Failure::Api)?;
    let draft = store::get_draft(pool, app.id).await.map_err(Failure::Api)?;
    match draft {
        Some(draft) if draft.info.checksum == validated.checksum => {
            crate::routes::applications::verify_catalog(state, &draft.definition)
                .await
                .map_err(Failure::Api)?;
            let info = store::publish(pool, ws, &def.application.slug, &draft.info.checksum, ctx)
                .await
                .map_err(Failure::Api)?;
            state.metadata_cache().invalidate(ws, &def.application.slug);
            deployment.revision = Some(info.revision);
            deployment.published = true;
        }
        _ => {
            // The document is already live (saving it changed nothing).
            deployment.revision = app.published_revision;
        }
    }
    Ok(())
}

/// Runs the pending scripts of one datasource in one transaction.
async fn apply_scripts(
    adapter: &dyn DatabaseAdapter,
    package: &Package,
    datasource: &str,
    deployment_id: Uuid,
    ctx: &AuditContext,
) -> Result<Vec<ScriptOutcome>, Failure> {
    let db =
        |e: rustapex_db::DatabaseError| Failure::Script(format!("datasource `{datasource}`: {e}"));
    let mut tx = adapter
        .begin(TransactionOptions::default())
        .await
        .map_err(db)?;
    tx.execute(QueryRequest::new(CREATE_HISTORY, vec![]))
        .await
        .map_err(db)?;
    tx.execute(QueryRequest::new(LOCK_HISTORY, vec![]))
        .await
        .map_err(db)?;
    let applied = read_history(tx.as_mut()).await.map_err(db)?;

    // Check everything before running anything.
    let mut pending: Vec<(ScriptKind, &PackageScript)> = Vec::new();
    let mut outcomes = Vec::new();
    for kind in [ScriptKind::Migration, ScriptKind::Seed] {
        let highest = applied
            .keys()
            .filter(|(k, _)| k == kind.as_str())
            .filter_map(|(_, name)| rustapex_metadata::package::script_number(name))
            .max();
        for script in package.scripts(kind, datasource) {
            let label = format!("{}/{datasource}/{}", kind.directory(), script.name);
            match applied.get(&(kind.as_str().to_owned(), script.name.clone())) {
                Some(checksum) if *checksum == script.sha256 => outcomes.push(ScriptOutcome {
                    kind,
                    datasource: datasource.to_owned(),
                    name: script.name.clone(),
                    outcome: "already_applied",
                }),
                Some(_) => {
                    return Err(Failure::Script(format!(
                        "{label} was changed after it was applied; applied scripts are never \
                         changed, add a new script instead"
                    )));
                }
                None => {
                    if let Some(highest) = highest
                        && script.number() <= highest
                    {
                        return Err(Failure::Script(format!(
                            "{label} is new but numbered below a script already applied \
                             (number {highest}); give it a higher number"
                        )));
                    }
                    pending.push((kind, script));
                }
            }
        }
    }

    for (kind, script) in pending {
        let label = format!("{}/{datasource}/{}", kind.directory(), script.name);
        tx.run_script(&script.content)
            .await
            .map_err(|e| Failure::Script(format!("{label}: {e}")))?;
        tx.execute(QueryRequest::new(
            RECORD_SCRIPT,
            vec![
                Value::Text(kind.as_str().to_owned()),
                Value::Text(script.name.clone()),
                Value::Text(script.sha256.clone()),
                Value::Uuid(deployment_id),
                Value::Text(package.application.version.clone()),
                Value::Text(ctx.actor.clone()),
            ],
        ))
        .await
        .map_err(|e| Failure::Script(format!("{label}: {e}")))?;
        outcomes.push(ScriptOutcome {
            kind,
            datasource: datasource.to_owned(),
            name: script.name.clone(),
            outcome: "applied",
        });
    }
    tx.commit().await.map_err(db)?;
    Ok(outcomes)
}

async fn read_history(
    tx: &mut dyn DatabaseTransaction,
) -> Result<BTreeMap<(String, String), String>, rustapex_db::DatabaseError> {
    let result = tx.query(QueryRequest::new(READ_HISTORY, vec![])).await?;
    let mut out = BTreeMap::new();
    for row in result.rows {
        if let [Value::Text(kind), Value::Text(name), Value::Text(checksum)] = row.as_slice() {
            out.insert((kind.clone(), name.clone()), checksum.clone());
        }
    }
    Ok(out)
}

/// Stores the deployment and its audit record in one transaction.
async fn record(
    pool: &PgPool,
    ws: Uuid,
    application_id: Option<Uuid>,
    d: &Deployment,
    ctx: &AuditContext,
) -> ApiResult<()> {
    let scripts = serde_json::to_value(&d.scripts).map_err(|e| ApiError::Internal(e.into()))?;
    let mut tx = pool.begin().await?;
    sqlx::query(
        "insert into application_deployments
            (id, workspace_id, application_id, slug, version, package_digest, status, revision,
             scripts, error, deployed_by, started_at)
         values ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)",
    )
    .bind(d.id)
    .bind(ws)
    .bind(application_id)
    .bind(&d.slug)
    .bind(&d.version)
    .bind(&d.package_digest)
    .bind(d.status)
    .bind(d.revision)
    .bind(&scripts)
    .bind(&d.error)
    .bind(&d.deployed_by)
    .bind(d.started_at)
    .execute(&mut *tx)
    .await?;
    let applied = d.scripts.iter().filter(|s| s.outcome == "applied").count();
    sqlx::query(
        "insert into audit_logs
            (id, workspace_id, application_id, actor, actor_id, action, object_type, object_id,
             new_data, ip_address, correlation_id)
         values ($1, $2, $3, $4, $5, $6, 'application_deployment', $7, $8, $9::inet, $10)",
    )
    .bind(rustapex_core::new_id())
    .bind(ws)
    .bind(application_id)
    .bind(&ctx.actor)
    .bind(ctx.actor_id)
    .bind(if d.status == "succeeded" {
        "deploy"
    } else {
        "deploy_failed"
    })
    .bind(&d.slug)
    .bind(json!({
        "deployment": d.id,
        "version": d.version,
        "package_digest": d.package_digest,
        "revision": d.revision,
        "published": d.published,
        "scripts_applied": applied,
        "error": d.error,
    }))
    .bind(&ctx.ip_address)
    .bind(&ctx.correlation_id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// A stored deployment, as listed.
#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct DeploymentRow {
    pub id: Uuid,
    pub slug: String,
    pub version: String,
    pub package_digest: String,
    pub status: String,
    pub revision: Option<i32>,
    pub scripts: serde_json::Value,
    pub error: Option<String>,
    pub deployed_by: String,
    #[serde(with = "time::serde::rfc3339")]
    pub started_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub finished_at: OffsetDateTime,
}

/// Deployments of the workspace, newest first, optionally of one application.
pub async fn list(pool: &PgPool, slug: Option<&str>, limit: i64) -> ApiResult<Vec<DeploymentRow>> {
    let ws = store::default_workspace(pool).await?;
    Ok(sqlx::query_as(
        "select id, slug, version, package_digest, status, revision, scripts, error, deployed_by,
                started_at, finished_at
           from application_deployments
          where workspace_id = $1 and ($2::text is null or slug = $2)
          order by started_at desc, finished_at desc
          limit $3",
    )
    .bind(ws)
    .bind(slug)
    .bind(limit)
    .fetch_all(pool)
    .await?)
}
