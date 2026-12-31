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

use rustapex_db::{
    DatabaseAdapter, DatabaseTransaction, QueryRequest, TransactionOptions, Value as DbValue,
};
use rustapex_metadata::ValidatedDefinition;
use rustapex_metadata::package::{Package, PackageScript, ScriptKind};
use serde::Serialize;
use serde_json::{Value, json};
use sqlx::PgPool;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::authz::Principal;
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
    /// Environment of the server that ran (or will run) it.
    pub environment: String,
    /// `package` or `rollback`.
    pub kind: &'static str,
    pub slug: String,
    pub version: String,
    pub package_digest: Option<String>,
    /// `pending`, `rejected`, `succeeded` or `failed`.
    pub status: &'static str,
    /// Live revision after the deployment (or still live when it failed).
    pub revision: Option<i32>,
    /// For a rollback: the revision to make live again.
    pub target_revision: Option<i32>,
    /// A new revision went live.
    pub published: bool,
    /// The application did not exist before.
    pub created: bool,
    pub scripts: Vec<ScriptOutcome>,
    pub error: Option<String>,
    pub promoted_from: Option<Value>,
    /// Who requested it.
    pub deployed_by: String,
    /// Who approved or rejected it, where the environment needs approval.
    pub decided_by: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub started_at: OffsetDateTime,
}

/// What to deploy.
pub enum Request<'a> {
    Package {
        package: &'a Package,
        validated: &'a ValidatedDefinition,
        promoted_from: Option<Value>,
    },
    Rollback {
        slug: &'a str,
        revision: i32,
    },
}

/// Why a deployment stopped.
enum Failure {
    /// Reported as a failed deployment (422 `deployment_failed`).
    Script(String),
    /// Another error, passed through (catalogue issues, unavailable datasource, …), recorded
    /// with its message.
    Api(ApiError),
}

/// Requests a deployment. Where the environment needs approval it is stored as `pending` and
/// runs nothing (the caller answers 202); otherwise it runs now. A failure is recorded and
/// then returned as the error.
pub async fn request(
    state: &AppState,
    request: Request<'_>,
    caller: &Principal,
    ctx: &AuditContext,
) -> ApiResult<Deployment> {
    let pool = state.pool();
    let ws = store::default_workspace(pool).await?;
    let mut d = new_deployment(state, &request, ctx);
    let stored_package = match &request {
        Request::Package { package, .. } => {
            Some(serde_json::to_value(package).map_err(|e| ApiError::Internal(e.into()))?)
        }
        Request::Rollback { slug, revision } => {
            // The target must exist and be one a rollback can make live.
            let app = store::get_application(pool, ws, slug).await?;
            let target = store::get_version(pool, app.id, Some(*revision))
                .await?
                .ok_or_else(|| ApiError::NotFound(format!("revision {revision} not found")))?;
            if target.info.status != "superseded" {
                return Err(ApiError::Conflict(format!(
                    "revision {revision} is `{}`; only superseded revisions can be rolled back to",
                    target.info.status
                )));
            }
            d.version = target.info.version;
            d.revision = app.published_revision;
            None
        }
    };

    if state.environment_config().deploy_approval {
        d.status = "pending";
        insert(
            pool,
            ws,
            &d,
            stored_package.as_ref(),
            Some(caller.user.id),
            ctx,
        )
        .await?;
        audit(pool, ws, None, &d, "deploy_requested", ctx).await?;
        tracing::info!(slug = %d.slug, id = %d.id, kind = d.kind, "deployment waits for approval");
        return Ok(d);
    }

    let failure = execute(state, ws, &request, &mut d, ctx).await;
    finish_new(
        pool,
        ws,
        &mut d,
        stored_package.as_ref(),
        Some(caller.user.id),
        ctx,
        failure,
    )
    .await
}

fn new_deployment(state: &AppState, request: &Request<'_>, ctx: &AuditContext) -> Deployment {
    let (kind, slug, version, digest, target, promoted_from) = match request {
        Request::Package {
            package,
            validated,
            promoted_from,
        } => (
            "package",
            validated.definition.application.slug.clone(),
            package.application.version.clone(),
            Some(package.digest.clone()),
            None,
            promoted_from.clone(),
        ),
        Request::Rollback { slug, revision } => (
            "rollback",
            (*slug).to_owned(),
            String::new(),
            None,
            Some(*revision),
            None,
        ),
    };
    Deployment {
        id: rustapex_core::new_id(),
        environment: state.environment_config().name.clone(),
        kind,
        slug,
        version,
        package_digest: digest,
        status: "succeeded",
        revision: None,
        target_revision: target,
        published: false,
        created: false,
        scripts: Vec::new(),
        error: None,
        promoted_from,
        deployed_by: ctx.actor.clone(),
        decided_by: None,
        started_at: OffsetDateTime::now_utc(),
    }
}

/// Runs a deployment under the per-application lock and returns how it failed, if it did.
async fn execute(
    state: &AppState,
    ws: Uuid,
    request: &Request<'_>,
    d: &mut Deployment,
    ctx: &AuditContext,
) -> Option<(String, ApiError)> {
    let pool = state.pool();
    let lock = match try_lock(pool, ws, &d.slug).await {
        Ok(lock) => lock,
        Err(e) => return Some((e.to_string(), e)),
    };
    let result = match request {
        Request::Package {
            package, validated, ..
        } => run(state, ws, package, validated, ctx, d).await,
        Request::Rollback { slug, revision } => rollback(state, ws, slug, *revision, ctx, d).await,
    };
    if let Err(e) = lock.rollback().await {
        tracing::warn!(error = %e, "releasing the deployment lock");
    }
    match result {
        Ok(()) => None,
        Err(Failure::Script(message)) => Some((
            message.clone(),
            ApiError::DeploymentFailed(format!(
                "deployment {} of `{}` failed: {message}",
                d.id, d.slug
            )),
        )),
        Err(Failure::Api(e)) => Some((e.to_string(), e)),
    }
}

/// Held for the whole deployment; rolling the transaction back releases the lock.
async fn try_lock(
    pool: &PgPool,
    ws: Uuid,
    slug: &str,
) -> ApiResult<sqlx::Transaction<'static, sqlx::Postgres>> {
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
    Ok(lock)
}

/// Sets the outcome of a run on `d`, notes what stayed live after a failure.
async fn settle(pool: &PgPool, ws: Uuid, d: &mut Deployment, failure: &Option<(String, ApiError)>) {
    if let Some((message, _)) = failure {
        d.status = "failed";
        d.error = Some(message.clone());
    } else {
        d.status = "succeeded";
    }
    if failure.is_some() || d.revision.is_none() {
        // What is live now.
        if let Ok(app) = store::get_application(pool, ws, &d.slug).await {
            d.revision = app.published_revision;
        }
    }
}

async fn finish_new(
    pool: &PgPool,
    ws: Uuid,
    d: &mut Deployment,
    package: Option<&Value>,
    requested_by: Option<Uuid>,
    ctx: &AuditContext,
    failure: Option<(String, ApiError)>,
) -> ApiResult<Deployment> {
    settle(pool, ws, d, &failure).await;
    insert(pool, ws, d, package, requested_by, ctx).await?;
    let app_id = store::get_application(pool, ws, &d.slug)
        .await
        .ok()
        .map(|a| a.id);
    let action = if failure.is_some() {
        "deploy_failed"
    } else {
        "deploy"
    };
    audit(pool, ws, app_id, d, action, ctx).await?;
    tracing::info!(slug = %d.slug, id = %d.id, status = d.status, "deployment finished");
    match failure {
        Some((_, e)) => Err(e),
        None => Ok(d.clone()),
    }
}

/// A deployment that waits for approval.
struct Pending {
    deployment: Deployment,
    package: Option<Value>,
    requested_by_id: Option<Uuid>,
}

async fn load_pending(pool: &PgPool, ws: Uuid, id: Uuid) -> ApiResult<Pending> {
    let row: Option<DeploymentRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "select {ROW_COLUMNS} from application_deployments where workspace_id = $1 and id = $2"
    )))
    .bind(ws)
    .bind(id)
    .fetch_optional(pool)
    .await?;
    let row = row.ok_or_else(|| ApiError::NotFound(format!("deployment {id} not found")))?;
    if row.status != "pending" {
        return Err(ApiError::Conflict(format!(
            "deployment {id} is `{}`, not waiting for approval",
            row.status
        )));
    }
    let (package, requested_by_id): (Option<Value>, Option<Uuid>) = sqlx::query_as(
        "select package, requested_by_id from application_deployments where id = $1",
    )
    .bind(id)
    .fetch_one(pool)
    .await?;
    let deployment = Deployment {
        id: row.id,
        environment: row.environment,
        kind: if row.kind == "rollback" {
            "rollback"
        } else {
            "package"
        },
        slug: row.slug,
        version: row.version,
        package_digest: row.package_digest,
        status: "pending",
        revision: row.revision,
        target_revision: row.target_revision,
        published: false,
        created: false,
        scripts: Vec::new(),
        error: None,
        promoted_from: row.promoted_from,
        deployed_by: row.deployed_by,
        decided_by: None,
        started_at: row.started_at,
    };
    Ok(Pending {
        deployment,
        package,
        requested_by_id,
    })
}

fn is_requester(pending: &Pending, caller: &Principal) -> bool {
    pending.requested_by_id == Some(caller.user.id)
        || (pending.requested_by_id.is_none()
            && pending
                .deployment
                .deployed_by
                .eq_ignore_ascii_case(&caller.user.username))
}

/// Approves a pending deployment and runs it. Nobody approves their own request.
pub async fn approve(
    state: &AppState,
    id: Uuid,
    caller: &Principal,
    comment: Option<String>,
    ctx: &AuditContext,
) -> ApiResult<Deployment> {
    let pool = state.pool();
    let ws = store::default_workspace(pool).await?;
    let pending = load_pending(pool, ws, id).await?;
    if is_requester(&pending, caller) {
        return Err(ApiError::Forbidden(format!(
            "you requested deployment {id}; another user with `deployments:approve` must \
             approve it"
        )));
    }
    // Claim it: of two approvals at once, one runs it.
    let claimed = sqlx::query(
        "update application_deployments
            set decided_by = $1, decided_by_id = $2, decided_at = now(), decision_comment = $3
          where id = $4 and status = 'pending' and decided_at is null",
    )
    .bind(&ctx.actor)
    .bind(caller.user.id)
    .bind(&comment)
    .bind(id)
    .execute(pool)
    .await?;
    if claimed.rows_affected() == 0 {
        return Err(ApiError::Conflict(format!(
            "deployment {id} is already being decided"
        )));
    }
    let mut d = pending.deployment;
    d.decided_by = Some(ctx.actor.clone());
    let app_id = store::get_application(pool, ws, &d.slug)
        .await
        .ok()
        .map(|a| a.id);
    audit(pool, ws, app_id, &d, "deploy_approved", ctx).await?;

    let failure = match (d.kind, &pending.package, d.target_revision) {
        ("package", Some(stored), _) => match verify_stored(stored) {
            Ok((package, validated)) => {
                let request = Request::Package {
                    package: &package,
                    validated: &validated,
                    promoted_from: d.promoted_from.clone(),
                };
                execute(state, ws, &request, &mut d, ctx).await
            }
            Err(e) => Some((e.to_string(), e)),
        },
        ("rollback", _, Some(revision)) => {
            let slug = d.slug.clone();
            let request = Request::Rollback {
                slug: &slug,
                revision,
            };
            execute(state, ws, &request, &mut d, ctx).await
        }
        _ => {
            let e = ApiError::Internal(anyhow::anyhow!("deployment {id} has no content"));
            Some((e.to_string(), e))
        }
    };
    settle(pool, ws, &mut d, &failure).await;
    complete(pool, &d).await?;
    let app_id = store::get_application(pool, ws, &d.slug)
        .await
        .ok()
        .map(|a| a.id);
    let action = if failure.is_some() {
        "deploy_failed"
    } else {
        "deploy"
    };
    audit(pool, ws, app_id, &d, action, ctx).await?;
    tracing::info!(slug = %d.slug, id = %d.id, status = d.status, "approved deployment finished");
    match failure {
        Some((_, e)) => Err(e),
        None => Ok(d),
    }
}

/// Rejects a pending deployment: an approver, or the requester withdrawing it.
pub async fn reject(
    state: &AppState,
    id: Uuid,
    caller: &Principal,
    comment: Option<String>,
    ctx: &AuditContext,
) -> ApiResult<Deployment> {
    let pool = state.pool();
    let ws = store::default_workspace(pool).await?;
    let pending = load_pending(pool, ws, id).await?;
    if !is_requester(&pending, caller) {
        caller.require(rustapex_auth::Permission::DeploymentsApprove)?;
    }
    let done = sqlx::query(
        "update application_deployments
            set status = 'rejected', decided_by = $1, decided_by_id = $2, decided_at = now(),
                decision_comment = $3, finished_at = now()
          where id = $4 and status = 'pending' and decided_at is null",
    )
    .bind(&ctx.actor)
    .bind(caller.user.id)
    .bind(&comment)
    .bind(id)
    .execute(pool)
    .await?;
    if done.rows_affected() == 0 {
        return Err(ApiError::Conflict(format!(
            "deployment {id} is already being decided"
        )));
    }
    let mut d = pending.deployment;
    d.status = "rejected";
    d.decided_by = Some(ctx.actor.clone());
    let app_id = store::get_application(pool, ws, &d.slug)
        .await
        .ok()
        .map(|a| a.id);
    audit(pool, ws, app_id, &d, "deploy_rejected", ctx).await?;
    Ok(d)
}

/// A stored package, verified again before it runs.
fn verify_stored(stored: &Value) -> ApiResult<(Package, ValidatedDefinition)> {
    Package::from_json(&stored.to_string()).map_err(|e| {
        ApiError::InvalidPackage(format!("the stored package no longer verifies: {e}"))
    })
}

/// Rolls an application back to `revision` (metadata only).
async fn rollback(
    state: &AppState,
    ws: Uuid,
    slug: &str,
    revision: i32,
    ctx: &AuditContext,
    d: &mut Deployment,
) -> Result<(), Failure> {
    let pool = state.pool();
    let app = store::get_application(pool, ws, slug)
        .await
        .map_err(Failure::Api)?;
    if let Some(target) = store::get_version(pool, app.id, Some(revision))
        .await
        .map_err(Failure::Api)?
    {
        crate::routes::applications::verify_catalog(state, &target.definition)
            .await
            .map_err(Failure::Api)?;
    }
    let info = store::rollback(pool, ws, slug, revision, ctx)
        .await
        .map_err(Failure::Api)?;
    state.metadata_cache().invalidate(ws, slug);
    d.revision = Some(info.revision);
    d.version = info.version;
    d.published = true;
    Ok(())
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
        if !ds.kind.writable() {
            return Err(Failure::Script(format!(
                "datasource `{name}` is an Oracle datasource, which is read-only: a package cannot carry scripts for it"
            )));
        }
        let adapter = state
            .datasources()
            .adapter(ds)
            .map_err(|e| Failure::Api(e.into()))?;
        let outcomes = apply_scripts(
            adapter.as_ref(),
            package,
            name,
            deployment.id,
            &deployment.deployed_by,
        )
        .await?;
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
    applied_by: &str,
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
                DbValue::Text(kind.as_str().to_owned()),
                DbValue::Text(script.name.clone()),
                DbValue::Text(script.sha256.clone()),
                DbValue::Uuid(deployment_id),
                DbValue::Text(package.application.version.clone()),
                DbValue::Text(applied_by.to_owned()),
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
        if let [
            DbValue::Text(kind),
            DbValue::Text(name),
            DbValue::Text(checksum),
        ] = row.as_slice()
        {
            out.insert((kind.clone(), name.clone()), checksum.clone());
        }
    }
    Ok(out)
}

/// Stores a new deployment row.
async fn insert(
    pool: &PgPool,
    ws: Uuid,
    d: &Deployment,
    package: Option<&Value>,
    requested_by: Option<Uuid>,
    _ctx: &AuditContext,
) -> ApiResult<()> {
    let scripts = serde_json::to_value(&d.scripts).map_err(|e| ApiError::Internal(e.into()))?;
    let application_id = store::get_application(pool, ws, &d.slug)
        .await
        .ok()
        .map(|a| a.id);
    let inserted = sqlx::query(
        "insert into application_deployments
            (id, workspace_id, application_id, slug, version, package_digest, status, revision,
             scripts, error, deployed_by, started_at, finished_at, environment, kind, package,
             target_revision, promoted_from, requested_by_id)
         values ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12,
                 case when $7 = 'pending' then null else now() end,
                 $13, $14, $15, $16, $17, $18)",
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
    .bind(&d.environment)
    .bind(d.kind)
    .bind(package)
    .bind(d.target_revision)
    .bind(&d.promoted_from)
    .bind(requested_by)
    .execute(pool)
    .await;
    if let Err(sqlx::Error::Database(db)) = &inserted
        && db.constraint() == Some("application_deployments_pending_uk")
    {
        return Err(ApiError::Conflict(format!(
            "a deployment of `{}` already waits for approval; approve or reject it first \
             (`rustapex app deployments {}`)",
            d.slug, d.slug
        )));
    }
    inserted?;
    Ok(())
}

/// Stores the outcome of an approved deployment.
async fn complete(pool: &PgPool, d: &Deployment) -> ApiResult<()> {
    let scripts = serde_json::to_value(&d.scripts).map_err(|e| ApiError::Internal(e.into()))?;
    sqlx::query(
        "update application_deployments
            set status = $1, revision = $2, scripts = $3, error = $4, version = $5,
                finished_at = now(),
                application_id = coalesce(application_id,
                   (select id from applications a
                     where a.workspace_id = application_deployments.workspace_id
                       and a.slug = application_deployments.slug))
          where id = $6",
    )
    .bind(d.status)
    .bind(d.revision)
    .bind(&scripts)
    .bind(&d.error)
    .bind(&d.version)
    .bind(d.id)
    .execute(pool)
    .await?;
    Ok(())
}

async fn audit(
    pool: &PgPool,
    ws: Uuid,
    application_id: Option<Uuid>,
    d: &Deployment,
    action: &str,
    ctx: &AuditContext,
) -> ApiResult<()> {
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
    .bind(action)
    .bind(&d.slug)
    .bind(json!({
        "deployment": d.id,
        "environment": d.environment,
        "kind": d.kind,
        "version": d.version,
        "package_digest": d.package_digest,
        "revision": d.revision,
        "target_revision": d.target_revision,
        "published": d.published,
        "scripts_applied": applied,
        "requested_by": d.deployed_by,
        "error": d.error,
    }))
    .bind(&ctx.ip_address)
    .bind(&ctx.correlation_id)
    .execute(pool)
    .await?;
    Ok(())
}

const ROW_COLUMNS: &str = "id, environment, kind, slug, version, package_digest, status,
   revision, target_revision, scripts, error, promoted_from, deployed_by, decided_by, decided_at,
   decision_comment, started_at, finished_at";

/// A stored deployment, as listed (without its package).
#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct DeploymentRow {
    pub id: Uuid,
    pub environment: String,
    pub kind: String,
    pub slug: String,
    pub version: String,
    pub package_digest: Option<String>,
    pub status: String,
    pub revision: Option<i32>,
    pub target_revision: Option<i32>,
    pub scripts: Value,
    pub error: Option<String>,
    pub promoted_from: Option<Value>,
    pub deployed_by: String,
    pub decided_by: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub decided_at: Option<OffsetDateTime>,
    pub decision_comment: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub started_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    pub finished_at: Option<OffsetDateTime>,
}

/// Filters of [`list`].
#[derive(Debug, Default)]
pub struct ListFilter<'a> {
    pub slug: Option<&'a str>,
    pub status: Option<&'a str>,
    pub kind: Option<&'a str>,
    pub limit: i64,
}

/// Deployments of the workspace, newest first.
pub async fn list(pool: &PgPool, filter: &ListFilter<'_>) -> ApiResult<Vec<DeploymentRow>> {
    let ws = store::default_workspace(pool).await?;
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "select {ROW_COLUMNS} from application_deployments
          where workspace_id = $1 and ($2::text is null or slug = $2)
            and ($3::text is null or status = $3) and ($4::text is null or kind = $4)
          order by started_at desc, id desc
          limit $5"
    )))
    .bind(ws)
    .bind(filter.slug)
    .bind(filter.status)
    .bind(filter.kind)
    .bind(filter.limit)
    .fetch_all(pool)
    .await?)
}

/// One deployment.
pub async fn get(pool: &PgPool, id: Uuid) -> ApiResult<DeploymentRow> {
    let ws = store::default_workspace(pool).await?;
    sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "select {ROW_COLUMNS} from application_deployments where workspace_id = $1 and id = $2"
    )))
    .bind(ws)
    .bind(id)
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| ApiError::NotFound(format!("deployment {id} not found")))
}

/// The package a deployment carried, exactly as it was sent.
pub async fn package(pool: &PgPool, id: Uuid) -> ApiResult<Value> {
    let ws = store::default_workspace(pool).await?;
    let package: Option<Option<Value>> = sqlx::query_scalar(
        "select package from application_deployments where workspace_id = $1 and id = $2",
    )
    .bind(ws)
    .bind(id)
    .fetch_optional(pool)
    .await?;
    match package {
        None => Err(ApiError::NotFound(format!("deployment {id} not found"))),
        Some(None) => Err(ApiError::NotFound(format!(
            "deployment {id} has no package (a rollback, or deployed before packages were kept)"
        ))),
        Some(Some(p)) => Ok(p),
    }
}
