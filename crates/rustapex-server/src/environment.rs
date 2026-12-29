//! The environment a server serves (E10-007, ADR-0034): its name and whether changes need an
//! approved deployment.
//!
//! Every environment (development, QA, UAT, production) has its own RustAPEX server and
//! platform database; the same package is deployed to each. In an environment with
//! `deploy_approval` (`RUSTAPEX_DEPLOY_APPROVAL=required`, typically production) the
//! application metadata changes only through deployments another user approved: a deployment
//! or rollback request waits as `pending`, and creating, saving, generating, publishing and
//! archiving through the platform API are refused (409 `protected_environment`).

use serde::Serialize;

/// Maximum length of an environment name.
pub const MAX_NAME_LEN: usize = 63;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EnvironmentConfig {
    /// Shown to users and recorded on every deployment, e.g. `production`.
    pub name: String,
    /// Deployments and rollbacks wait for another user's approval.
    pub deploy_approval: bool,
}

impl Default for EnvironmentConfig {
    fn default() -> Self {
        Self {
            name: "development".to_owned(),
            deploy_approval: false,
        }
    }
}

impl EnvironmentConfig {
    /// Checks a name: letters, digits, `.`, `_` and `-`, starting with a letter or digit.
    pub fn new(name: &str, deploy_approval: bool) -> Result<Self, String> {
        let name = name.trim();
        let valid = !name.is_empty()
            && name.len() <= MAX_NAME_LEN
            && name.starts_with(|c: char| c.is_ascii_alphanumeric())
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
        if !valid {
            return Err(format!(
                "environment name `{name}` must be 1 to {MAX_NAME_LEN} letters, digits, `.`, `_` \
                 or `-`, starting with a letter or digit"
            ));
        }
        Ok(Self {
            name: name.to_owned(),
            deploy_approval,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_checked() {
        assert_eq!(
            EnvironmentConfig::new(" production ", true).map(|e| e.name),
            Ok("production".to_owned())
        );
        for bad in ["", "-qa", "qa env", "q/a", &"x".repeat(64)] {
            assert!(EnvironmentConfig::new(bad, false).is_err(), "{bad}");
        }
        assert!(!EnvironmentConfig::default().deploy_approval);
    }
}
