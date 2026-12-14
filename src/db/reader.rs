//! Bounded read-only `SQLite` connection pool executed on Tokio blocking threads.

use crate::db::schema::apply_connection_pragmas;
use crate::error::RtkkError;
use rusqlite::{Connection, OpenFlags};
use std::path::Path;
use std::sync::{Arc, Mutex};
use tokio::sync::Semaphore;

const DEFAULT_READER_POOL_SIZE: usize = 4;

/// Bounded pool of read-only `SQLite` connections (`SQLITE_OPEN_READ_ONLY` + `query_only = ON`).
#[derive(Clone)]
pub struct DbReaderPool {
    conns: Arc<Mutex<Vec<Connection>>>,
    permits: Arc<Semaphore>,
}

impl std::fmt::Debug for DbReaderPool {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DbReaderPool").finish_non_exhaustive()
    }
}

impl DbReaderPool {
    /// Opens a read-only pool of connections to `db_path`.
    ///
    /// # Errors
    ///
    /// Returns [`RtkkError::Storage`] if opening or configuring any connection fails.
    pub fn open(db_path: &Path) -> Result<Self, RtkkError> {
        Self::open_with_size(db_path, DEFAULT_READER_POOL_SIZE)
    }

    /// Opens a read-only pool with an explicit connection count (clamped to at least `1`).
    ///
    /// # Errors
    ///
    /// Returns [`RtkkError::Storage`] if opening or configuring any connection fails.
    pub fn open_with_size(db_path: &Path, size: usize) -> Result<Self, RtkkError> {
        let pool_size = size.max(1);
        let mut conns = Vec::with_capacity(pool_size);
        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        for _ in 0..pool_size {
            let conn = Connection::open_with_flags(db_path, flags).map_err(|e| {
                RtkkError::Storage(format!(
                    "failed to open read-only SQLite connection {}: {e}",
                    db_path.display()
                ))
            })?;
            apply_connection_pragmas(&conn, true)?;
            conns.push(conn);
        }
        Ok(Self {
            conns: Arc::new(Mutex::new(conns)),
            permits: Arc::new(Semaphore::new(pool_size)),
        })
    }

    /// Executes a read-only query closure on Tokio's blocking pool without blocking async workers.
    ///
    /// # Errors
    ///
    /// Returns [`RtkkError::Storage`] if acquiring a pool slot, joining the blocking task,
    /// or executing the query closure fails.
    pub async fn execute<T, F>(&self, query: F) -> Result<T, RtkkError>
    where
        T: Send + 'static,
        F: FnOnce(&Connection) -> Result<T, RtkkError> + Send + 'static,
    {
        let permit = self
            .permits
            .clone()
            .acquire_owned()
            .await
            .map_err(|e| RtkkError::Storage(format!("reader pool closed: {e}")))?;
        let conns = Arc::clone(&self.conns);

        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let conn = {
                let mut guard = conns
                    .lock()
                    .map_err(|_| RtkkError::Storage("reader pool mutex poisoned".to_owned()))?;
                guard.pop().ok_or_else(|| {
                    RtkkError::Storage("reader pool exhausted unexpectedly".to_owned())
                })?
            };

            let result = query(&conn);

            if let Ok(mut guard) = conns.lock() {
                guard.push(conn);
            }
            result
        })
        .await
        .map_err(|e| RtkkError::Storage(format!("reader task join failed: {e}")))?
    }
}
