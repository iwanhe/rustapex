use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

/// Maximum slug length, matching the `varchar(63)` columns in the platform database.
pub const MAX_SLUG_LEN: usize = 63;

/// A URL-safe, human-readable identifier such as `purchase-request`.
///
/// Rules: 1–63 characters, lowercase ASCII letters, digits and single hyphens,
/// starting with a letter and not ending with a hyphen.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Slug(String);

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SlugError {
    #[error("slug must not be empty")]
    Empty,
    #[error("slug must be at most {MAX_SLUG_LEN} characters")]
    TooLong,
    #[error("slug must start with a lowercase letter")]
    InvalidStart,
    #[error("slug may only contain lowercase letters, digits and single hyphens")]
    InvalidCharacter,
    #[error("slug must not end with a hyphen")]
    TrailingHyphen,
}

impl Slug {
    /// Validates and wraps a slug.
    pub fn parse(value: impl Into<String>) -> Result<Self, SlugError> {
        let value = value.into();
        validate(&value)?;
        Ok(Self(value))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

fn validate(value: &str) -> Result<(), SlugError> {
    let bytes = value.as_bytes();
    let Some(first) = bytes.first() else {
        return Err(SlugError::Empty);
    };
    if bytes.len() > MAX_SLUG_LEN {
        return Err(SlugError::TooLong);
    }
    if !first.is_ascii_lowercase() {
        return Err(SlugError::InvalidStart);
    }
    if bytes.last() == Some(&b'-') {
        return Err(SlugError::TrailingHyphen);
    }
    let mut previous_hyphen = false;
    for &b in bytes {
        let is_hyphen = b == b'-';
        let allowed = b.is_ascii_lowercase() || b.is_ascii_digit() || is_hyphen;
        if !allowed || (is_hyphen && previous_hyphen) {
            return Err(SlugError::InvalidCharacter);
        }
        previous_hyphen = is_hyphen;
    }
    Ok(())
}

impl FromStr for Slug {
    type Err = SlugError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

impl TryFrom<String> for Slug {
    type Error = SlugError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::parse(value)
    }
}

impl From<Slug> for String {
    fn from(value: Slug) -> Self {
        value.0
    }
}

impl AsRef<str> for Slug {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Slug {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_valid_slugs() {
        for s in ["hello", "purchase-request", "app1", "a-b-c-1"] {
            assert!(Slug::parse(s).is_ok(), "{s} should be valid");
        }
    }

    #[test]
    fn rejects_invalid_slugs() {
        let cases = [
            ("", SlugError::Empty),
            ("1app", SlugError::InvalidStart),
            ("-app", SlugError::InvalidStart),
            ("App", SlugError::InvalidStart),
            ("app-", SlugError::TrailingHyphen),
            ("app--x", SlugError::InvalidCharacter),
            ("app_x", SlugError::InvalidCharacter),
            ("app/../x", SlugError::InvalidCharacter),
        ];
        for (input, expected) in cases {
            assert_eq!(Slug::parse(input), Err(expected), "input {input:?}");
        }
        assert_eq!(Slug::parse("a".repeat(64)), Err(SlugError::TooLong));
    }

    #[test]
    fn serde_round_trip_validates() {
        let slug: Slug = serde_json::from_str("\"hello-world\"").unwrap();
        assert_eq!(slug.as_str(), "hello-world");
        assert!(serde_json::from_str::<Slug>("\"Hello\"").is_err());
    }
}
