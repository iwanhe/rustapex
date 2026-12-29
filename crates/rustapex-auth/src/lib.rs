//! RustAPEX authentication: platform users (E07-001), Argon2id password hashing (E07-002) and
//! server-side sessions (E07-004), roles (E07-005) and personal API tokens (E07-010).
//!
//! Secrets never leave this crate in printable form: [`Password`] and [`SessionToken`] redact
//! themselves in `Debug`, password hashes are never part of [`User`], and only the SHA-256 of a
//! session token is stored.

pub mod attributes;
mod audit;
pub mod password;
pub mod roles;
pub mod sessions;
pub mod tokens;
pub mod users;

pub use attributes::{AttributeStore, UserAttribute};
pub use audit::AuditActor;
pub use password::{Password, PolicyError};
pub use roles::{
    ApplicationRole, Permission, PlatformRole, RoleStore, RoleSync, permissions_of,
    sync_application_roles,
};
pub use sessions::{
    ClientInfo, SESSION_COOKIE, Session, SessionConfig, SessionRejection, SessionStore,
    SessionToken, clear_session_cookie, session_cookie, token_from_cookie_header,
};
pub use tokens::{API_TOKEN_PREFIX, ApiToken, ApiTokenInfo, ApiTokenStore, NewApiToken, Scopes};
pub use users::{NewUser, User, UserStatus, UserStore, normalize_username};

#[derive(Debug, thiserror::Error)]
pub enum AuthError {
    #[error(
        "username must be 1–100 characters: lowercase letters, digits and . _ @ -, starting with a letter or digit"
    )]
    InvalidUsername,
    /// A user attribute value that cannot be stored (E07-012).
    #[error("{0}")]
    InvalidAttribute(String),
    #[error("this username is already taken")]
    UsernameTaken,
    #[error("this email address is already in use")]
    EmailTaken,
    #[error(transparent)]
    Policy(#[from] PolicyError),
    /// Wrong username or password. Show the same message as for [`AuthError::Disabled`].
    #[error("invalid username or password")]
    InvalidCredentials,
    /// Correct password but the account is disabled. Never reveal this to the client.
    #[error("account disabled")]
    Disabled,
    #[error("user not found")]
    NotFound,
    #[error("unknown role")]
    UnknownRole,
    #[error("this role is no longer declared by the published application")]
    RetiredRole,
    #[error("unknown scope (valid scopes: apps:read, apps:write, roles:manage)")]
    UnknownScope,
    #[error("token name must be 1–100 characters")]
    InvalidTokenName,
    #[error("token lifetime must be between 1 day and 365 days")]
    InvalidLifetime,
    #[error("the last active administrator cannot lose the ADMIN role")]
    LastAdmin,
    #[error("password hashing failed")]
    Hashing,
    #[error("secure random generator unavailable")]
    Random,
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}
