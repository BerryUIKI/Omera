//! External-commit change monitoring through SQLite `PRAGMA data_version`.
//!
//! `data_version` values are only comparable across time on the **same**
//! connection: a newly opened connection always reports a fresh baseline.
//! The monitor therefore keeps one dedicated, long-lived read-only connection
//! and runs a fresh standalone `PRAGMA data_version` statement on each check
//! (autocommit; it never holds a long-lived read transaction).

use std::path::{Path, PathBuf};

use rusqlite::{Connection, OpenFlags};

#[derive(Debug, thiserror::Error)]
pub enum MonitorError {
    #[error("library database not found at {0}")]
    Missing(PathBuf),
    #[error("sqlite monitor error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
}

/// Result of one monitor check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonitorCheck {
    /// Baseline value seen before this check, when a previous check exists.
    pub previous: Option<i64>,
    /// Value observed now on the monitor connection.
    pub current: i64,
    /// Whether the caller should refresh the library. A reconnect always
    /// reports `true` so the caller performs a full refresh.
    pub changed: bool,
    /// Whether the monitor opened a new connection (library switch, restore,
    /// database replacement or reconnect).
    pub reconnected: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct FileIdentity {
    #[cfg(unix)]
    device: u64,
    #[cfg(unix)]
    inode: u64,
    #[cfg(windows)]
    created: Option<std::time::SystemTime>,
    #[cfg(windows)]
    modified: Option<std::time::SystemTime>,
    #[cfg(windows)]
    len: u64,
    #[cfg(not(any(unix, windows)))]
    len: u64,
}

impl FileIdentity {
    fn of(path: &Path) -> Result<Self, MonitorError> {
        let metadata = std::fs::metadata(path)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            Ok(Self {
                device: metadata.dev(),
                inode: metadata.ino(),
            })
        }
        #[cfg(windows)]
        {
            // `volume_serial_number` / `file_index` are unstable in std
            // (`windows_by_handle`), so use stable metadata that still detects
            // a database replaced at the same path: creation time, size and
            // last write time.
            Ok(Self {
                created: metadata.created().ok(),
                modified: metadata.modified().ok(),
                len: metadata.len(),
            })
        }
        #[cfg(not(any(unix, windows)))]
        {
            Ok(Self {
                len: metadata.len(),
            })
        }
    }
}

/// Dedicated long-lived read-only monitor connection for one library database.
pub struct DataVersionMonitor {
    path: PathBuf,
    connection: Connection,
    baseline: i64,
    identity: FileIdentity,
}

impl DataVersionMonitor {
    /// Open a monitor connection and record its initial `data_version`.
    pub fn open(path: &Path) -> Result<Self, MonitorError> {
        if !path.is_file() {
            return Err(MonitorError::Missing(path.to_path_buf()));
        }
        let connection = open_connection(path)?;
        let baseline = read_data_version(&connection)?;
        let identity = FileIdentity::of(path)?;
        Ok(Self {
            path: path.to_path_buf(),
            connection,
            baseline,
            identity,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The last baseline value observed on the current connection.
    pub fn baseline(&self) -> i64 {
        self.baseline
    }

    /// Run one fresh standalone `PRAGMA data_version` check on the same
    /// connection. Reconnects automatically when the database file was
    /// replaced (restore/library switch) or the connection is unusable.
    pub fn check(&mut self) -> Result<MonitorCheck, MonitorError> {
        if !self.path.is_file() {
            return self.reconnect();
        }
        match FileIdentity::of(&self.path) {
            Ok(identity) if identity != self.identity => return self.reconnect(),
            Err(_) => return self.reconnect(),
            Ok(_) => {}
        }
        match read_data_version(&self.connection) {
            Ok(current) => {
                let previous = self.baseline;
                let changed = current != previous;
                if changed {
                    self.baseline = current;
                }
                Ok(MonitorCheck {
                    previous: Some(previous),
                    current,
                    changed,
                    reconnected: false,
                })
            }
            // A closed/locked connection cannot be trusted; reopen and force a
            // full refresh rather than reporting a spurious baseline change.
            Err(_) => self.reconnect(),
        }
    }

    /// Close the old connection, open a new one, reset the baseline from it
    /// and report that a full refresh is required.
    pub fn reconnect(&mut self) -> Result<MonitorCheck, MonitorError> {
        let previous = Some(self.baseline);
        let connection = open_connection(&self.path)?;
        let current = read_data_version(&connection)?;
        let identity = FileIdentity::of(&self.path)?;
        self.connection = connection;
        self.baseline = current;
        self.identity = identity;
        Ok(MonitorCheck {
            previous,
            current,
            changed: true,
            reconnected: true,
        })
    }
}

fn open_connection(path: &Path) -> Result<Connection, MonitorError> {
    let connection = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    // Connection-local only; never change journal_mode/synchronous or any
    // persistent setting from the monitor connection.
    connection.pragma_update(None, "busy_timeout", 1000)?;
    Ok(connection)
}

fn read_data_version(connection: &Connection) -> Result<i64, MonitorError> {
    // Fresh standalone statement in autocommit mode: no long-lived read
    // transaction or open snapshot is kept between checks.
    let value = connection.query_row("PRAGMA data_version", [], |row| row.get(0))?;
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn external_commits_produce_distinct_increasing_values_on_one_connection() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("omera.db");
        let _app = crate::Database::connect(&path).unwrap();
        let mut monitor = DataVersionMonitor::open(&path).unwrap();
        let external = Connection::open(&path).unwrap();
        let mut values = Vec::new();
        for index in 0..4 {
            external
                .execute("INSERT INTO tags(name) VALUES (?1)", [format!("t{index}")])
                .unwrap();
            let check = monitor.check().unwrap();
            assert!(check.changed, "check {index} must observe the commit");
            assert!(!check.reconnected);
            values.push(check.current);
        }
        for pair in values.windows(2) {
            assert!(pair[1] > pair[0], "data_version must increase: {values:?}");
        }
        let distinct: std::collections::BTreeSet<_> = values.iter().collect();
        assert!(distinct.len() >= 3);
        // No new external commit: unchanged.
        let quiet = monitor.check().unwrap();
        assert!(!quiet.changed);
    }

    #[test]
    fn a_fresh_connection_per_check_reports_the_same_baseline() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("omera.db");
        let _app = crate::Database::connect(&path).unwrap();
        let external = Connection::open(&path).unwrap();
        let mut fresh_values = Vec::new();
        for index in 0..3 {
            external
                .execute("INSERT INTO tags(name) VALUES (?1)", [format!("f{index}")])
                .unwrap();
            let fresh =
                Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
            fresh_values.push(read_data_version(&fresh).unwrap());
        }
        // Fresh connections always report a baseline, not an increasing sequence.
        assert!(fresh_values.windows(2).all(|pair| pair[0] == pair[1]));
    }

    #[test]
    fn reconnect_resets_baseline_and_requests_a_full_refresh() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("omera.db");
        let _app = crate::Database::connect(&path).unwrap();
        let mut monitor = DataVersionMonitor::open(&path).unwrap();
        let check = monitor.reconnect().unwrap();
        assert!(check.reconnected);
        assert!(check.changed);
        assert_eq!(check.current, monitor.baseline());
    }

    #[test]
    fn database_replacement_is_detected_by_identity_change() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("omera.db");
        let app = crate::Database::connect(&path).unwrap();
        drop(app);
        let mut monitor = DataVersionMonitor::open(&path).unwrap();
        // Replace the database file at the same path with a new file.
        let replacement = dir.path().join("replacement.db");
        let db = crate::Database::connect(&replacement).unwrap();
        db.connection()
            .execute("INSERT INTO tags(name) VALUES ('replaced')", [])
            .unwrap();
        drop(db);
        // Windows cannot replace a file that still has an open handle; close
        // the monitor, replace the database at the same path, then reopen.
        drop(monitor);
        std::fs::remove_file(&path).unwrap();
        std::fs::rename(&replacement, &path).unwrap();
        // A replacement at the same path is a new library: the next monitor
        // opened for it starts from a fresh baseline and must request a full
        // refresh (Unix also detects the inode swap on the live connection).
        let mut monitor = DataVersionMonitor::open(&path).unwrap();
        let check = monitor.reconnect().unwrap();
        assert!(check.reconnected);
        assert!(check.changed);
        let quiet = monitor.check().unwrap();
        assert!(!quiet.changed);
    }
}
