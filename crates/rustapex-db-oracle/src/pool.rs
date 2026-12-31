//! A small connection pool around the blocking driver.
//!
//! A semaphore bounds the open connections and gives callers an acquire timeout; idle
//! connections are kept in a list. Every lease ends with a rollback, so a connection always
//! returns to the pool clean; a transaction's lease also starts `set transaction read only`. A connection that failed at the
//! network level or timed out is closed instead of returned.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use oracledb::Connection;
use rustapex_db::DatabaseError;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::OracleSettings;
use crate::codec::map_error;

/// Idle connections older than this are pinged before they are handed out.
const PING_AFTER_IDLE: Duration = Duration::from_secs(60);

#[derive(Clone)]
pub(crate) struct Pool {
    inner: Arc<Inner>,
}

struct Inner {
    config: oracledb::Config,
    statement_timeout: Duration,
    acquire_timeout: Duration,
    max_connections: usize,
    idle: Mutex<Vec<(Connection, Instant)>>,
    permits: Arc<Semaphore>,
}

impl std::fmt::Debug for Pool {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The driver's configuration holds the credentials: never print it.
        f.debug_struct("Pool")
            .field("max_connections", &self.inner.max_connections)
            .field("available", &self.inner.permits.available_permits())
            .finish_non_exhaustive()
    }
}

impl Pool {
    pub(crate) fn new(settings: OracleSettings) -> Result<Self, DatabaseError> {
        if settings.max_connections == 0 {
            return Err(DatabaseError::InvalidRequest(
                "max_connections must be at least 1".to_owned(),
            ));
        }
        let config = oracledb::Config::default()
            .set_credentials(&settings.user, &settings.password)
            .set_connect_string(&settings.connect_string)
            // The driver's message can quote the connect string; keep it generic.
            .map_err(|_| DatabaseError::InvalidRequest("invalid Oracle connect string".to_owned()))?
            .set_transport_connect_timeout(Some(settings.connect_timeout))
            .set_program("rustapex")
            .map_err(|e| DatabaseError::Other(e.to_string()))?;
        Ok(Self {
            inner: Arc::new(Inner {
                config,
                statement_timeout: settings.statement_timeout,
                acquire_timeout: settings.acquire_timeout,
                max_connections: settings.max_connections,
                idle: Mutex::new(Vec::new()),
                permits: Arc::new(Semaphore::new(settings.max_connections)),
            }),
        })
    }

    /// Takes a connection; with `read_only`, a read-only transaction is started on it.
    pub(crate) async fn lease(
        &self,
        statement_timeout: Option<Duration>,
        read_only: bool,
    ) -> Result<Lease, DatabaseError> {
        let permit = tokio::time::timeout(
            self.inner.acquire_timeout,
            Arc::clone(&self.inner.permits).acquire_owned(),
        )
        .await
        .map_err(|_| DatabaseError::Unavailable("timed out acquiring a connection".to_owned()))?
        .map_err(|_| DatabaseError::Unavailable("connection pool is closed".to_owned()))?;
        let inner = Arc::clone(&self.inner);
        let timeout = statement_timeout.unwrap_or(inner.statement_timeout);
        tokio::task::spawn_blocking(move || {
            let conn = inner.checkout()?;
            let start = (|| {
                conn.set_call_timeout(Some(timeout))?;
                if read_only {
                    conn.execute("set transaction read only", &[])?;
                }
                Ok::<(), oracledb::Error>(())
            })();
            match start {
                Ok(()) => Ok(Lease {
                    conn: Some(conn),
                    inner,
                    broken: false,
                    _permit: permit,
                }),
                // The connection is dropped (closed) with the error.
                Err(e) => Err(map_error(&e)),
            }
        })
        .await
        .map_err(join_error)?
    }

    /// Runs `f` on a connection of its own and rolls back afterwards.
    pub(crate) async fn run<T, F>(
        &self,
        statement_timeout: Option<Duration>,
        f: F,
    ) -> Result<T, DatabaseError>
    where
        T: Send + 'static,
        F: FnOnce(&Connection) -> Result<T, DatabaseError> + Send + 'static,
    {
        let lease = self.lease(statement_timeout, false).await?;
        let (lease, result) = lease.run(f).await?;
        lease.finish().await?;
        result
    }
}

impl Inner {
    fn checkout(&self) -> Result<Connection, DatabaseError> {
        loop {
            let next = self
                .idle
                .lock()
                .map_err(|_| DatabaseError::Other("connection pool lock poisoned".to_owned()))?
                .pop();
            match next {
                Some((conn, since)) if since.elapsed() < PING_AFTER_IDLE => return Ok(conn),
                Some((conn, _)) => {
                    if conn.ping().is_ok() {
                        return Ok(conn);
                    }
                    // A dead idle connection: drop it and try the next one.
                }
                None => {
                    return oracledb::connect(self.config.clone()).map_err(|e| map_error(&e));
                }
            }
        }
    }

    fn give_back(&self, conn: Connection) {
        if let Ok(mut idle) = self.idle.lock() {
            idle.push((conn, Instant::now()));
        }
    }
}

/// A connection held by one caller.
pub(crate) struct Lease {
    conn: Option<Connection>,
    inner: Arc<Inner>,
    /// Set when the connection failed at the network level or timed out; it is closed instead
    /// of returned to the pool.
    broken: bool,
    _permit: OwnedSemaphorePermit,
}

impl std::fmt::Debug for Lease {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Lease")
            .field("broken", &self.broken)
            .finish_non_exhaustive()
    }
}

impl Lease {
    /// Runs `f` on the blocking pool and hands the lease back with its result.
    pub(crate) async fn run<T, F>(
        mut self,
        f: F,
    ) -> Result<(Self, Result<T, DatabaseError>), DatabaseError>
    where
        T: Send + 'static,
        F: FnOnce(&Connection) -> Result<T, DatabaseError> + Send + 'static,
    {
        tokio::task::spawn_blocking(move || {
            let result = match self.conn.as_ref() {
                Some(conn) => f(conn),
                None => Err(DatabaseError::Other(
                    "connection already released".to_owned(),
                )),
            };
            if matches!(
                result,
                Err(DatabaseError::Unavailable(_) | DatabaseError::Timeout)
            ) {
                self.broken = true;
            }
            (self, result)
        })
        .await
        .map_err(join_error)
    }

    /// Ends the transaction and returns the connection to the pool.
    pub(crate) async fn finish(self) -> Result<(), DatabaseError> {
        tokio::task::spawn_blocking(move || self.release())
            .await
            .map_err(join_error)?
    }

    /// Ends the transaction without waiting, for `Drop`.
    pub(crate) fn finish_in_background(self) {
        match tokio::runtime::Handle::try_current() {
            Ok(handle) => {
                handle.spawn_blocking(move || {
                    if let Err(e) = self.release() {
                        tracing::debug!(error = %e, "ending an Oracle transaction failed");
                    }
                });
            }
            Err(_) => drop(self),
        }
    }

    fn release(mut self) -> Result<(), DatabaseError> {
        let Some(conn) = self.conn.take() else {
            return Ok(());
        };
        let ended = conn
            .rollback()
            .and_then(|()| conn.set_call_timeout(Some(self.inner.statement_timeout)));
        match ended {
            Ok(()) if !self.broken => {
                self.inner.give_back(conn);
                Ok(())
            }
            Ok(()) => Ok(()),
            Err(e) => Err(map_error(&e)),
        }
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        if let Some(conn) = self.conn.take() {
            // Reached only when `release` was never called (a panic, a cancelled task):
            // closing the connection ends its transaction.
            drop(conn);
        }
    }
}

fn join_error(e: tokio::task::JoinError) -> DatabaseError {
    DatabaseError::Other(format!("database task failed: {e}"))
}
