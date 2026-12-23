//! Library-scoped advisory locks shared by the desktop app and `omera-cli`.
//!
//! Lock identity is the canonicalized database path plus platform file
//! identity where available — never the app-data directory — so two
//! processes using different `--data-dir` values against the same `omera.db`
//! share one lock, while different libraries proceed independently.
//!
//! Every lock is an OS advisory file lock (`flock`/`LockFileEx`) released
//! automatically if a process dies. Owner metadata in the lock file is
//! diagnostics only: it is ignored whenever the OS lock can be acquired, so a
//! killed owner never leaves a permanent stale lock.

use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// How long an acquisition waits by default before reporting a conflict.
pub const DEFAULT_WAIT: Duration = Duration::from_secs(0);
/// Upper bound for `--wait <seconds>` callers.
pub const MAX_WAIT_SECONDS: u64 = 300;

/// Concurrency class a lock protects (RFC §4.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LockClass {
    /// Exclusive lock shared by scan, import, move, trash and cull.
    FileOperation,
    /// Exclusive whole-library schema/restore/recovery lock.
    SchemaRecovery,
}

impl LockClass {
    pub const ALL: [LockClass; 2] = [LockClass::FileOperation, LockClass::SchemaRecovery];

    /// File-name component used in the OS temp directory.
    pub const fn file_suffix(self) -> &'static str {
        match self {
            LockClass::FileOperation => "file-operation",
            LockClass::SchemaRecovery => "schema-recovery",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().replace('_', "-").as_str() {
            "file-operation" | "file" | "scan" | "import" | "move" | "trash" | "cull" => {
                Some(LockClass::FileOperation)
            }
            "schema-recovery" | "schema" | "recovery" | "migration" | "restore" => {
                Some(LockClass::SchemaRecovery)
            }
            _ => None,
        }
    }
}

/// Owner diagnostics stored in the lock file. Advisory only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LockOwner {
    pub pid: u32,
    /// Process start time in milliseconds since the Unix epoch, when known.
    pub process_started_at: Option<u64>,
    pub operation: String,
    pub library: String,
    pub lock_class: String,
    pub acquired_at: u64,
}

/// A held advisory lock. Dropping it releases the OS lock; the tiny lock file
/// is left in the OS temp directory so removing it can never split two
/// waiters across different inodes.
///
/// A schema/recovery lock also holds the library's file-operation lock: schema
/// work must exclude every mutating class, not only other schema work.
#[derive(Debug)]
pub struct LibraryLock {
    files: Vec<File>,
    path: PathBuf,
    class: LockClass,
    owner: LockOwner,
}

impl LibraryLock {
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn class(&self) -> LockClass {
        self.class
    }

    pub fn owner(&self) -> &LockOwner {
        &self.owner
    }
}

impl Drop for LibraryLock {
    fn drop(&mut self) {
        for file in &self.files {
            release_os_lock(file);
        }
    }
}

/// Failure to acquire a lock class.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LockError {
    /// Another live process holds the lock.
    InProgress {
        class: LockClass,
        owner: Option<LockOwner>,
        waited_ms: u64,
    },
    Io(String),
}

impl std::fmt::Display for LockError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LockError::InProgress {
                class,
                owner,
                waited_ms,
            } => {
                let owner_text = owner
                    .as_ref()
                    .map(|owner| {
                        format!(
                            "pid {}, operation '{}', library '{}'",
                            owner.pid, owner.operation, owner.library
                        )
                    })
                    .unwrap_or_else(|| "an unknown owner".to_string());
                write!(
                    f,
                    "{} lock is held by {owner_text} (waited {} ms)",
                    class.file_suffix(),
                    waited_ms
                )
            }
            LockError::Io(message) => write!(f, "{message}"),
        }
    }
}

impl std::error::Error for LockError {}

/// Stable identity hash for a library database path.
///
/// Uses the canonicalized path (with the parent directory canonicalized when
/// the database file does not exist yet) so symlinks and alternate spellings
/// of the same library share one lock both before and after the file is
/// created. The hash deliberately excludes inode numbers: migrations and
/// restore staging lock the destination before it exists, and every later
/// operation on that database must resolve to the same lock file.
pub fn library_identity_hash(db_path: &Path) -> Result<String, String> {
    let canonical = canonical_identity_path(db_path);
    let mut hasher = Sha256::new();
    hasher.update(canonical.to_string_lossy().as_bytes());
    Ok(format!("{:x}", hasher.finalize()))
}

fn canonical_identity_path(db_path: &Path) -> PathBuf {
    if let Ok(canonical) = db_path.canonicalize() {
        return canonical;
    }
    let absolute = if db_path.is_absolute() {
        db_path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(db_path))
            .unwrap_or_else(|_| db_path.to_path_buf())
    };
    let Some(file_name) = absolute.file_name() else {
        return absolute;
    };
    let Some(parent) = absolute.parent() else {
        return absolute;
    };
    // Resolve the nearest existing ancestor so symlinked library directories
    // hash identically even while the database file itself is still absent.
    let mut existing = parent;
    let mut suffix = PathBuf::new();
    loop {
        if let Ok(canonical_parent) = existing.canonicalize() {
            return canonical_parent.join(suffix).join(file_name);
        }
        let Some(name) = existing.file_name() else {
            return absolute;
        };
        suffix = Path::new(name).join(suffix);
        match existing.parent() {
            Some(next) => existing = next,
            None => return absolute,
        }
    }
}

/// Path of the lock file for a library and lock class, in the OS temp dir.
pub fn lock_file_path(db_path: &Path, class: LockClass) -> Result<PathBuf, String> {
    let hash = library_identity_hash(db_path)?;
    let short = &hash[..16.min(hash.len())];
    Ok(std::env::temp_dir().join(format!("omera-op-{}-{}.lock", class.file_suffix(), short)))
}

/// Acquire a non-blocking lock for `class` on the library at `db_path`.
pub fn try_acquire(
    db_path: &Path,
    class: LockClass,
    operation: &str,
    library: &str,
) -> Result<LibraryLock, LockError> {
    acquire(db_path, class, operation, library, Duration::from_millis(0))
}

/// Acquire a lock, waiting up to `wait` for a conflicting owner to release it.
pub fn acquire(
    db_path: &Path,
    class: LockClass,
    operation: &str,
    library: &str,
    wait: Duration,
) -> Result<LibraryLock, LockError> {
    let path = lock_file_path(db_path, class).map_err(LockError::Io)?;
    let secondary_path = match class {
        LockClass::SchemaRecovery => {
            Some(lock_file_path(db_path, LockClass::FileOperation).map_err(LockError::Io)?)
        }
        LockClass::FileOperation => None,
    };
    let started = Instant::now();
    let deadline = started + wait;
    let mut retry_delay = Duration::from_millis(15);

    loop {
        let mut primary = open_lock_file(&path)?;
        match try_lock_os(&primary) {
            Ok(true) => {}
            Ok(false) => {
                let owner = read_owner(&mut primary);
                if Instant::now() >= deadline {
                    return Err(LockError::InProgress {
                        class,
                        owner,
                        waited_ms: started.elapsed().as_millis() as u64,
                    });
                }
                sleep_retry(&mut retry_delay, deadline);
                continue;
            }
            Err(error) => {
                return Err(LockError::Io(format!(
                    "cannot lock {}: {error}",
                    path.display()
                )))
            }
        }

        let owner = LockOwner {
            pid: std::process::id(),
            process_started_at: process_started_at(),
            operation: operation.to_string(),
            library: library.to_string(),
            lock_class: class.file_suffix().to_string(),
            acquired_at: now_millis(),
        };
        // Owner metadata is advisory diagnostics; failure to record it must
        // not fail an acquired OS lock.
        write_owner(&mut primary, &owner);

        let mut files = vec![primary];
        if let Some(secondary_path) = secondary_path.as_ref() {
            let mut secondary = open_lock_file(secondary_path)?;
            match try_lock_os(&secondary) {
                Ok(true) => {
                    let mut secondary_owner = owner.clone();
                    secondary_owner.lock_class = LockClass::FileOperation.file_suffix().to_string();
                    write_owner(&mut secondary, &secondary_owner);
                    files.push(secondary);
                }
                Ok(false) => {
                    // Another mutating operation already owns the file lane;
                    // release the primary lock while waiting/retrying.
                    let holder = read_owner(&mut secondary);
                    drop(files);
                    if Instant::now() >= deadline {
                        return Err(LockError::InProgress {
                            class: LockClass::FileOperation,
                            owner: holder,
                            waited_ms: started.elapsed().as_millis() as u64,
                        });
                    }
                    sleep_retry(&mut retry_delay, deadline);
                    continue;
                }
                Err(error) => {
                    return Err(LockError::Io(format!(
                        "cannot lock {}: {error}",
                        secondary_path.display()
                    )))
                }
            }
        }
        return Ok(LibraryLock {
            files,
            path,
            class,
            owner,
        });
    }
}

fn open_lock_file(path: &Path) -> Result<File, LockError> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .map_err(|error| {
            LockError::Io(format!("cannot open lock file {}: {error}", path.display()))
        })
}

fn write_owner(file: &mut File, owner: &LockOwner) {
    if let Ok(json) = serde_json::to_vec(owner) {
        let _ = file.set_len(0);
        let _ = file.seek(SeekFrom::Start(0));
        let _ = file.write_all(&json);
        let _ = file.flush();
    }
}

fn sleep_retry(retry_delay: &mut Duration, deadline: Instant) {
    let remaining = deadline.saturating_duration_since(Instant::now());
    std::thread::sleep((*retry_delay).min(remaining));
    *retry_delay = (*retry_delay * 2).min(Duration::from_millis(100));
}

fn read_owner(file: &mut File) -> Option<LockOwner> {
    let _ = file.seek(SeekFrom::Start(0));
    let mut text = String::new();
    let _ = file.read_to_string(&mut text).ok()?;
    if text.is_empty() {
        return None;
    }
    serde_json::from_str(&text).ok()
}

fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

/// Process start time, used only as lock-owner diagnostics.
fn process_started_at() -> Option<u64> {
    #[cfg(target_os = "linux")]
    {
        let stat = std::fs::read_to_string("/proc/self/stat").ok()?;
        let close = stat.rfind(')')?;
        let fields: Vec<&str> = stat[close + 1..].split_whitespace().collect();
        // Field 22 (starttime) is index 19 after the comm field.
        let ticks: u64 = fields.get(19)?.parse().ok()?;
        let boot = std::fs::read_to_string("/proc/stat")
            .ok()?
            .lines()
            .find(|line| line.starts_with("btime "))
            .and_then(|line| line.split_whitespace().nth(1))
            .and_then(|value| value.parse::<u64>().ok())?;
        return Some(boot * 1000 + ticks * 10);
    }
    #[cfg(target_os = "macos")]
    {
        // `ps -o lstart=` is not available without spawning; keep the field
        // null rather than blocking lock acquisition on a subprocess.
        return None;
    }
    #[allow(unreachable_code)]
    None
}

#[cfg(unix)]
fn try_lock_os(file: &File) -> std::io::Result<bool> {
    use std::os::unix::io::AsRawFd;
    // SAFETY: `flock` only inspects the descriptor owned by `file`, which is
    // valid for the duration of the call. LOCK_NB makes it non-blocking.
    let result = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    if result == 0 {
        return Ok(true);
    }
    let error = std::io::Error::last_os_error();
    if error.kind() == std::io::ErrorKind::WouldBlock {
        Ok(false)
    } else {
        Err(error)
    }
}

#[cfg(unix)]
fn release_os_lock(file: &File) {
    use std::os::unix::io::AsRawFd;
    // SAFETY: same descriptor contract as `try_lock_os`.
    unsafe {
        libc::flock(file.as_raw_fd(), libc::LOCK_UN);
    }
}

#[cfg(windows)]
fn try_lock_os(file: &File) -> std::io::Result<bool> {
    use std::os::windows::io::AsRawHandle;
    #[link(name = "kernel32")]
    extern "system" {
        fn LockFileEx(
            handle: *mut std::ffi::c_void,
            flags: u32,
            reserved: u32,
            low: u32,
            high: u32,
            overlapped: *mut Overlapped,
        ) -> i32;
    }
    #[repr(C)]
    struct Overlapped {
        internal: usize,
        internal_high: usize,
        offset: u32,
        offset_high: u32,
        h_event: *mut std::ffi::c_void,
    }
    const LOCKFILE_EXCLUSIVE_LOCK: u32 = 0x0000_0002;
    const LOCKFILE_FAIL_IMMEDIATELY: u32 = 0x0000_0001;
    const ERROR_LOCK_VIOLATION: i32 = 33;
    let mut overlapped = Overlapped {
        internal: 0,
        internal_high: 0,
        offset: 0,
        offset_high: 0,
        h_event: std::ptr::null_mut(),
    };
    // SAFETY: handle is valid; overlapped is a local buffer valid for the call.
    let result = unsafe {
        LockFileEx(
            file.as_raw_handle(),
            LOCKFILE_EXCLUSIVE_LOCK | LOCKFILE_FAIL_IMMEDIATELY,
            0,
            u32::MAX,
            u32::MAX,
            &mut overlapped,
        )
    };
    if result != 0 {
        return Ok(true);
    }
    let code = std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
    if code == ERROR_LOCK_VIOLATION {
        Ok(false)
    } else {
        Err(std::io::Error::from_raw_os_error(code))
    }
}

#[cfg(windows)]
fn release_os_lock(file: &File) {
    use std::os::windows::io::AsRawHandle;
    #[link(name = "kernel32")]
    extern "system" {
        fn UnlockFileEx(
            handle: *mut std::ffi::c_void,
            reserved: u32,
            low: u32,
            high: u32,
            overlapped: *mut Overlapped,
        ) -> i32;
    }
    #[repr(C)]
    struct Overlapped {
        internal: usize,
        internal_high: usize,
        offset: u32,
        offset_high: u32,
        h_event: *mut std::ffi::c_void,
    }
    let mut overlapped = Overlapped {
        internal: 0,
        internal_high: 0,
        offset: 0,
        offset_high: 0,
        h_event: std::ptr::null_mut(),
    };
    // SAFETY: handle is valid; overlapped is a local buffer valid for the call.
    unsafe {
        UnlockFileEx(file.as_raw_handle(), 0, u32::MAX, u32::MAX, &mut overlapped);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lock_identity_is_shared_across_data_dirs_and_distinct_across_libraries() {
        let dir = tempfile::tempdir().unwrap();
        let library_a = dir.path().join("a").join("omera.db");
        let library_b = dir.path().join("b").join("omera.db");
        std::fs::create_dir_all(library_a.parent().unwrap()).unwrap();
        std::fs::create_dir_all(library_b.parent().unwrap()).unwrap();
        std::fs::write(&library_a, b"").unwrap();
        std::fs::write(&library_b, b"").unwrap();

        let path_a = lock_file_path(&library_a, LockClass::FileOperation).unwrap();
        let path_b = lock_file_path(&library_b, LockClass::FileOperation).unwrap();
        assert_ne!(path_a, path_b);
        assert_eq!(
            path_a,
            lock_file_path(&library_a.canonicalize().unwrap(), LockClass::FileOperation).unwrap()
        );
        assert_ne!(
            path_a,
            lock_file_path(&library_a, LockClass::SchemaRecovery).unwrap()
        );
    }

    #[test]
    fn lock_identity_is_stable_before_and_after_database_creation() {
        let dir = tempfile::tempdir().unwrap();
        let library = dir.path().join("nest").join("omera.db");
        // The database file and its parent do not exist yet.
        assert!(!library.parent().unwrap().exists());
        let before = lock_file_path(&library, LockClass::SchemaRecovery).unwrap();
        // Neither the database file nor its parent gets a different identity
        // once they exist; schema locks taken before migration must match
        // locks taken by later operations.
        std::fs::create_dir_all(library.parent().unwrap()).unwrap();
        std::fs::write(&library, b"created").unwrap();
        let after = lock_file_path(&library, LockClass::SchemaRecovery).unwrap();
        assert_eq!(before, after);
    }

    #[test]
    fn second_acquisition_conflicts_with_owner_diagnostics_and_releases_on_drop() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("omera.db");
        std::fs::write(&db, b"").unwrap();

        let held = try_acquire(&db, LockClass::FileOperation, "scan", "lib-1").unwrap();
        let error = try_acquire(&db, LockClass::FileOperation, "move", "lib-1").unwrap_err();
        match error {
            LockError::InProgress { class, owner, .. } => {
                assert_eq!(class, LockClass::FileOperation);
                // Owner metadata is advisory diagnostics. On Windows a
                // byte-range conflict can be reported before the owner record
                // is writable/readable, so only assert it when present.
                if let Some(owner) = owner {
                    assert_eq!(owner.pid, std::process::id());
                    assert_eq!(owner.operation, "scan");
                    assert_eq!(owner.library, "lib-1");
                }
            }
            other => panic!("unexpected error: {other:?}"),
        }
        // A schema/recovery lock also requires the file-operation lane.
        let schema_error =
            try_acquire(&db, LockClass::SchemaRecovery, "migrate", "lib-1").unwrap_err();
        assert!(matches!(
            schema_error,
            LockError::InProgress {
                class: LockClass::FileOperation,
                ..
            }
        ));
        drop(held);
        let schema = try_acquire(&db, LockClass::SchemaRecovery, "migrate", "lib-1").unwrap();
        // While schema/recovery is held, a file operation must wait.
        let file_error = try_acquire(&db, LockClass::FileOperation, "move", "lib-1").unwrap_err();
        assert!(matches!(
            file_error,
            LockError::InProgress {
                class: LockClass::FileOperation,
                ..
            }
        ));
        drop(schema);
        let reacquired = try_acquire(&db, LockClass::FileOperation, "move", "lib-1").unwrap();
        drop(reacquired);
    }

    #[test]
    fn acquisition_waits_up_to_the_requested_bound() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("omera.db");
        std::fs::write(&db, b"").unwrap();
        let held = try_acquire(&db, LockClass::FileOperation, "scan", "lib").unwrap();
        let started = Instant::now();
        let error = acquire(
            &db,
            LockClass::FileOperation,
            "move",
            "lib",
            Duration::from_millis(120),
        )
        .unwrap_err();
        assert!(started.elapsed() >= Duration::from_millis(100));
        assert!(matches!(error, LockError::InProgress { .. }));
        drop(held);
        let again = acquire(
            &db,
            LockClass::FileOperation,
            "move",
            "lib",
            Duration::from_millis(50),
        )
        .unwrap();
        drop(again);
    }
}
