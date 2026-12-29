//! File storage for file items (E06-015, ADR-0037).
//!
//! An upload is checked before it is stored: its size against the limit, its type from its
//! *content* ([`sniff`]) against what the item accepts, and optionally by a virus scanner
//! ([`Scanner`]). Stored files are named by a random id, never by the uploaded name, and live
//! in a [`Storage`] backend: a local directory or an S3-compatible bucket (AWS S3, MinIO).
//! Downloads go through RustAPEX with a short-lived signed link ([`LinkSigner`]) and are
//! always served as an attachment.

mod local;
mod s3;
mod scan;
mod signed;
pub mod sniff;

use std::fmt::Debug;

use async_trait::async_trait;

pub use local::LocalStorage;
pub use s3::{S3Config, S3Storage};
pub use scan::{ClamdScanner, NoScanner, Scanner, Verdict};
pub use signed::{LinkSigner, SignedLink};

/// Why a storage operation failed.
#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    #[error("file not found")]
    NotFound,
    /// A key that is not a file id the server generated.
    #[error("invalid file key")]
    InvalidKey,
    #[error("file storage is not configured correctly: {0}")]
    Config(String),
    #[error("file storage is unavailable: {0}")]
    Unavailable(String),
}

/// Where stored files live. Keys are file ids ([`uuid::Uuid`] in hyphenated form).
#[async_trait]
pub trait Storage: Send + Sync + Debug {
    /// `local` or `s3`, for logs and the health check.
    fn kind(&self) -> &'static str;
    /// Stores `bytes` under `key`; a key is written once.
    async fn put(&self, key: &str, bytes: Vec<u8>, content_type: &str) -> Result<(), StorageError>;
    async fn get(&self, key: &str) -> Result<Vec<u8>, StorageError>;
    /// Removes `key`; removing a missing file is not an error.
    async fn delete(&self, key: &str) -> Result<(), StorageError>;
}

/// A key is a file id the server generated: anything else could name another path or object.
pub(crate) fn check_key(key: &str) -> Result<(), StorageError> {
    match uuid::Uuid::parse_str(key) {
        Ok(id) if id.hyphenated().to_string() == key => Ok(()),
        _ => Err(StorageError::InvalidKey),
    }
}
