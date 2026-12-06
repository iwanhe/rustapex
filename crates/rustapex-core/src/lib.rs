//! Shared building blocks used by every RustAPEX crate.
//!
//! This crate intentionally has no I/O and very few dependencies so that it can be
//! used from the runtime, the CLI, adapters and (later) plugins alike.

mod slug;

pub use slug::{Slug, SlugError};
pub use uuid::Uuid;

/// Platform version, taken from the workspace manifest at compile time.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Generates a new time-ordered (UUIDv7) identifier.
///
/// Time-ordered IDs keep B-tree indexes compact and make log correlation easier.
#[must_use]
pub fn new_id() -> Uuid {
    Uuid::now_v7()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_ids_are_unique_and_v7() {
        let a = new_id();
        let b = new_id();
        assert_ne!(a, b);
        assert_eq!(a.get_version_num(), 7);
    }
}
