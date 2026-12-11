//! Runtime metadata cache (E04-010, ADR-0016).
//!
//! The runtime needs the published definition of an application on every request. Loading it
//! means reading and parsing a JSON document of up to a few hundred kilobytes, so parsed
//! definitions are kept in process, keyed by (workspace, slug) and tagged with the revision and
//! checksum they were loaded for.
//!
//! **Freshness.** Publish, rollback and archive run `pg_notify` in their transaction, so every
//! replica that listens (see [`spawn_listener`]) drops the entry as soon as the change commits.
//! The replica that made the change drops it directly as well. Notifications can be lost (a
//! listener reconnecting), so an entry is also only trusted for the configured TTL: after it, the
//! next request checks the live revision and checksum with a small query and reloads only when
//! they changed. The TTL is therefore the bound on how long a replica can serve a superseded
//! revision; with a working listener it is the time a notification takes to arrive.
//!
//! Only published applications are cached, so the cache holds at most one entry per live
//! application and cannot be grown by requests for unknown slugs.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use serde::Serialize;
use sqlx::postgres::PgListener;
use sqlx::{PgPool, Postgres, Transaction};
use tokio::sync::OnceCell;
use uuid::Uuid;

use crate::error::ApiResult;
use crate::store::{self, VersionRecord};

/// PostgreSQL channel on which metadata changes are announced. Payload: `{workspace}:{slug}`.
pub const CHANNEL: &str = "rustapex_metadata_changed";

/// Default TTL: the longest a replica serves a superseded revision when a notification is lost.
pub const DEFAULT_TTL: Duration = Duration::from_secs(5);

/// A published application as the runtime serves it.
#[derive(Debug)]
pub struct PublishedApp {
    pub application_id: Uuid,
    pub workspace_id: Uuid,
    pub record: VersionRecord,
}

impl std::ops::Deref for PublishedApp {
    type Target = VersionRecord;

    fn deref(&self) -> &VersionRecord {
        &self.record
    }
}

#[derive(Debug, Clone)]
struct Entry {
    app: Arc<PublishedApp>,
    checked_at: Instant,
}

/// Counters for tests, benchmarks and diagnostics.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct CacheStats {
    /// Requests answered from the cache without a database round trip.
    pub hits: u64,
    /// Definitions read and parsed from the database.
    pub loads: u64,
    /// Expired entries confirmed current with the small revision/checksum query.
    pub revalidations: u64,
    /// Entries dropped because of a change (local or notified) or a lost listener connection.
    pub invalidations: u64,
}

/// In-process cache of published definitions; cheap to share (`Arc` inside `AppState`).
#[derive(Debug)]
pub struct MetadataCache {
    ttl: Duration,
    workspace: OnceCell<Uuid>,
    entries: RwLock<HashMap<(Uuid, String), Entry>>,
    /// Bumped by every invalidation; a load that raced with one is not stored.
    generation: AtomicU64,
    hits: AtomicU64,
    loads: AtomicU64,
    revalidations: AtomicU64,
    invalidations: AtomicU64,
}

impl Default for MetadataCache {
    fn default() -> Self {
        Self::new(DEFAULT_TTL)
    }
}

impl MetadataCache {
    /// A cache that trusts an entry for `ttl`. `Duration::ZERO` disables caching of
    /// definitions (every request reads the database, as before E04-010).
    #[must_use]
    pub fn new(ttl: Duration) -> Self {
        Self {
            ttl,
            workspace: OnceCell::new(),
            entries: RwLock::new(HashMap::new()),
            generation: AtomicU64::new(0),
            hits: AtomicU64::new(0),
            loads: AtomicU64::new(0),
            revalidations: AtomicU64::new(0),
            invalidations: AtomicU64::new(0),
        }
    }

    #[must_use]
    pub fn ttl(&self) -> Duration {
        self.ttl
    }

    #[must_use]
    pub fn stats(&self) -> CacheStats {
        CacheStats {
            hits: self.hits.load(Ordering::Relaxed),
            loads: self.loads.load(Ordering::Relaxed),
            revalidations: self.revalidations.load(Ordering::Relaxed),
            invalidations: self.invalidations.load(Ordering::Relaxed),
        }
    }

    /// The default workspace (it never changes while the server runs).
    pub async fn default_workspace(&self, pool: &PgPool) -> ApiResult<Uuid> {
        self.workspace
            .get_or_try_init(|| store::default_workspace(pool))
            .await
            .copied()
    }

    /// The live version of `slug`, or `None` when the application is not published.
    pub async fn published(
        &self,
        pool: &PgPool,
        slug: &str,
    ) -> ApiResult<Option<Arc<PublishedApp>>> {
        let workspace = self.default_workspace(pool).await?;
        if self.ttl.is_zero() {
            self.loads.fetch_add(1, Ordering::Relaxed);
            return Ok(store::published_definition(pool, workspace, slug)
                .await?
                .map(|(application_id, record)| {
                    Arc::new(PublishedApp {
                        application_id,
                        workspace_id: workspace,
                        record,
                    })
                }));
        }
        let key = (workspace, slug.to_owned());
        let cached = self.read().get(&key).cloned();
        if let Some(entry) = &cached
            && entry.checked_at.elapsed() < self.ttl
        {
            self.hits.fetch_add(1, Ordering::Relaxed);
            return Ok(Some(entry.app.clone()));
        }
        let generation = self.generation.load(Ordering::Acquire);
        if let Some(entry) = cached {
            // Expired: one small query decides whether the parsed definition is still live.
            let head = store::published_head(pool, workspace, slug).await?;
            let app = &entry.app;
            if head.as_ref().is_some_and(|(id, revision, checksum)| {
                *id == app.application_id
                    && *revision == app.record.info.revision
                    && *checksum == app.record.info.checksum
            }) {
                self.revalidations.fetch_add(1, Ordering::Relaxed);
                self.store(key, entry.app.clone(), generation);
                return Ok(Some(entry.app));
            }
            if head.is_none() {
                self.remove(&key);
                return Ok(None);
            }
        }
        self.loads.fetch_add(1, Ordering::Relaxed);
        let Some((application_id, record)) =
            store::published_definition(pool, workspace, slug).await?
        else {
            self.remove(&key);
            return Ok(None);
        };
        let app = Arc::new(PublishedApp {
            application_id,
            workspace_id: workspace,
            record,
        });
        self.store(key, app.clone(), generation);
        Ok(Some(app))
    }

    /// Drops the entry of one application (after a publish, rollback or archive).
    pub fn invalidate(&self, workspace: Uuid, slug: &str) {
        self.generation.fetch_add(1, Ordering::AcqRel);
        if self.write().remove(&(workspace, slug.to_owned())).is_some() {
            self.invalidations.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// Drops every entry (a notification may have been missed).
    pub fn clear(&self) {
        self.generation.fetch_add(1, Ordering::AcqRel);
        let mut entries = self.write();
        let n = entries.len() as u64;
        entries.clear();
        self.invalidations.fetch_add(n, Ordering::Relaxed);
    }

    /// Applies a notification payload (`{workspace}:{slug}`); anything else clears the cache.
    pub fn apply_notification(&self, payload: &str) {
        match payload
            .split_once(':')
            .and_then(|(ws, slug)| Some((ws.parse::<Uuid>().ok()?, slug)))
        {
            Some((workspace, slug)) => self.invalidate(workspace, slug),
            None => {
                tracing::warn!("unexpected metadata change notification; clearing the cache");
                self.clear();
            }
        }
    }

    fn store(&self, key: (Uuid, String), app: Arc<PublishedApp>, generation: u64) {
        let mut entries = self.write();
        // Checked under the write lock: an invalidation that ran during the load wins.
        if self.generation.load(Ordering::Acquire) == generation {
            entries.insert(
                key,
                Entry {
                    app,
                    checked_at: Instant::now(),
                },
            );
        }
    }

    fn remove(&self, key: &(Uuid, String)) {
        self.write().remove(key);
    }

    fn read(&self) -> std::sync::RwLockReadGuard<'_, HashMap<(Uuid, String), Entry>> {
        // A panic while holding the lock cannot leave the map half-updated (single calls).
        self.entries.read().unwrap_or_else(|e| e.into_inner())
    }

    fn write(&self) -> std::sync::RwLockWriteGuard<'_, HashMap<(Uuid, String), Entry>> {
        self.entries.write().unwrap_or_else(|e| e.into_inner())
    }
}

/// Announces a change of the live version of `slug` to every replica. Runs in the change's
/// transaction: PostgreSQL delivers the notification only if (and when) it commits.
pub async fn notify_changed(
    tx: &mut Transaction<'_, Postgres>,
    workspace: Uuid,
    slug: &str,
) -> ApiResult<()> {
    sqlx::query("select pg_notify($1, $2)")
        .bind(CHANNEL)
        .bind(format!("{workspace}:{slug}"))
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// Listens for metadata changes made by any replica and drops the affected entries. Whenever
/// the listening connection is (re)established or lost, the whole cache is dropped, because
/// notifications sent in the meantime are gone. Ends when the pool is closed.
pub fn spawn_listener(pool: PgPool, cache: Arc<MetadataCache>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            if pool.is_closed() {
                return;
            }
            match listen(&pool, &cache).await {
                Ok(()) => return,
                Err(e) => {
                    tracing::warn!(error = %e, "metadata change listener failed; retrying");
                    cache.clear();
                }
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    })
}

async fn listen(pool: &PgPool, cache: &MetadataCache) -> Result<(), sqlx::Error> {
    let mut listener = PgListener::connect_with(pool).await?;
    listener.listen(CHANNEL).await?;
    cache.clear();
    tracing::debug!("listening for metadata changes");
    loop {
        match listener.try_recv().await {
            Ok(Some(notification)) => cache.apply_notification(notification.payload()),
            Ok(None) => {
                tracing::info!("metadata change listener reconnected; clearing the cache");
                cache.clear();
            }
            Err(sqlx::Error::PoolClosed) => return Ok(()),
            Err(e) => return Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notifications_name_one_entry_or_clear_everything() {
        let cache = MetadataCache::default();
        let ws = Uuid::new_v4();
        cache.apply_notification(&format!("{ws}:sales"));
        cache.apply_notification("garbage");
        cache.apply_notification("not-a-uuid:sales");
        // Nothing was cached, so nothing was counted, but every call bumped the generation.
        assert_eq!(cache.generation.load(Ordering::Relaxed), 3);
        assert_eq!(cache.stats(), CacheStats::default());
    }

    #[test]
    fn a_load_that_raced_with_an_invalidation_is_not_stored() {
        let cache = MetadataCache::default();
        let ws = Uuid::new_v4();
        let app = Arc::new(PublishedApp {
            application_id: Uuid::new_v4(),
            workspace_id: ws,
            record: VersionRecord {
                info: crate::store::VersionInfo {
                    revision: 1,
                    version: "1.0.0".into(),
                    schema_version: "1.0".into(),
                    status: "published".into(),
                    checksum: "c".into(),
                    created_by: "t".into(),
                    created_at: time::OffsetDateTime::UNIX_EPOCH,
                    updated_at: time::OffsetDateTime::UNIX_EPOCH,
                    published_at: None,
                },
                definition: serde_json::from_value(serde_json::json!({
                    "schema_version": "1.0",
                    "application": {"id": "a", "name": "A", "slug": "a", "version": "1.0.0"},
                    "pages": []
                }))
                .expect("definition"),
            },
        });
        let generation = cache.generation.load(Ordering::Acquire);
        cache.invalidate(ws, "a");
        cache.store((ws, "a".into()), app.clone(), generation);
        assert!(cache.read().is_empty(), "stale load must not be stored");
        let generation = cache.generation.load(Ordering::Acquire);
        cache.store((ws, "a".into()), app, generation);
        assert_eq!(cache.read().len(), 1);
        cache.invalidate(ws, "a");
        assert!(cache.read().is_empty());
        assert_eq!(cache.stats().invalidations, 1);
    }
}
