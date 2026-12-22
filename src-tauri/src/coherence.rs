//! Desktop external-commit monitor (`PRAGMA data_version`) and refresh event.
//!
//! The app shares one SQLite library with `omera-cli` (and any other
//! process). The monitor keeps one dedicated long-lived read-only connection
//! and checks on window focus plus a short idle timer. When an external
//! commit is observed it emits `library-external-changed`, which the UI uses
//! to refresh counts, organization metadata and the gallery without a restart.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use omera_storage::coherence::{DataVersionMonitor, MonitorCheck};
use serde::Serialize;
use tauri::{AppHandle, Emitter};

/// Idle check interval. The RFC starts from about 3 seconds; tests confirm the
/// observable refresh latency bound.
pub const IDLE_INTERVAL: Duration = Duration::from_secs(3);

/// Event emitted when the monitor sees an external commit or reconnects.
pub const EXTERNAL_CHANGED_EVENT: &str = "library-external-changed";

#[derive(Debug, Clone, Serialize)]
pub struct ExternalChangeEvent {
    pub source: &'static str,
    pub current: i64,
    pub previous: Option<i64>,
    pub reconnected: bool,
}

/// Shared monitor handle kept in `AppState`.
pub struct CoherenceMonitor {
    inner: Mutex<Inner>,
    wake: Arc<AtomicBool>,
    path: PathBuf,
}

struct Inner {
    monitor: Option<DataVersionMonitor>,
    last_error: Option<String>,
}

impl CoherenceMonitor {
    pub fn start(app: AppHandle, db_path: PathBuf) -> Arc<Self> {
        let monitor = match DataVersionMonitor::open(&db_path) {
            Ok(monitor) => Some(monitor),
            Err(error) => {
                eprintln!(
                    "coherence monitor could not open {}: {error}",
                    db_path.display()
                );
                None
            }
        };
        let handle = Arc::new(Self {
            inner: Mutex::new(Inner {
                monitor,
                last_error: None,
            }),
            wake: Arc::new(AtomicBool::new(false)),
            path: db_path,
        });
        let worker = Arc::clone(&handle);
        if let Err(error) = std::thread::Builder::new()
            .name("omera-coherence-monitor".to_string())
            .spawn(move || worker.run(app))
        {
            eprintln!("coherence monitor worker could not start: {error}");
        }
        handle
    }

    /// Request an immediate check (window focus).
    pub fn check_now(&self) {
        self.wake.store(true, Ordering::SeqCst);
    }

    /// Reconnect and reset the baseline (library switch / restore / replace).
    pub fn reset(&self) {
        if let Ok(mut inner) = self.inner.lock() {
            if let Some(monitor) = inner.monitor.as_mut() {
                match monitor.reconnect() {
                    Ok(_) => inner.last_error = None,
                    Err(error) => inner.last_error = Some(error.to_string()),
                }
            } else if let Ok(opened) = DataVersionMonitor::open(&self.path) {
                inner.monitor = Some(opened);
                inner.last_error = None;
            }
        }
        self.wake.store(true, Ordering::SeqCst);
    }

    /// Last baseline seen on the live monitor connection.
    pub fn baseline(&self) -> Option<i64> {
        self.inner
            .lock()
            .ok()
            .and_then(|inner| inner.monitor.as_ref().map(|monitor| monitor.baseline()))
    }

    /// Last monitor error, if any.
    pub fn last_error(&self) -> Option<String> {
        self.inner
            .lock()
            .ok()
            .and_then(|inner| inner.last_error.clone())
    }

    /// Run one check against the live monitor (used by IPC diagnostics/tests).
    pub fn check(&self) -> Result<MonitorCheck, String> {
        let mut inner = self
            .inner
            .lock()
            .map_err(|_| "coherence monitor lock poisoned".to_string())?;
        if inner.monitor.is_none() {
            inner.monitor =
                Some(DataVersionMonitor::open(&self.path).map_err(|error| error.to_string())?);
        }
        let Some(monitor) = inner.monitor.as_mut() else {
            return Err("coherence monitor is unavailable".to_string());
        };
        let check = monitor.check().map_err(|error| error.to_string())?;
        inner.last_error = None;
        Ok(check)
    }

    fn run(self: Arc<Self>, app: AppHandle) {
        loop {
            // Sleep in short slices so a focus-triggered check runs promptly,
            // while the idle check keeps the ~3 s cadence.
            let mut waited = Duration::ZERO;
            while waited < IDLE_INTERVAL {
                std::thread::sleep(Duration::from_millis(100));
                waited += Duration::from_millis(100);
                if self.wake.swap(false, Ordering::SeqCst) {
                    break;
                }
            }
            match self.check() {
                Ok(check) if check.changed => {
                    let _ = app.emit(
                        EXTERNAL_CHANGED_EVENT,
                        ExternalChangeEvent {
                            source: "desktop-monitor",
                            current: check.current,
                            previous: check.previous,
                            reconnected: check.reconnected,
                        },
                    );
                }
                Ok(_) => {}
                Err(error) => {
                    if let Ok(mut inner) = self.inner.lock() {
                        inner.last_error = Some(error);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn monitor_check_reports_three_distinct_increasing_external_commits() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("omera.db");
        let _app = omera_storage::Database::connect(&path).unwrap();
        let monitor = CoherenceMonitor {
            inner: Mutex::new(Inner {
                monitor: Some(DataVersionMonitor::open(&path).unwrap()),
                last_error: None,
            }),
            wake: Arc::new(AtomicBool::new(false)),
            path: path.clone(),
        };
        let external = omera_storage::rusqlite::Connection::open(&path).unwrap();
        let mut seen = Vec::new();
        for index in 0..3 {
            external
                .execute(
                    "INSERT INTO tags(name) VALUES (?1)",
                    [format!("tag-{index}")],
                )
                .unwrap();
            let check = monitor.check().unwrap();
            assert!(check.changed);
            seen.push(check.current);
        }
        assert!(seen[1] > seen[0] && seen[2] > seen[1], "{seen:?}");
        assert!(!monitor.check().unwrap().changed);
    }

    #[test]
    fn external_change_event_serializes_monitor_payload() {
        let event = ExternalChangeEvent {
            source: "desktop-monitor",
            current: 7,
            previous: Some(6),
            reconnected: false,
        };
        let value = serde_json::to_value(&event).unwrap();
        assert_eq!(value["source"], "desktop-monitor");
        assert_eq!(value["current"], 7);
        assert_eq!(value["previous"], 6);
        assert_eq!(value["reconnected"], false);
    }

    #[test]
    fn reset_reconnects_and_requests_refresh() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("omera.db");
        let _app = omera_storage::Database::connect(&path).unwrap();
        let monitor = CoherenceMonitor {
            inner: Mutex::new(Inner {
                monitor: Some(DataVersionMonitor::open(&path).unwrap()),
                last_error: None,
            }),
            wake: Arc::new(AtomicBool::new(false)),
            path: path.clone(),
        };
        monitor.reset();
        let check = monitor.check().unwrap();
        // `reset` already reconnected and emitted the forced full refresh;
        // the next check sees a quiet baseline on the new connection.
        assert!(!check.reconnected);
        assert!(!check.changed);
        assert_eq!(monitor.last_error(), None);
    }
}
