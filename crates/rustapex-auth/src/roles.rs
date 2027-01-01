//! Role-based access control (E07-005).
//!
//! Two kinds of roles:
//!
//! - **Platform roles** ([`PlatformRole`]) govern the platform itself: the Builder and the
//!   platform API. Each role grants a fixed set of [`Permission`]s.
//! - **Application roles** are declared by an application in `application.security.roles`,
//!   synchronised on publish and rollback, and assigned to users. Pages, regions, items and
//!   buttons name them in their `authorization` block.
//!
//! Nothing is cached: every request reads the current assignments, so removing a role takes
//! effect on the caller's next request.

use std::collections::{BTreeSet, HashSet};
use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{PgPool, Postgres, Transaction};
use uuid::Uuid;

use crate::audit::{self, AuditActor, Entry};
use crate::{AuthError, users::normalize_username};

/// A platform role.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, sqlx::Type,
)]
#[serde(rename_all = "UPPERCASE")]
#[sqlx(type_name = "varchar", rename_all = "UPPERCASE")]
pub enum PlatformRole {
    /// Everything, including role assignment.
    Admin,
    /// Application metadata: create, save, publish, roll back, archive, schema discovery.
    Developer,
    /// Read-only: applications, versions, exports and who holds which application role.
    Auditor,
}

impl PlatformRole {
    pub const ALL: [Self; 3] = [Self::Admin, Self::Developer, Self::Auditor];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Admin => "ADMIN",
            Self::Developer => "DEVELOPER",
            Self::Auditor => "AUDITOR",
        }
    }

    /// Permissions this role grants.
    #[must_use]
    pub const fn permissions(self) -> &'static [Permission] {
        match self {
            Self::Admin => &Permission::ALL,
            Self::Developer => &[
                Permission::AppsRead,
                Permission::AppsWrite,
                Permission::AiGenerate,
            ],
            Self::Auditor => &[Permission::AppsRead, Permission::AuditRead],
        }
    }
}

impl fmt::Display for PlatformRole {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for PlatformRole {
    type Err = AuthError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|r| r.as_str().eq_ignore_ascii_case(s.trim()))
            .ok_or(AuthError::UnknownRole)
    }
}

/// What a platform caller may do. Also the scopes of an API token.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Permission {
    /// Read applications, versions, exports and application role assignments.
    #[serde(rename = "apps:read")]
    AppsRead,
    /// Change application metadata and read datasource catalogues.
    #[serde(rename = "apps:write")]
    AppsWrite,
    /// Assign and remove application roles.
    #[serde(rename = "roles:manage")]
    RolesManage,
    /// Register, change and test outgoing webhooks, and read their deliveries (E11-003).
    #[serde(rename = "webhooks:manage")]
    WebhooksManage,
    /// Browse and export the audit trail (E07-013).
    #[serde(rename = "audit:read")]
    AuditRead,
    /// Call an application's REST API (E11-001, ADR-0031). Every user holds it, platform role or
    /// not: the application's roles and row policies decide what each call may reach.
    #[serde(rename = "data:api")]
    DataApi,
    /// Deploy application packages: run their data-model migrations and seed scripts against
    /// the application's datasources, then import and publish the metadata (E10-006, ADR-0033).
    #[serde(rename = "apps:deploy")]
    AppsDeploy,
    /// Approve or reject a deployment or rollback another user requested, where the server
    /// requires approval (E10-007, ADR-0034). Nobody approves their own request.
    #[serde(rename = "deployments:approve")]
    DeploymentsApprove,
    /// Install, change and remove action plugins, grant their permissions and read their
    /// invocations (E12-001, ADR-0039). A plugin receives page data outside the platform.
    #[serde(rename = "plugins:manage")]
    PluginsManage,
    /// Ask the configured AI provider for draft metadata (E13-001, ADR-0042). The provider
    /// receives the application's metadata and the structure of the tables named, never rows;
    /// saving the result also needs `apps:write`, and nothing AI drafts is published by AI.
    #[serde(rename = "ai:generate")]
    AiGenerate,
    /// Queue a dead background job again (E02-008, ADR-0049). Reading jobs needs only
    /// `apps:read`; giving a job another run is audited.
    #[serde(rename = "jobs:manage")]
    JobsManage,
}

impl Permission {
    pub const ALL: [Self; 11] = [
        Self::AppsRead,
        Self::AppsWrite,
        Self::RolesManage,
        Self::WebhooksManage,
        Self::AuditRead,
        Self::DataApi,
        Self::AppsDeploy,
        Self::DeploymentsApprove,
        Self::PluginsManage,
        Self::AiGenerate,
        Self::JobsManage,
    ];

    /// Permissions every user holds, whatever their platform roles.
    pub const BASELINE: [Self; 1] = [Self::DataApi];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AppsRead => "apps:read",
            Self::AppsWrite => "apps:write",
            Self::RolesManage => "roles:manage",
            Self::WebhooksManage => "webhooks:manage",
            Self::AuditRead => "audit:read",
            Self::DataApi => "data:api",
            Self::AppsDeploy => "apps:deploy",
            Self::DeploymentsApprove => "deployments:approve",
            Self::PluginsManage => "plugins:manage",
            Self::AiGenerate => "ai:generate",
            Self::JobsManage => "jobs:manage",
        }
    }
}

impl fmt::Display for Permission {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Permission {
    type Err = AuthError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|p| p.as_str() == s.trim())
            .ok_or(AuthError::UnknownScope)
    }
}

/// Union of the permissions granted by `roles`.
#[must_use]
pub fn permissions_of(roles: &[PlatformRole]) -> BTreeSet<Permission> {
    roles
        .iter()
        .flat_map(|r| r.permissions().iter().copied())
        .collect()
}

/// An application role with the users holding it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ApplicationRole {
    pub name: String,
    /// `active`, or `retired` when the published metadata no longer declares it.
    pub status: String,
    pub users: Vec<String>,
}

/// Outcome of synchronising an application's roles with its published metadata.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RoleSync {
    pub added: Vec<String>,
    pub reactivated: Vec<String>,
    pub retired: Vec<String>,
}

impl RoleSync {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.reactivated.is_empty() && self.retired.is_empty()
    }
}

/// Role administration and lookups against the platform database.
#[derive(Debug, Clone)]
pub struct RoleStore {
    pool: PgPool,
}

impl RoleStore {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    // --- platform roles ------------------------------------------------------------------

    /// Platform roles of a user, sorted.
    pub async fn platform_roles(&self, user_id: Uuid) -> Result<Vec<PlatformRole>, AuthError> {
        Ok(sqlx::query_scalar(
            "select role from platform_user_roles where user_id = $1 order by role",
        )
        .bind(user_id)
        .fetch_all(&self.pool)
        .await?)
    }

    /// Grants a platform role. Returns `false` if the user already had it.
    pub async fn grant_platform(
        &self,
        username: &str,
        role: PlatformRole,
        actor: &AuditActor,
    ) -> Result<bool, AuthError> {
        let mut tx = self.pool.begin().await?;
        let (user_id, username) = user_by_name(&mut tx, username).await?;
        let granted = sqlx::query(
            "insert into platform_user_roles (user_id, role, granted_by) values ($1, $2, $3)
             on conflict do nothing",
        )
        .bind(user_id)
        .bind(role)
        .bind(&actor.name)
        .execute(&mut *tx)
        .await?
        .rows_affected()
            > 0;
        if granted {
            audit::write(
                &mut tx,
                actor,
                Entry {
                    action: "platform_role_grant",
                    object_type: "platform_user",
                    object_id: &username,
                    application_id: None,
                    old: None,
                    new: Some(json!({ "role": role })),
                },
            )
            .await?;
        }
        tx.commit().await?;
        Ok(granted)
    }

    /// Removes a platform role. Refuses to remove ADMIN from the last active administrator.
    pub async fn revoke_platform(
        &self,
        username: &str,
        role: PlatformRole,
        actor: &AuditActor,
    ) -> Result<bool, AuthError> {
        let mut tx = self.pool.begin().await?;
        // Serialise ADMIN removals so two concurrent revokes cannot both pass the check.
        sqlx::query("select pg_advisory_xact_lock(hashtext('rustapex_platform_roles'))")
            .execute(&mut *tx)
            .await?;
        let (user_id, username) = user_by_name(&mut tx, username).await?;
        if role == PlatformRole::Admin {
            let other_admins: i64 = sqlx::query_scalar(
                "select count(*)
                   from platform_user_roles r
                   join platform_users u on u.id = r.user_id
                  where r.role = 'ADMIN' and u.status = 'active' and u.id <> $1",
            )
            .bind(user_id)
            .fetch_one(&mut *tx)
            .await?;
            if other_admins == 0 {
                return Err(AuthError::LastAdmin);
            }
        }
        let revoked =
            sqlx::query("delete from platform_user_roles where user_id = $1 and role = $2")
                .bind(user_id)
                .bind(role)
                .execute(&mut *tx)
                .await?
                .rows_affected()
                > 0;
        if revoked {
            audit::write(
                &mut tx,
                actor,
                Entry {
                    action: "platform_role_revoke",
                    object_type: "platform_user",
                    object_id: &username,
                    application_id: None,
                    old: Some(json!({ "role": role })),
                    new: None,
                },
            )
            .await?;
        }
        tx.commit().await?;
        Ok(revoked)
    }

    /// Makes sure at least one active administrator exists: when none does, `username` (if it
    /// exists and is active) becomes ADMIN. Returns whether the role was granted.
    ///
    /// Used at start-up with the bootstrap username, so upgrading an installation whose
    /// users predate RBAC, or recovering from a lost administrator, needs no database access.
    pub async fn ensure_admin(&self, username: &str) -> Result<bool, AuthError> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("select pg_advisory_xact_lock(hashtext('rustapex_platform_roles'))")
            .execute(&mut *tx)
            .await?;
        let admins: i64 = sqlx::query_scalar(
            "select count(*)
               from platform_user_roles r
               join platform_users u on u.id = r.user_id
              where r.role = 'ADMIN' and u.status = 'active'",
        )
        .fetch_one(&mut *tx)
        .await?;
        if admins > 0 {
            return Ok(false);
        }
        let user: Option<(Uuid, String)> = sqlx::query_as(
            "select id, username from platform_users
              where lower(username) = lower($1) and status = 'active'",
        )
        .bind(username.trim())
        .fetch_optional(&mut *tx)
        .await?;
        let Some((user_id, username)) = user else {
            return Ok(false);
        };
        sqlx::query(
            "insert into platform_user_roles (user_id, role, granted_by) values ($1, 'ADMIN', 'bootstrap')
             on conflict do nothing",
        )
        .bind(user_id)
        .execute(&mut *tx)
        .await?;
        audit::write(
            &mut tx,
            &AuditActor::named("bootstrap"),
            Entry {
                action: "platform_role_grant",
                object_type: "platform_user",
                object_id: &username,
                application_id: None,
                old: None,
                new: Some(
                    json!({ "role": PlatformRole::Admin, "reason": "no active administrator" }),
                ),
            },
        )
        .await?;
        tx.commit().await?;
        Ok(true)
    }

    /// Every user with their platform roles, ordered by username.
    pub async fn list_platform(&self) -> Result<Vec<(String, Vec<PlatformRole>)>, AuthError> {
        let rows: Vec<(String, Option<PlatformRole>)> = sqlx::query_as(
            "select u.username, r.role
               from platform_users u
               left join platform_user_roles r on r.user_id = u.id
              order by u.username, r.role",
        )
        .fetch_all(&self.pool)
        .await?;
        let mut out: Vec<(String, Vec<PlatformRole>)> = Vec::new();
        for (username, role) in rows {
            match out.last_mut() {
                Some((last, roles)) if *last == username => roles.extend(role),
                _ => out.push((username, role.into_iter().collect())),
            }
        }
        Ok(out)
    }

    // --- application roles ---------------------------------------------------------------

    /// Active application roles held by a user. This is what authorization checks use.
    pub async fn application_roles(
        &self,
        user_id: Uuid,
        application_id: Uuid,
    ) -> Result<HashSet<String>, AuthError> {
        let names: Vec<String> = sqlx::query_scalar(
            "select r.name
               from user_application_roles ur
               join application_roles r on r.id = ur.application_role_id
              where ur.user_id = $1 and r.application_id = $2 and r.status = 'active'",
        )
        .bind(user_id)
        .bind(application_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(names.into_iter().collect())
    }

    /// Every role of an application (active first, then retired) with its holders.
    pub async fn list_application_roles(
        &self,
        application_id: Uuid,
    ) -> Result<Vec<ApplicationRole>, AuthError> {
        let rows: Vec<(String, String, Option<String>)> = sqlx::query_as(
            "select r.name, r.status, u.username
               from application_roles r
               left join user_application_roles ur on ur.application_role_id = r.id
               left join platform_users u on u.id = ur.user_id
              where r.application_id = $1
              order by r.status, r.name, u.username",
        )
        .bind(application_id)
        .fetch_all(&self.pool)
        .await?;
        let mut out: Vec<ApplicationRole> = Vec::new();
        for (name, status, user) in rows {
            match out.last_mut() {
                Some(last) if last.name == name => last.users.extend(user),
                _ => out.push(ApplicationRole {
                    name,
                    status,
                    users: user.into_iter().collect(),
                }),
            }
        }
        Ok(out)
    }

    /// Assigns an active application role to a user. Returns `false` if already assigned.
    pub async fn assign(
        &self,
        application_id: Uuid,
        role: &str,
        username: &str,
        actor: &AuditActor,
    ) -> Result<bool, AuthError> {
        let mut tx = self.pool.begin().await?;
        let role_id = active_role(&mut tx, application_id, role).await?;
        let (user_id, username) = user_by_name(&mut tx, username).await?;
        let assigned = sqlx::query(
            "insert into user_application_roles (user_id, application_role_id, granted_by)
             values ($1, $2, $3) on conflict do nothing",
        )
        .bind(user_id)
        .bind(role_id)
        .bind(&actor.name)
        .execute(&mut *tx)
        .await?
        .rows_affected()
            > 0;
        if assigned {
            audit::write(
                &mut tx,
                actor,
                Entry {
                    action: "role_assign",
                    object_type: "application_role",
                    object_id: role,
                    application_id: Some(application_id),
                    old: None,
                    new: Some(json!({ "role": role, "username": username })),
                },
            )
            .await?;
        }
        tx.commit().await?;
        Ok(assigned)
    }

    /// Removes an application role from a user (also a retired one). Returns `false` if the
    /// user did not hold it.
    pub async fn unassign(
        &self,
        application_id: Uuid,
        role: &str,
        username: &str,
        actor: &AuditActor,
    ) -> Result<bool, AuthError> {
        let mut tx = self.pool.begin().await?;
        let role_id: Uuid = sqlx::query_scalar(
            "select id from application_roles where application_id = $1 and name = $2",
        )
        .bind(application_id)
        .bind(role)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(AuthError::UnknownRole)?;
        let (user_id, username) = user_by_name(&mut tx, username).await?;
        let removed = sqlx::query(
            "delete from user_application_roles where user_id = $1 and application_role_id = $2",
        )
        .bind(user_id)
        .bind(role_id)
        .execute(&mut *tx)
        .await?
        .rows_affected()
            > 0;
        if removed {
            audit::write(
                &mut tx,
                actor,
                Entry {
                    action: "role_unassign",
                    object_type: "application_role",
                    object_id: role,
                    application_id: Some(application_id),
                    old: Some(json!({ "role": role, "username": username })),
                    new: None,
                },
            )
            .await?;
        }
        tx.commit().await?;
        Ok(removed)
    }
}

/// Aligns `application_roles` with the roles declared by the version being made live. Runs in
/// the caller's publish/rollback transaction; the caller records the audit event.
pub async fn sync_application_roles(
    tx: &mut Transaction<'_, Postgres>,
    application_id: Uuid,
    declared: &[String],
) -> Result<RoleSync, sqlx::Error> {
    let existing: Vec<(String, String)> = sqlx::query_as(
        "select name, status from application_roles where application_id = $1 for update",
    )
    .bind(application_id)
    .fetch_all(&mut **tx)
    .await?;
    let declared_set: HashSet<&str> = declared.iter().map(String::as_str).collect();
    let mut sync = RoleSync::default();
    for name in declared {
        match existing.iter().find(|(n, _)| n == name) {
            None => {
                sqlx::query(
                    "insert into application_roles (id, application_id, name) values ($1, $2, $3)",
                )
                .bind(rustapex_core::new_id())
                .bind(application_id)
                .bind(name)
                .execute(&mut **tx)
                .await?;
                sync.added.push(name.clone());
            }
            Some((_, status)) if status != "active" => {
                sqlx::query(
                    "update application_roles set status = 'active', updated_at = now()
                      where application_id = $1 and name = $2",
                )
                .bind(application_id)
                .bind(name)
                .execute(&mut **tx)
                .await?;
                sync.reactivated.push(name.clone());
            }
            Some(_) => {}
        }
    }
    for (name, status) in &existing {
        if status == "active" && !declared_set.contains(name.as_str()) {
            sqlx::query(
                "update application_roles set status = 'retired', updated_at = now()
                  where application_id = $1 and name = $2",
            )
            .bind(application_id)
            .bind(name)
            .execute(&mut **tx)
            .await?;
            sync.retired.push(name.clone());
        }
    }
    Ok(sync)
}

pub(crate) async fn user_by_name(
    tx: &mut Transaction<'_, Postgres>,
    username: &str,
) -> Result<(Uuid, String), AuthError> {
    let canonical = normalize_username(username).map_err(|_| AuthError::NotFound)?;
    sqlx::query_as("select id, username from platform_users where lower(username) = $1")
        .bind(canonical)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or(AuthError::NotFound)
}

async fn active_role(
    tx: &mut Transaction<'_, Postgres>,
    application_id: Uuid,
    role: &str,
) -> Result<Uuid, AuthError> {
    let row: Option<(Uuid, String)> = sqlx::query_as(
        "select id, status from application_roles where application_id = $1 and name = $2",
    )
    .bind(application_id)
    .bind(role)
    .fetch_optional(&mut **tx)
    .await?;
    match row {
        Some((id, status)) if status == "active" => Ok(id),
        Some(_) => Err(AuthError::RetiredRole),
        None => Err(AuthError::UnknownRole),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn role_permissions() {
        assert_eq!(
            permissions_of(&[PlatformRole::Auditor]),
            BTreeSet::from([Permission::AppsRead, Permission::AuditRead])
        );
        assert_eq!(
            permissions_of(&[PlatformRole::Developer, PlatformRole::Auditor]),
            BTreeSet::from([
                Permission::AppsRead,
                Permission::AppsWrite,
                Permission::AuditRead,
                Permission::AiGenerate
            ])
        );
        assert_eq!(
            permissions_of(&[PlatformRole::Admin]),
            BTreeSet::from(Permission::ALL)
        );
        assert!(permissions_of(&[]).is_empty());
    }

    #[test]
    fn parses_roles_and_scopes() {
        assert_eq!(
            "developer".parse::<PlatformRole>().unwrap(),
            PlatformRole::Developer
        );
        assert!("ROOT".parse::<PlatformRole>().is_err());
        assert_eq!(
            "roles:manage".parse::<Permission>().unwrap(),
            Permission::RolesManage
        );
        assert!("apps:*".parse::<Permission>().is_err());
        assert_eq!(
            serde_json::to_value(Permission::AppsWrite).unwrap(),
            "apps:write"
        );
        assert_eq!(serde_json::to_value(PlatformRole::Admin).unwrap(), "ADMIN");
    }
}
