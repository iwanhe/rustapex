//! A directory on the server's disk (or a volume shared by every replica).

use std::path::{Path, PathBuf};

use async_trait::async_trait;
use tokio::io::AsyncWriteExt;

use crate::{Storage, StorageError, check_key};

/// Files under `root/<first two characters of the id>/<id>`.
#[derive(Debug, Clone)]
pub struct LocalStorage {
    root: PathBuf,
}

impl LocalStorage {
    /// Files under `root`; directories are created as files are stored.
    #[must_use]
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    fn path(&self, key: &str) -> Result<PathBuf, StorageError> {
        check_key(key)?;
        Ok(self.root.join(&key[..2]).join(key))
    }
}

fn unavailable(e: &std::io::Error) -> StorageError {
    StorageError::Unavailable(e.to_string())
}

#[async_trait]
impl Storage for LocalStorage {
    fn kind(&self) -> &'static str {
        "local"
    }

    async fn put(
        &self,
        key: &str,
        bytes: Vec<u8>,
        _content_type: &str,
    ) -> Result<(), StorageError> {
        let path = self.path(key)?;
        if let Some(dir) = path.parent() {
            tokio::fs::create_dir_all(dir)
                .await
                .map_err(|e| unavailable(&e))?;
        }
        if tokio::fs::try_exists(&path)
            .await
            .map_err(|e| unavailable(&e))?
        {
            return Err(StorageError::Unavailable(format!(
                "file {key} is already stored"
            )));
        }
        // Write a temporary file and rename it, so a reader never sees half a file.
        let tmp = path.with_extension("part");
        let mut file = tokio::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
            .await
            .map_err(|e| unavailable(&e))?;
        let written = async {
            file.write_all(&bytes).await?;
            file.sync_all().await
        }
        .await;
        if let Err(e) = written {
            drop(tokio::fs::remove_file(&tmp).await);
            return Err(unavailable(&e));
        }
        tokio::fs::rename(&tmp, &path)
            .await
            .map_err(|e| unavailable(&e))
    }

    async fn get(&self, key: &str) -> Result<Vec<u8>, StorageError> {
        match tokio::fs::read(self.path(key)?).await {
            Ok(bytes) => Ok(bytes),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(StorageError::NotFound),
            Err(e) => Err(unavailable(&e)),
        }
    }

    async fn delete(&self, key: &str) -> Result<(), StorageError> {
        match tokio::fs::remove_file(self.path(key)?).await {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(unavailable(&e)),
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[tokio::test]
    async fn stores_reads_and_deletes_by_id_only() {
        let dir = std::env::temp_dir().join(format!("rustapex-storage-{}", uuid::Uuid::new_v4()));
        let store = LocalStorage::new(&dir);
        let key = uuid::Uuid::new_v4().to_string();
        store
            .put(&key, b"hello".to_vec(), "text/plain")
            .await
            .unwrap();
        assert_eq!(store.get(&key).await.unwrap(), b"hello");
        assert!(
            store
                .put(&key, b"again".to_vec(), "text/plain")
                .await
                .is_err(),
            "written once"
        );
        store.delete(&key).await.unwrap();
        assert!(matches!(store.get(&key).await, Err(StorageError::NotFound)));
        store.delete(&key).await.unwrap();

        for bad in [
            "../etc/passwd",
            "a/b",
            "",
            "C2C3E1D2-0000-4000-8000-000000000000",
            "x".repeat(36).as_str(),
        ] {
            assert!(
                matches!(store.get(bad).await, Err(StorageError::InvalidKey)),
                "{bad}"
            );
        }
        drop(tokio::fs::remove_dir_all(&dir).await);
    }
}
