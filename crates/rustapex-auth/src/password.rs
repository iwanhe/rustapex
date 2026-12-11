//! Argon2id password hashing (E07-002).
//!
//! Parameters follow the OWASP Password Storage Cheat Sheet minimum for Argon2id:
//! m = 19 MiB, t = 2, p = 1 — which is `argon2::Params::DEFAULT`. Hashes are PHC strings
//! (`$argon2id$v=19$m=19456,t=2,p=1$…`), so parameters can be raised later and old hashes are
//! upgraded on the next successful login ([`needs_rehash`]).

use std::fmt;
use std::sync::LazyLock;

use argon2::password_hash::phc::PasswordHash;
use argon2::{Algorithm, Argon2, Params, PasswordHasher, PasswordVerifier, Version};

/// Minimum password length (characters).
pub const MIN_PASSWORD_LEN: usize = 12;
/// Maximum password length (bytes) — bounds hashing cost for hostile input.
pub const MAX_PASSWORD_BYTES: usize = 1024;

/// A password held only as long as needed; never printed.
#[derive(Clone)]
pub struct Password(String);

impl Password {
    #[must_use]
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub(crate) fn as_bytes(&self) -> &[u8] {
        self.0.as_bytes()
    }
}

impl fmt::Debug for Password {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Password(***)")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PolicyError {
    #[error("password must be at least {MIN_PASSWORD_LEN} characters")]
    TooShort,
    #[error("password must be at most {MAX_PASSWORD_BYTES} bytes")]
    TooLong,
    #[error("password must not be blank")]
    Blank,
    #[error("password must not contain the username")]
    ContainsUsername,
}

/// Checks a new password against the platform policy.
pub fn check_policy(username: &str, password: &Password) -> Result<(), PolicyError> {
    let p = &password.0;
    if p.len() > MAX_PASSWORD_BYTES {
        return Err(PolicyError::TooLong);
    }
    if p.trim().is_empty() {
        return Err(PolicyError::Blank);
    }
    if p.chars().count() < MIN_PASSWORD_LEN {
        return Err(PolicyError::TooShort);
    }
    if !username.is_empty() && p.to_lowercase().contains(&username.to_lowercase()) {
        return Err(PolicyError::ContainsUsername);
    }
    Ok(())
}

fn hasher() -> Argon2<'static> {
    Argon2::new(Algorithm::Argon2id, Version::V0x13, Params::DEFAULT)
}

/// Hashes a password into an Argon2id PHC string.
pub fn hash(password: &Password) -> Result<String, argon2::password_hash::Error> {
    Ok(hasher().hash_password(password.as_bytes())?.to_string())
}

/// Verifies a password against a stored PHC string. Malformed hashes never verify.
#[must_use]
pub fn verify(password: &Password, phc: &str) -> bool {
    if password.as_bytes().len() > MAX_PASSWORD_BYTES {
        return false;
    }
    PasswordHash::new(phc).is_ok_and(|h| hasher().verify_password(password.as_bytes(), &h).is_ok())
}

/// `true` when a stored hash uses another algorithm, version or weaker/older parameters.
#[must_use]
pub fn needs_rehash(phc: &str) -> bool {
    let Ok(h) = PasswordHash::new(phc) else {
        return true;
    };
    if h.algorithm.as_str() != "argon2id" || h.version != Some(0x13) {
        return true;
    }
    match Params::try_from(&h) {
        Ok(p) => {
            let d = Params::DEFAULT;
            p.m_cost() != d.m_cost() || p.t_cost() != d.t_cost() || p.p_cost() != d.p_cost()
        }
        Err(_) => true,
    }
}

/// A valid hash of a random password, verified against when a username does not exist, so an
/// unknown user costs the same time as a wrong password (no user enumeration by timing).
static DUMMY_HASH: LazyLock<String> = LazyLock::new(|| {
    let mut random = [0u8; 32];
    let _ = getrandom::fill(&mut random);
    hash(&Password::new(hex::encode(random))).unwrap_or_default()
});

/// Spends the same work as [`verify`] and always fails.
pub fn verify_dummy(password: &Password) {
    let _ = verify(password, &DUMMY_HASH);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashes_are_argon2id_phc_strings_with_owasp_parameters() {
        let h = hash(&Password::new("correct horse battery")).unwrap();
        assert!(h.starts_with("$argon2id$v=19$m=19456,t=2,p=1$"), "{h}");
        assert!(verify(&Password::new("correct horse battery"), &h));
        assert!(!verify(&Password::new("correct horse batterz"), &h));
        assert!(!needs_rehash(&h));
        // Same password, different salt.
        assert_ne!(h, hash(&Password::new("correct horse battery")).unwrap());
    }

    #[test]
    fn older_or_foreign_hashes_need_rehash_and_garbage_never_verifies() {
        let weak = Argon2::new(
            Algorithm::Argon2id,
            Version::V0x13,
            Params::new(8 * 1024, 1, 1, None).unwrap(),
        )
        .hash_password(b"password-password")
        .unwrap()
        .to_string();
        assert!(
            verify(&Password::new("password-password"), &weak),
            "old params still verify"
        );
        assert!(needs_rehash(&weak));
        let argon2i = Argon2::new(Algorithm::Argon2i, Version::V0x13, Params::DEFAULT)
            .hash_password(b"password-password")
            .unwrap()
            .to_string();
        assert!(needs_rehash(&argon2i));
        for garbage in ["", "plaintext", "$argon2id$v=19$m=1$broken"] {
            assert!(!verify(&Password::new("x"), garbage));
            assert!(needs_rehash(garbage));
        }
    }

    #[test]
    fn policy() {
        let p = |s: &str| Password::new(s);
        assert_eq!(
            check_policy("iwan", &p("short")),
            Err(PolicyError::TooShort)
        );
        assert_eq!(
            check_policy("iwan", &p("            ")),
            Err(PolicyError::Blank)
        );
        assert_eq!(
            check_policy("iwan", &p("my-IWAN-password-123")),
            Err(PolicyError::ContainsUsername)
        );
        assert_eq!(
            check_policy("iwan", &p(&"x".repeat(1025))),
            Err(PolicyError::TooLong)
        );
        assert_eq!(check_policy("iwan", &p("kata sandi panjang ✓")), Ok(()));
    }

    #[test]
    fn passwords_never_print() {
        assert_eq!(
            format!("{:?}", Password::new("s3cret-value")),
            "Password(***)"
        );
    }
}
