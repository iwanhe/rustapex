//! File storage of file items (E06-015, ADR-0037): the backend, the scanner, the upload limit
//! and the signer of download links, and the `stored_files` references.

use std::sync::Arc;

use rustapex_storage::{LinkSigner, LocalStorage, NoScanner, Scanner, Storage};
use sqlx::PgPool;
use uuid::Uuid;

/// Default largest upload (`RUSTAPEX_UPLOAD_MAX_BYTES`): 10 MiB.
pub const DEFAULT_MAX_BYTES: usize = 10 * 1024 * 1024;
/// Default lifetime of a download link (`RUSTAPEX_FILE_LINK_TTL_SECONDS`): 5 minutes.
pub const DEFAULT_LINK_TTL: std::time::Duration = std::time::Duration::from_secs(300);

/// Where files go and how uploads are checked.
#[derive(Debug, Clone)]
pub struct FileStore {
    storage: Arc<dyn Storage>,
    scanner: Arc<dyn Scanner>,
    signer: LinkSigner,
    max_bytes: usize,
}

impl FileStore {
    #[must_use]
    pub fn new(
        storage: Arc<dyn Storage>,
        scanner: Arc<dyn Scanner>,
        signer: LinkSigner,
        max_bytes: usize,
    ) -> Self {
        Self {
            storage,
            scanner,
            signer,
            max_bytes,
        }
    }

    /// A directory under the system's temporary directory, no scanner, a random link secret
    /// and the default limit: for tests and embedding. [`crate::serve`] configures its own.
    #[must_use]
    pub fn temporary() -> Self {
        Self::new(
            Arc::new(LocalStorage::new(
                std::env::temp_dir().join("rustapex-files"),
            )),
            Arc::new(NoScanner),
            LinkSigner::random(DEFAULT_LINK_TTL),
            DEFAULT_MAX_BYTES,
        )
    }

    #[must_use]
    pub fn storage(&self) -> &dyn Storage {
        self.storage.as_ref()
    }

    #[must_use]
    pub fn scanner(&self) -> &dyn Scanner {
        self.scanner.as_ref()
    }

    #[must_use]
    pub fn signer(&self) -> &LinkSigner {
        &self.signer
    }

    /// The largest upload the server takes, whatever an item allows.
    #[must_use]
    pub fn max_bytes(&self) -> usize {
        self.max_bytes
    }
}

/// A stored file as the runtime shows it.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct StoredFile {
    pub id: Uuid,
    pub application_id: Uuid,
    pub page_id: String,
    pub item: String,
    pub name: String,
    pub content_type: String,
    pub size_bytes: i64,
    pub uploaded_by_id: Option<Uuid>,
}

/// What an upload records.
#[derive(Debug)]
pub struct NewFile<'a> {
    pub id: Uuid,
    pub application_id: Uuid,
    pub page_id: &'a str,
    pub item: &'a str,
    pub name: &'a str,
    pub content_type: &'a str,
    pub size_bytes: i64,
    pub sha256: &'a str,
    pub storage: &'a str,
    pub uploaded_by: &'a str,
    pub uploaded_by_id: Uuid,
}

pub async fn record(pool: &PgPool, file: &NewFile<'_>) -> Result<(), sqlx::Error> {
    sqlx::query(
        "insert into stored_files
            (id, application_id, page_id, item, name, content_type, size_bytes, sha256, storage,
             uploaded_by, uploaded_by_id)
         values ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)",
    )
    .bind(file.id)
    .bind(file.application_id)
    .bind(file.page_id)
    .bind(file.item)
    .bind(file.name)
    .bind(file.content_type)
    .bind(file.size_bytes)
    .bind(file.sha256)
    .bind(file.storage)
    .bind(file.uploaded_by)
    .bind(file.uploaded_by_id)
    .execute(pool)
    .await?;
    Ok(())
}

/// The file `id` of `application_id`, if there is one.
pub async fn find(
    pool: &PgPool,
    application_id: Uuid,
    id: Uuid,
) -> Result<Option<StoredFile>, sqlx::Error> {
    sqlx::query_as(
        "select id, application_id, page_id, item, name, content_type, size_bytes, uploaded_by_id
           from stored_files where id = $1 and application_id = $2",
    )
    .bind(id)
    .bind(application_id)
    .fetch_optional(pool)
    .await
}

/// A file name that is safe in a `Content-Disposition` header and on every file system:
/// no path, no control characters, at most 255 bytes.
#[must_use]
pub fn safe_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let cleaned: String = base
        .chars()
        .filter(|c| !c.is_control())
        .map(|c| {
            if matches!(c, '"' | ';' | ':' | '*' | '?' | '<' | '>' | '|') {
                '_'
            } else {
                c
            }
        })
        .collect();
    let trimmed = cleaned.trim().trim_start_matches('.');
    let mut out = String::new();
    for c in trimmed.chars() {
        if out.len() + c.len_utf8() > 255 {
            break;
        }
        out.push(c);
    }
    if out.is_empty() {
        "file".to_owned()
    } else {
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_lose_paths_and_header_characters() {
        assert_eq!(safe_name("../../etc/passwd"), "passwd");
        assert_eq!(safe_name("C:\\Users\\x\\quote.pdf"), "quote.pdf");
        assert_eq!(
            safe_name("a\"; filename=evil.html"),
            "a__ filename=evil.html"
        );
        assert_eq!(safe_name("line\r\nbreak.txt"), "linebreak.txt");
        assert_eq!(safe_name("..."), "file");
        assert_eq!(safe_name(".hidden"), "hidden");
        assert!(safe_name(&"é".repeat(300)).len() <= 255);
    }
}
