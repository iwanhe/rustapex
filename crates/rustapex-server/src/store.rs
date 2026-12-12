//! Platform metadata repository.
//!
//! All statements are static SQL with bind parameters (ADR-0008). Every state change runs
//! in a transaction together with its audit record, so metadata and audit never diverge.

use rustapex_metadata::{ApplicationDefinition, ValidatedDefinition};
use serde::Serialize;
use serde_json::json;
use sqlx::{PgPool, Postgres, Transaction};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::error::{ApiError, ApiResult};

/// Who did what, from where — attached to every audit record.
#[derive(Debug, Clone)]
pub struct AuditContext {
    /// Username of the acting user.
    pub actor: String,
    /// Id of the acting user.
    pub actor_id: Option<Uuid>,
    pub correlation_id: Option<String>,
    pub ip_address: Option<String>,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct ApplicationSummary {
    pub id: Uuid,
    pub app_key: String,
    pub name: String,
    pub slug: String,
    pub description: Option<String>,
    pub status: String,
    pub published_revision: Option<i32>,
    pub published_version: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub published_at: Option<OffsetDateTime>,
    pub draft_revision: Option<i32>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct VersionInfo {
    pub revision: i32,
    pub version: String,
    pub schema_version: String,
    pub status: String,
    pub checksum: String,
    pub created_by: String,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    pub published_at: Option<OffsetDateTime>,
}

#[derive(Debug, Clone)]
pub struct VersionRecord {
    pub info: VersionInfo,
    pub definition: ApplicationDefinition,
}

const SUMMARY_SQL: &str = "
   select a.id, a.app_key, a.name, a.slug, a.description, a.status,
          p.revision     as published_revision,
          p.version      as published_version,
          p.published_at as published_at,
          d.revision     as draft_revision,
          a.created_at, a.updated_at
     from applications a
     left join application_versions p on p.id = a.published_version_id
     left join application_versions d on d.application_id = a.id and d.status = 'draft'
    where a.workspace_id = $1";

/// Columns of `application_versions`, always aliased as `v` in queries.
const VERSION_COLUMNS: &str = "v.revision, v.version, v.schema_version, v.status, v.checksum,
          v.created_by, v.created_at, v.updated_at, v.published_at";

pub async fn default_workspace(pool: &PgPool) -> ApiResult<Uuid> {
    sqlx::query_scalar("select id from workspaces where slug = 'default'")
        .fetch_optional(pool)
        .await?
        .ok_or_else(|| ApiError::Internal(anyhow::anyhow!("default workspace is missing")))
}

pub async fn list_applications(
    pool: &PgPool,
    workspace: Uuid,
) -> ApiResult<Vec<ApplicationSummary>> {
    let sql = sqlx::AssertSqlSafe(format!("{SUMMARY_SQL} order by a.name, a.slug"));
    Ok(sqlx::query_as(sql).bind(workspace).fetch_all(pool).await?)
}

pub async fn get_application(
    pool: &PgPool,
    workspace: Uuid,
    slug: &str,
) -> ApiResult<ApplicationSummary> {
    let sql = sqlx::AssertSqlSafe(format!("{SUMMARY_SQL} and a.slug = $2"));
    sqlx::query_as(sql)
        .bind(workspace)
        .bind(slug)
        .fetch_optional(pool)
        .await?
        .ok_or_else(|| not_found(slug))
}

pub async fn list_versions(pool: &PgPool, application_id: Uuid) -> ApiResult<Vec<VersionInfo>> {
    let sql = sqlx::AssertSqlSafe(format!(
        "select {VERSION_COLUMNS} from application_versions v
          where v.application_id = $1 order by v.revision desc"
    ));
    Ok(sqlx::query_as(sql)
        .bind(application_id)
        .fetch_all(pool)
        .await?)
}

/// Fetches a version by revision, or — when `revision` is `None` — the version an export
/// should use: the published one if any, otherwise the latest draft.
pub async fn get_version(
    pool: &PgPool,
    application_id: Uuid,
    revision: Option<i32>,
) -> ApiResult<Option<VersionRecord>> {
    let sql = sqlx::AssertSqlSafe(format!(
        "select {VERSION_COLUMNS}, v.definition from application_versions v
          where v.application_id = $1
            and ($2::integer is null or v.revision = $2)
          order by (v.status = 'published') desc, v.revision desc
          limit 1"
    ));
    let row: Option<VersionRow> = sqlx::query_as(sql)
        .bind(application_id)
        .bind(revision)
        .fetch_optional(pool)
        .await?;
    row.map(VersionRow::into_record).transpose()
}

/// The version the Builder edits: the open draft, else the live version (whose edit opens a
/// new draft), else the newest revision.
pub async fn editable_version(
    pool: &PgPool,
    application_id: Uuid,
) -> ApiResult<Option<VersionRecord>> {
    let sql = sqlx::AssertSqlSafe(format!(
        "select {VERSION_COLUMNS}, v.definition from application_versions v
          where v.application_id = $1
          order by (v.status = 'draft') desc, (v.status = 'published') desc, v.revision desc
          limit 1"
    ));
    let row: Option<VersionRow> = sqlx::query_as(sql)
        .bind(application_id)
        .fetch_optional(pool)
        .await?;
    row.map(VersionRow::into_record).transpose()
}

/// The definition the runtime serves for `slug`, if the application is live, with the
/// application's id.
pub async fn published_definition(
    pool: &PgPool,
    workspace: Uuid,
    slug: &str,
) -> ApiResult<Option<(Uuid, VersionRecord)>> {
    let sql = sqlx::AssertSqlSafe(format!(
        "select a.id as application_id, {VERSION_COLUMNS}, v.definition
           from applications a
           join application_versions v on v.id = a.published_version_id
          where a.workspace_id = $1
            and a.slug = $2
            and a.status = 'published'"
    ));
    let row: Option<PublishedRow> = sqlx::query_as(sql)
        .bind(workspace)
        .bind(slug)
        .fetch_optional(pool)
        .await?;
    row.map(|r| Ok((r.application_id, r.version.into_record()?)))
        .transpose()
}

/// What identifies the live version of `slug` (application id, revision, checksum), without
/// the definition: a cheap check that a cached definition is still current (E04-010).
pub async fn published_head(
    pool: &PgPool,
    workspace: Uuid,
    slug: &str,
) -> ApiResult<Option<(Uuid, i32, String)>> {
    Ok(sqlx::query_as(
        "select a.id, v.revision, v.checksum
           from applications a
           join application_versions v on v.id = a.published_version_id
          where a.workspace_id = $1
            and a.slug = $2
            and a.status = 'published'",
    )
    .bind(workspace)
    .bind(slug)
    .fetch_optional(pool)
    .await?)
}

/// Creates an application with revision 1 as its draft.
pub async fn create_application(
    pool: &PgPool,
    workspace: Uuid,
    v: &ValidatedDefinition,
    ctx: &AuditContext,
) -> ApiResult<VersionInfo> {
    let app = &v.definition.application;
    let mut tx = pool.begin().await?;
    let app_id = rustapex_core::new_id();
    let inserted = sqlx::query(
        "insert into applications (id, workspace_id, app_key, name, slug, description)
         values ($1, $2, $3, $4, $5, $6)",
    )
    .bind(app_id)
    .bind(workspace)
    .bind(&app.id)
    .bind(&app.name)
    .bind(&app.slug)
    .bind(&app.description)
    .execute(&mut *tx)
    .await;
    if let Err(e) = inserted {
        return Err(map_unique(e, &app.slug, &app.id));
    }
    let info = insert_draft(&mut tx, app_id, 1, v, &ctx.actor).await?;
    audit(
        &mut tx,
        workspace,
        app_id,
        ctx,
        "create",
        "application",
        &app.slug,
        None,
        Some(version_audit(&info)),
    )
    .await?;
    tx.commit().await?;
    Ok(info)
}

/// Result of saving a draft.
#[derive(Debug)]
pub enum DraftOutcome {
    /// A new draft revision was opened.
    Created(VersionInfo),
    /// The open draft was replaced.
    Updated(VersionInfo),
    /// The document is identical to the open draft or the live version: nothing was written.
    /// This makes `rustapex app import` idempotent.
    Unchanged(VersionInfo),
}

/// Replaces the current draft, or opens a new draft revision if none exists.
///
/// `expected` is the checksum the caller last read (`If-Match`): the open draft's, or the
/// live version's when there is no draft. When it no longer matches, nothing is written and
/// the save is refused with 412, so two Builder users never silently overwrite each other.
pub async fn save_draft(
    pool: &PgPool,
    workspace: Uuid,
    slug: &str,
    v: &ValidatedDefinition,
    expected: Option<&str>,
    ctx: &AuditContext,
) -> ApiResult<DraftOutcome> {
    let app = &v.definition.application;
    if app.slug != slug {
        return Err(ApiError::BadRequest(format!(
            "document slug `{}` does not match `{slug}`; slugs are immutable",
            app.slug
        )));
    }
    let mut tx = pool.begin().await?;
    let (app_id, app_key) = lock_application(&mut tx, workspace, slug).await?;
    if app_key != app.id {
        return Err(ApiError::BadRequest(format!(
            "document application.id `{}` does not match `{app_key}`",
            app.id
        )));
    }

    // The version a new document is compared against: the open draft, else the live one.
    let baseline: Option<(i32, String, String)> = sqlx::query_as(
        "select revision, checksum, status from application_versions
          where application_id = $1 and status in ('draft', 'published')
          order by (status = 'draft') desc
          limit 1",
    )
    .bind(app_id)
    .fetch_optional(&mut *tx)
    .await?;
    if let Some(expected) = expected {
        let current = baseline.as_ref().map(|(_, checksum, _)| checksum.as_str());
        if current != Some(expected) {
            let revision = baseline.as_ref().map_or(0, |(revision, _, _)| *revision);
            return Err(ApiError::PreconditionFailed(format!(
                "application `{slug}` changed since it was loaded (now revision {revision}); \
                 reload it and apply the change again"
            )));
        }
    }
    if let Some((revision, checksum, _)) = &baseline
        && *checksum == v.checksum
    {
        let info = version_info(&mut tx, app_id, *revision).await?;
        tx.commit().await?;
        return Ok(DraftOutcome::Unchanged(info));
    }
    let existing = baseline
        .filter(|(_, _, status)| status == "draft")
        .map(|(revision, checksum, _)| (revision, checksum));

    let (info, created, old) = match existing {
        Some((revision, old_checksum)) => {
            let sql = sqlx::AssertSqlSafe(format!(
                "update application_versions v
                    set definition = $1, checksum = $2, version = $3, schema_version = $4,
                        created_by = $5
                  where application_id = $6 and revision = $7
                returning {VERSION_COLUMNS}"
            ));
            let info: VersionInfo = sqlx::query_as(sql)
                .bind(&v.document)
                .bind(&v.checksum)
                .bind(&app.version)
                .bind(&v.definition.schema_version)
                .bind(&ctx.actor)
                .bind(app_id)
                .bind(revision)
                .fetch_one(&mut *tx)
                .await?;
            let old = json!({ "revision": revision, "checksum": old_checksum });
            (info, false, Some(old))
        }
        None => {
            let next: i32 = sqlx::query_scalar(
                "select coalesce(max(revision), 0) + 1 from application_versions
                  where application_id = $1",
            )
            .bind(app_id)
            .fetch_one(&mut *tx)
            .await?;
            (
                insert_draft(&mut tx, app_id, next, v, &ctx.actor).await?,
                true,
                None,
            )
        }
    };

    sqlx::query(
        "update applications set name = $1, description = $2, updated_at = now() where id = $3",
    )
    .bind(&app.name)
    .bind(&app.description)
    .bind(app_id)
    .execute(&mut *tx)
    .await?;
    audit(
        &mut tx,
        workspace,
        app_id,
        ctx,
        "update",
        "application_draft",
        slug,
        old,
        Some(version_audit(&info)),
    )
    .await?;
    tx.commit().await?;
    Ok(if created {
        DraftOutcome::Created(info)
    } else {
        DraftOutcome::Updated(info)
    })
}

/// The open draft of an application, if any.
pub async fn get_draft(pool: &PgPool, application_id: Uuid) -> ApiResult<Option<VersionRecord>> {
    let sql = sqlx::AssertSqlSafe(format!(
        "select {VERSION_COLUMNS}, v.definition from application_versions v
          where v.application_id = $1 and v.status = 'draft'"
    ));
    let row: Option<VersionRow> = sqlx::query_as(sql)
        .bind(application_id)
        .fetch_optional(pool)
        .await?;
    row.map(VersionRow::into_record).transpose()
}

/// Publishes the current draft. The previously published version becomes `superseded`.
///
/// `expected_checksum` is the checksum of the draft the caller verified; if the draft changed
/// in the meantime the publish is refused, so an unverified document can never go live.
pub async fn publish(
    pool: &PgPool,
    workspace: Uuid,
    slug: &str,
    expected_checksum: &str,
    ctx: &AuditContext,
) -> ApiResult<VersionInfo> {
    let mut tx = pool.begin().await?;
    let (app_id, _) = lock_application(&mut tx, workspace, slug).await?;
    let draft: Option<(Uuid, i32, String)> = sqlx::query_as(
        "select id, revision, checksum from application_versions where application_id = $1 and status = 'draft'",
    )
    .bind(app_id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((draft_id, revision, checksum)) = draft else {
        return Err(ApiError::Conflict(format!(
            "application `{slug}` has no draft to publish"
        )));
    };
    if checksum != expected_checksum {
        return Err(ApiError::Conflict(
            "the draft changed while it was being verified; publish again".to_owned(),
        ));
    }
    let previous = supersede_published(&mut tx, app_id).await?;
    let info = activate(&mut tx, app_id, draft_id).await?;
    sync_roles(&mut tx, workspace, app_id, draft_id, slug, ctx).await?;
    audit(
        &mut tx,
        workspace,
        app_id,
        ctx,
        "publish",
        "application",
        slug,
        previous.map(|r| json!({ "revision": r })),
        Some(json!({ "revision": revision, "checksum": info.checksum, "version": info.version })),
    )
    .await?;
    crate::metadata_cache::notify_changed(&mut tx, workspace, slug).await?;
    tx.commit().await?;
    Ok(info)
}

/// Makes a previously published (now superseded) revision live again.
pub async fn rollback(
    pool: &PgPool,
    workspace: Uuid,
    slug: &str,
    revision: i32,
    ctx: &AuditContext,
) -> ApiResult<VersionInfo> {
    let mut tx = pool.begin().await?;
    let (app_id, _) = lock_application(&mut tx, workspace, slug).await?;
    let target: Option<(Uuid, String)> = sqlx::query_as(
        "select id, status from application_versions where application_id = $1 and revision = $2",
    )
    .bind(app_id)
    .bind(revision)
    .fetch_optional(&mut *tx)
    .await?;
    let target_id = match target {
        None => return Err(ApiError::NotFound(format!("revision {revision} not found"))),
        Some((id, status)) if status == "superseded" => id,
        Some((_, status)) => {
            return Err(ApiError::Conflict(format!(
                "revision {revision} is `{status}`; only superseded revisions can be rolled back to"
            )));
        }
    };
    let previous = supersede_published(&mut tx, app_id).await?;
    let info = activate(&mut tx, app_id, target_id).await?;
    sync_roles(&mut tx, workspace, app_id, target_id, slug, ctx).await?;
    audit(
        &mut tx,
        workspace,
        app_id,
        ctx,
        "rollback",
        "application",
        slug,
        previous.map(|r| json!({ "revision": r })),
        Some(json!({ "revision": revision, "checksum": info.checksum })),
    )
    .await?;
    crate::metadata_cache::notify_changed(&mut tx, workspace, slug).await?;
    tx.commit().await?;
    Ok(info)
}

/// Takes an application offline for the runtime. Metadata and history are kept.
pub async fn archive(
    pool: &PgPool,
    workspace: Uuid,
    slug: &str,
    ctx: &AuditContext,
) -> ApiResult<()> {
    let mut tx = pool.begin().await?;
    let (app_id, _) = lock_application(&mut tx, workspace, slug).await?;
    let old: String = sqlx::query_scalar("select status from applications where id = $1")
        .bind(app_id)
        .fetch_one(&mut *tx)
        .await?;
    sqlx::query("update applications set status = 'archived', updated_at = now() where id = $1")
        .bind(app_id)
        .execute(&mut *tx)
        .await?;
    audit(
        &mut tx,
        workspace,
        app_id,
        ctx,
        "archive",
        "application",
        slug,
        Some(json!({ "status": old })),
        Some(json!({ "status": "archived" })),
    )
    .await?;
    crate::metadata_cache::notify_changed(&mut tx, workspace, slug).await?;
    tx.commit().await?;
    Ok(())
}

// --- helpers ---------------------------------------------------------------------------

#[derive(sqlx::FromRow)]
struct PublishedRow {
    application_id: Uuid,
    #[sqlx(flatten)]
    version: VersionRow,
}

#[derive(sqlx::FromRow)]
struct VersionRow {
    #[sqlx(flatten)]
    info: VersionInfo,
    definition: serde_json::Value,
}

impl VersionRow {
    fn into_record(self) -> ApiResult<VersionRecord> {
        let definition = serde_json::from_value(self.definition).map_err(|e| {
            ApiError::Internal(anyhow::anyhow!(
                "stored definition does not deserialize: {e}"
            ))
        })?;
        Ok(VersionRecord {
            info: self.info,
            definition,
        })
    }
}

fn not_found(slug: &str) -> ApiError {
    ApiError::NotFound(format!("application `{slug}` not found"))
}

async fn lock_application(
    tx: &mut Transaction<'_, Postgres>,
    workspace: Uuid,
    slug: &str,
) -> ApiResult<(Uuid, String)> {
    sqlx::query_as(
        "select id, app_key from applications where workspace_id = $1 and slug = $2 for update",
    )
    .bind(workspace)
    .bind(slug)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(|| not_found(slug))
}

async fn insert_draft(
    tx: &mut Transaction<'_, Postgres>,
    app_id: Uuid,
    revision: i32,
    v: &ValidatedDefinition,
    actor: &str,
) -> ApiResult<VersionInfo> {
    let sql = sqlx::AssertSqlSafe(format!(
        "insert into application_versions as v
            (id, application_id, revision, version, schema_version, status, definition, checksum, created_by)
         values ($1, $2, $3, $4, $5, 'draft', $6, $7, $8)
         returning {VERSION_COLUMNS}"
    ));
    Ok(sqlx::query_as(sql)
        .bind(rustapex_core::new_id())
        .bind(app_id)
        .bind(revision)
        .bind(&v.definition.application.version)
        .bind(&v.definition.schema_version)
        .bind(&v.document)
        .bind(&v.checksum)
        .bind(actor)
        .fetch_one(&mut **tx)
        .await?)
}

async fn version_info(
    tx: &mut Transaction<'_, Postgres>,
    app_id: Uuid,
    revision: i32,
) -> ApiResult<VersionInfo> {
    let sql = sqlx::AssertSqlSafe(format!(
        "select {VERSION_COLUMNS} from application_versions v
          where v.application_id = $1 and v.revision = $2"
    ));
    Ok(sqlx::query_as(sql)
        .bind(app_id)
        .bind(revision)
        .fetch_one(&mut **tx)
        .await?)
}

/// Marks the live version (if any) as superseded and returns its revision.
async fn supersede_published(
    tx: &mut Transaction<'_, Postgres>,
    app_id: Uuid,
) -> ApiResult<Option<i32>> {
    Ok(sqlx::query_scalar(
        "update application_versions set status = 'superseded'
          where application_id = $1 and status = 'published'
         returning revision",
    )
    .bind(app_id)
    .fetch_optional(&mut **tx)
    .await?)
}

async fn activate(
    tx: &mut Transaction<'_, Postgres>,
    app_id: Uuid,
    version_id: Uuid,
) -> ApiResult<VersionInfo> {
    let sql = sqlx::AssertSqlSafe(format!(
        "update application_versions v set status = 'published', published_at = now()
          where v.id = $1
         returning {VERSION_COLUMNS}"
    ));
    let info: VersionInfo = sqlx::query_as(sql)
        .bind(version_id)
        .fetch_one(&mut **tx)
        .await?;
    sqlx::query(
        "update applications
            set status = 'published', published_version_id = $1, updated_at = now()
          where id = $2",
    )
    .bind(version_id)
    .bind(app_id)
    .execute(&mut **tx)
    .await?;
    Ok(info)
}

fn version_audit(info: &VersionInfo) -> serde_json::Value {
    json!({ "revision": info.revision, "version": info.version, "checksum": info.checksum })
}

/// Aligns the application's roles (E07-005) with the version that is going live, in the same
/// transaction as the publish or rollback, and audits what changed.
async fn sync_roles(
    tx: &mut Transaction<'_, Postgres>,
    workspace: Uuid,
    app_id: Uuid,
    version_id: Uuid,
    slug: &str,
    ctx: &AuditContext,
) -> ApiResult<()> {
    let declared: Option<serde_json::Value> = sqlx::query_scalar(
        "select definition -> 'application' -> 'security' -> 'roles' from application_versions where id = $1",
    )
    .bind(version_id)
    .fetch_one(&mut **tx)
    .await?;
    let declared: Vec<String> = declared
        .map(serde_json::from_value)
        .transpose()
        .map_err(|e| ApiError::Internal(anyhow::Error::new(e)))?
        .unwrap_or_default();
    let sync = rustapex_auth::sync_application_roles(tx, app_id, &declared).await?;
    if !sync.is_empty() {
        audit(
            tx,
            workspace,
            app_id,
            ctx,
            "roles_sync",
            "application",
            slug,
            None,
            Some(json!({
                "added": sync.added,
                "reactivated": sync.reactivated,
                "retired": sync.retired,
            })),
        )
        .await?;
    }
    Ok(())
}

/// Id of an application in the workspace (any status).
pub async fn application_id(pool: &PgPool, workspace: Uuid, slug: &str) -> ApiResult<Uuid> {
    sqlx::query_scalar("select id from applications where workspace_id = $1 and slug = $2")
        .bind(workspace)
        .bind(slug)
        .fetch_optional(pool)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application `{slug}` not found")))
}

#[allow(clippy::too_many_arguments)]
async fn audit(
    tx: &mut Transaction<'_, Postgres>,
    workspace: Uuid,
    application: Uuid,
    ctx: &AuditContext,
    action: &str,
    object_type: &str,
    object_id: &str,
    old_data: Option<serde_json::Value>,
    new_data: Option<serde_json::Value>,
) -> ApiResult<()> {
    sqlx::query(
        "insert into audit_logs
            (id, workspace_id, application_id, actor, actor_id, action, object_type, object_id,
             old_data, new_data, ip_address, correlation_id)
         values ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11::inet, $12)",
    )
    .bind(rustapex_core::new_id())
    .bind(workspace)
    .bind(application)
    .bind(&ctx.actor)
    .bind(ctx.actor_id)
    .bind(action)
    .bind(object_type)
    .bind(object_id)
    .bind(old_data)
    .bind(new_data)
    .bind(&ctx.ip_address)
    .bind(&ctx.correlation_id)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

fn map_unique(error: sqlx::Error, slug: &str, app_key: &str) -> ApiError {
    if let sqlx::Error::Database(db) = &error {
        match db.constraint() {
            Some("applications_slug_uk") => {
                return ApiError::Conflict(format!(
                    "an application with slug `{slug}` already exists"
                ));
            }
            Some("applications_app_key_uk") => {
                return ApiError::Conflict(format!(
                    "an application with application.id `{app_key}` already exists"
                ));
            }
            _ => {}
        }
    }
    error.into()
}
