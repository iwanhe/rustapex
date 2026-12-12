//! Users, passwords and sessions against a real PostgreSQL (E07-001, E07-002, E07-004).
#![allow(clippy::unwrap_used)]

use std::time::{Duration, Instant};

use argon2::{Algorithm, Argon2, Params, PasswordHasher, Version};
use rustapex_auth::{
    AuthError, ClientInfo, NewUser, Password, SessionConfig, SessionRejection, SessionStore,
    UserStatus, UserStore, password,
};
use sqlx::PgPool;

const PW: &str = "kata-sandi-yang-panjang";

fn new_user(username: &str) -> NewUser {
    NewUser {
        username: username.to_owned(),
        email: Some(format!("{}@example.com", username.to_lowercase())),
        display_name: None,
        password: Password::new(PW),
    }
}

fn client() -> ClientInfo {
    ClientInfo {
        ip_address: Some("10.0.0.7".into()),
        user_agent: Some("test-agent".into()),
    }
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn usernames_are_normalised_and_unique_case_insensitively(pool: PgPool) {
    let users = UserStore::new(pool.clone());
    let u = users
        .create(&new_user("  Iwan.Herdian "), "test")
        .await
        .unwrap();
    assert_eq!(u.username, "iwan.herdian");
    assert_eq!(u.status, UserStatus::Active);
    assert!(matches!(
        users.create(&new_user("IWAN.HERDIAN"), "test").await,
        Err(AuthError::UsernameTaken)
    ));
    assert!(users.find("IwAn.HeRdIaN").await.unwrap().is_some());

    for bad in ["", "-x", "with space", "ümlaut", "a/b", &"x".repeat(101)] {
        assert!(
            matches!(
                users.create(&new_user(bad), "test").await,
                Err(AuthError::InvalidUsername)
            ),
            "{bad:?}"
        );
    }
    let mut weak = new_user("budi");
    weak.password = Password::new("short");
    assert!(matches!(
        users.create(&weak, "test").await,
        Err(AuthError::Policy(_))
    ));
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn passwords_are_stored_as_argon2id_and_never_in_audit(pool: PgPool) {
    let users = UserStore::new(pool.clone());
    users.create(&new_user("siti"), "cli").await.unwrap();
    let hash: String = sqlx::query_scalar("select password_hash from platform_users")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(hash.starts_with("$argon2id$v=19$m=19456,t=2,p=1$"));
    assert!(!hash.contains(PW));
    let audit: Vec<String> = sqlx::query_scalar(
        "select coalesce(new_data::text, '') from audit_logs where object_type = 'platform_user'",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(audit.len(), 1);
    assert!(
        audit
            .iter()
            .all(|a| !a.contains(PW) && !a.contains("argon2")),
        "{audit:?}"
    );
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn authenticate_checks_password_status_and_counts_failures(pool: PgPool) {
    let users = UserStore::new(pool.clone());
    users.create(&new_user("agus"), "test").await.unwrap();

    let ok = users
        .authenticate("AGUS", &Password::new(PW))
        .await
        .unwrap();
    assert!(ok.last_login_at.is_some());
    assert!(matches!(
        users
            .authenticate("agus", &Password::new("wrong-password-123"))
            .await,
        Err(AuthError::InvalidCredentials)
    ));
    assert!(matches!(
        users.authenticate("nobody", &Password::new(PW)).await,
        Err(AuthError::InvalidCredentials)
    ));
    let failed: i32 = sqlx::query_scalar("select failed_logins from platform_users")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(failed, 1);

    users
        .set_status("agus", UserStatus::Disabled, "admin")
        .await
        .unwrap();
    assert!(matches!(
        users.authenticate("agus", &Password::new(PW)).await,
        Err(AuthError::Disabled)
    ));
    users
        .set_status("agus", UserStatus::Active, "admin")
        .await
        .unwrap();
    users
        .authenticate("agus", &Password::new(PW))
        .await
        .unwrap();
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn unknown_users_take_as_long_as_wrong_passwords(pool: PgPool) {
    // An unknown user must cost at least one real password verification, so the response time
    // does not reveal whether a username exists. Compare against a bare Argon2 verification
    // rather than a whole wrong-password login: that one also writes `failed_logins`, and a
    // database write stalled by parallel tests made the comparison flaky.
    let users = UserStore::new(pool);
    users.create(&new_user("timing"), "test").await.unwrap();
    let wrong = Password::new("definitely-not-it-123");
    let reference = password::hash(&Password::new("reference-password-456")).unwrap();
    // Warm up (dummy hash creation, connection pool).
    let _ = users.authenticate("ghost", &wrong).await;
    let _ = password::verify(&wrong, &reference);

    let mut verify = Duration::ZERO;
    let mut unknown = Duration::ZERO;
    for _ in 0..6 {
        let t = Instant::now();
        assert!(!password::verify(&wrong, &reference));
        verify += t.elapsed();
        let t = Instant::now();
        assert!(matches!(
            users.authenticate("ghost-user", &wrong).await,
            Err(AuthError::InvalidCredentials)
        ));
        unknown += t.elapsed();
    }
    let ratio = unknown.as_secs_f64() / verify.as_secs_f64();
    assert!(
        ratio >= 0.75,
        "unknown {unknown:?} vs one verification {verify:?} (ratio {ratio:.2})"
    );
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn old_hashes_are_upgraded_on_login(pool: PgPool) {
    let users = UserStore::new(pool.clone());
    users.create(&new_user("legacy"), "test").await.unwrap();
    let weak = Argon2::new(
        Algorithm::Argon2id,
        Version::V0x13,
        Params::new(8 * 1024, 1, 1, None).unwrap(),
    )
    .hash_password(PW.as_bytes())
    .unwrap()
    .to_string();
    sqlx::query("update platform_users set password_hash = $1")
        .bind(&weak)
        .execute(&pool)
        .await
        .unwrap();

    users
        .authenticate("legacy", &Password::new(PW))
        .await
        .unwrap();
    let now: String = sqlx::query_scalar("select password_hash from platform_users")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(now.starts_with("$argon2id$v=19$m=19456,t=2,p=1$"), "{now}");
    users
        .authenticate("legacy", &Password::new(PW))
        .await
        .unwrap();
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn bootstrap_creates_the_first_user_exactly_once(pool: PgPool) {
    let users = UserStore::new(pool.clone());
    let mut tasks = Vec::new();
    for _ in 0..4 {
        let users = users.clone();
        tasks.push(tokio::spawn(async move {
            users.bootstrap(&new_user("admin")).await.unwrap()
        }));
    }
    let mut created = 0;
    for t in tasks {
        created += usize::from(t.await.unwrap().is_some());
    }
    assert_eq!(created, 1);
    assert_eq!(users.count().await.unwrap(), 1);
    assert!(
        users
            .bootstrap(&new_user("second"))
            .await
            .unwrap()
            .is_none()
    );
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn logout_rotation_and_revocation_end_sessions(pool: PgPool) {
    let users = UserStore::new(pool.clone());
    let user = users.create(&new_user("rina"), "test").await.unwrap();
    let sessions = SessionStore::new(pool.clone(), SessionConfig::default());

    let (token, session) = sessions.create(user.id, &client()).await.unwrap();
    assert_eq!(
        sessions.validate(&token).await.unwrap().unwrap().id,
        session.id
    );

    // Only the hash is stored.
    let stored: String = sqlx::query_scalar("select token_hash from sessions")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_ne!(stored, token.expose());
    let any_plain: i64 =
        sqlx::query_scalar("select count(*) from sessions s where s::text like '%' || $1 || '%'")
            .bind(token.expose())
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(any_plain, 0);

    // Rotation: old token dead, new token alive.
    let (rotated, _) = sessions.rotate(&token, &client()).await.unwrap().unwrap();
    assert_eq!(
        sessions.validate(&token).await.unwrap(),
        Err(SessionRejection::Revoked)
    );
    sessions.validate(&rotated).await.unwrap().unwrap();
    assert!(
        sessions.rotate(&token, &client()).await.unwrap().is_none(),
        "a dead token cannot be rotated"
    );

    // Logout (release gate: a session must not work after logout).
    assert!(sessions.revoke(&rotated, "logout").await.unwrap());
    assert_eq!(
        sessions.validate(&rotated).await.unwrap(),
        Err(SessionRejection::Revoked)
    );
    assert!(!sessions.revoke(&rotated, "logout").await.unwrap());

    // Admin-forced sign-out, password reset and disabling all end every session.
    let (a, _) = sessions.create(user.id, &client()).await.unwrap();
    let (b, _) = sessions.create(user.id, &client()).await.unwrap();
    assert_eq!(
        sessions
            .revoke_user(user.id, "admin", "test")
            .await
            .unwrap(),
        2
    );
    assert_eq!(
        sessions.validate(&a).await.unwrap(),
        Err(SessionRejection::Revoked)
    );
    // E07-011: forced sign-out is audited; revoking nothing writes nothing.
    let revoked: Vec<(String, String, serde_json::Value)> = sqlx::query_as(
        "select actor, object_id, new_data from audit_logs where action = 'session_revoked'",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(revoked.len(), 1);
    assert_eq!(
        (revoked[0].0.as_str(), revoked[0].1.as_str()),
        ("test", "rina")
    );
    assert_eq!(revoked[0].2["sessions"], 2);
    assert_eq!(
        sessions
            .revoke_user(user.id, "admin", "test")
            .await
            .unwrap(),
        0
    );
    let count: i64 =
        sqlx::query_scalar("select count(*) from audit_logs where action = 'session_revoked'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(count, 1);
    assert_eq!(
        sessions.validate(&b).await.unwrap(),
        Err(SessionRejection::Revoked)
    );

    let (c, _) = sessions.create(user.id, &client()).await.unwrap();
    users
        .reset_password("rina", &Password::new("another-long-password"), "admin")
        .await
        .unwrap();
    assert_eq!(
        sessions.validate(&c).await.unwrap(),
        Err(SessionRejection::Revoked)
    );

    let (d, _) = sessions.create(user.id, &client()).await.unwrap();
    users
        .set_status("rina", UserStatus::Disabled, "admin")
        .await
        .unwrap();
    assert_eq!(
        sessions.validate(&d).await.unwrap(),
        Err(SessionRejection::Revoked)
    );
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn idle_and_absolute_timeouts_expire_sessions(pool: PgPool) {
    let users = UserStore::new(pool.clone());
    let user = users.create(&new_user("joko"), "test").await.unwrap();

    // Idle timeout 1 s.
    let short_idle = SessionStore::new(
        pool.clone(),
        SessionConfig {
            idle_timeout: Duration::from_secs(1),
            absolute_timeout: Duration::from_secs(60),
            touch_interval: Duration::ZERO,
        },
    );
    let (idle, _) = short_idle.create(user.id, &client()).await.unwrap();
    short_idle.validate(&idle).await.unwrap().unwrap();
    tokio::time::sleep(Duration::from_millis(1300)).await;
    assert_eq!(
        short_idle.validate(&idle).await.unwrap(),
        Err(SessionRejection::Expired)
    );

    // Activity slides the idle deadline, but never past the absolute deadline.
    // Margins are wide on purpose: CI runners can stall for hundreds of milliseconds.
    let sliding = SessionStore::new(
        pool.clone(),
        SessionConfig {
            idle_timeout: Duration::from_millis(1500),
            absolute_timeout: Duration::from_secs(4),
            touch_interval: Duration::ZERO,
        },
    );
    let (busy, _) = sliding.create(user.id, &client()).await.unwrap();
    let started = std::time::Instant::now();
    // Touches at ~0.8, 1.6, 2.4 and 3.2 s: the later ones are past the original idle
    // deadline (1.5 s), so they only succeed because activity slides it.
    for _ in 0..4 {
        tokio::time::sleep(Duration::from_millis(800)).await;
        if started.elapsed() >= Duration::from_millis(3800) {
            break; // runner too slow to touch safely before the absolute deadline
        }
        sliding.validate(&busy).await.unwrap().unwrap();
    }
    // Past the absolute deadline (4 s), whatever the idle deadline says.
    tokio::time::sleep(Duration::from_millis(4300).saturating_sub(started.elapsed())).await;
    assert_eq!(
        sliding.validate(&busy).await.unwrap(),
        Err(SessionRejection::Expired)
    );

    // Expired sessions are purged after the retention window.
    assert!(sliding.purge_expired(Duration::ZERO).await.unwrap() >= 2);
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn unknown_tokens_are_rejected(pool: PgPool) {
    let sessions = SessionStore::new(pool, SessionConfig::default());
    let forged = rustapex_auth::SessionToken::from_client(&"a".repeat(64)).unwrap();
    assert_eq!(
        sessions.validate(&forged).await.unwrap(),
        Err(SessionRejection::Unknown)
    );
}
