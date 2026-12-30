//! Shared fixtures for the integration tests: platform users with roles and API tokens,
//! inserted with plain SQL so they leave no audit entries of their own.

#![allow(dead_code)] // each test file uses a different subset

use sqlx::PgPool;
use uuid::Uuid;

/// Personal API token of [`ADMIN_USER`] (ADMIN, all scopes).
pub const TOKEN: &str = "rpx_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
/// Username behind [`TOKEN`].
pub const ADMIN_USER: &str = "platform-admin";

/// Creates [`ADMIN_USER`] with the ADMIN platform role and registers [`TOKEN`] for it.
pub async fn seed_admin(pool: &PgPool) -> Uuid {
    seed_user(
        pool,
        ADMIN_USER,
        &["ADMIN"],
        Some((
            TOKEN,
            &[
                "apps:read",
                "apps:write",
                "roles:manage",
                "webhooks:manage",
                "audit:read",
                "plugins:manage",
            ],
        )),
    )
    .await
}

/// Creates an active user (no usable password) with `platform_roles`, plus optionally an API
/// token with the given value and scopes. Returns the user id.
pub async fn seed_user(
    pool: &PgPool,
    username: &str,
    platform_roles: &[&str],
    token: Option<(&str, &[&str])>,
) -> Uuid {
    let id = Uuid::new_v4();
    sqlx::query("insert into platform_users (id, username, password_hash) values ($1, $2, 'x')")
        .bind(id)
        .bind(username)
        .execute(pool)
        .await
        .unwrap();
    for role in platform_roles {
        sqlx::query(
            "insert into platform_user_roles (user_id, role, granted_by) values ($1, $2, 'test')",
        )
        .bind(id)
        .bind(role)
        .execute(pool)
        .await
        .unwrap();
    }
    if let Some((value, scopes)) = token {
        add_token(pool, id, value, scopes, None).await;
    }
    id
}

/// Registers an API token for `user_id`; `expires_in_secs` may be negative (already expired).
pub async fn add_token(
    pool: &PgPool,
    user_id: Uuid,
    value: &str,
    scopes: &[&str],
    expires_in_secs: Option<i64>,
) -> Uuid {
    let id = Uuid::new_v4();
    sqlx::query(
        "insert into api_tokens (id, user_id, name, token_hash, scopes, created_by, expires_at)
         values ($1, $2, 'test', encode(sha256(convert_to($3, 'UTF8')), 'hex'), $4, 'test',
                 now() + make_interval(secs => $5))",
    )
    .bind(id)
    .bind(user_id)
    .bind(value)
    .bind(scopes)
    .bind(expires_in_secs.map(|s| s as f64))
    .execute(pool)
    .await
    .unwrap();
    id
}

/// A fresh, well-formed token value.
pub fn new_token() -> String {
    format!("rpx_{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple())
}

/// Seeds [`ADMIN_USER`] (see [`seed_admin`]) and hands the pool back.
pub async fn seeded(pool: PgPool) -> PgPool {
    seed_admin(&pool).await;
    pool
}

/// Every department of the Purchase Request demo.
pub const DEPARTMENTS: [&str; 6] = ["FIN", "HR", "IT", "MKT", "OPS", "PRC"];

/// Gives `username` the `department` values in the Purchase Request demo (row policies).
pub async fn set_departments(pool: &PgPool, username: &str, values: &[&str]) {
    sqlx::query(
        "insert into user_attributes (user_id, application_id, name, value, granted_by)
         select u.id, a.id, 'department', v, 'test'
           from platform_users u, applications a, unnest($2::text[]) as v
          where u.username = $1 and a.slug = 'purchase-request'",
    )
    .bind(username)
    .bind(values.iter().map(|v| (*v).to_owned()).collect::<Vec<_>>())
    .execute(pool)
    .await
    .unwrap();
}
