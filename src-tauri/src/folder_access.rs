//! Persistent access to user-selected folder roots.
//!
//! On macOS the desktop app is sandboxed. A folder chosen through a native
//! `NSOpenPanel` is only readable while that security-scoped access is active,
//! and the grant is not restored automatically after a relaunch. This module
//! stores a security-scoped bookmark per registered folder root and restores
//! (or re-requests) access when the folder is registered or the app starts.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};

/// State of a registered folder root's sandbox access grant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FolderAccessState {
    /// The grant was restored or created and the root can be read.
    Authorized,
    /// The folder is reachable without a persisted grant (non-sandboxed or
    /// standard filesystem permissions).
    NotRequired,
    /// The persisted grant could not be restored; the user must reauthorize.
    NeedsReauthorization,
    /// The folder path itself is missing (for example an unmounted volume).
    Unavailable,
}

/// Access status of one folder root.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FolderAccessStatus {
    pub folder_id: i64,
    pub path: String,
    pub state: FolderAccessState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// Result of asking the user to reauthorize an existing folder root.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FolderReauthorization {
    pub folder_id: i64,
    pub path: String,
    pub authorized: bool,
    pub canceled: bool,
    pub state: FolderAccessState,
}

/// Bookmark store persisted as JSON in the app-data directory.
#[derive(Debug, Default, Serialize, Deserialize)]
struct BookmarkStore {
    version: u8,
    bookmarks: HashMap<String, String>,
}

const BOOKMARK_FILE: &str = "folder-access-bookmarks.json";
const BOOKMARK_VERSION: u8 = 1;

/// Path of the persisted bookmark store for a data directory.
pub fn bookmark_store_path(data_dir: &Path) -> PathBuf {
    data_dir.join(BOOKMARK_FILE)
}

fn load_store(data_dir: &Path) -> BookmarkStore {
    let path = bookmark_store_path(data_dir);
    let Ok(bytes) = std::fs::read(&path) else {
        return BookmarkStore {
            version: BOOKMARK_VERSION,
            bookmarks: HashMap::new(),
        };
    };
    let mut store: BookmarkStore = serde_json::from_slice(&bytes).unwrap_or_default();
    if store.version != BOOKMARK_VERSION {
        store = BookmarkStore {
            version: BOOKMARK_VERSION,
            bookmarks: HashMap::new(),
        };
    }
    store
}

fn save_store(data_dir: &Path, store: &BookmarkStore) -> Result<(), String> {
    std::fs::create_dir_all(data_dir).map_err(|error| error.to_string())?;
    let bytes = serde_json::to_vec_pretty(store).map_err(|error| error.to_string())?;
    let path = bookmark_store_path(data_dir);
    let parent = path.parent().unwrap_or(data_dir);
    let mut temporary =
        tempfile::NamedTempFile::new_in(parent).map_err(|error| error.to_string())?;
    std::io::Write::write_all(temporary.as_file_mut(), &bytes)
        .map_err(|error| error.to_string())?;
    temporary
        .as_file()
        .sync_all()
        .map_err(|error| error.to_string())?;
    temporary
        .persist(&path)
        .map_err(|error| error.to_string())?;
    Ok(())
}

fn store_key(path: &Path) -> String {
    path.to_string_lossy().to_string()
}

/// Active security-scoped resources keyed by folder path, plus the persisted
/// bookmark bytes, so the process can tell whether access is currently held.
struct AccessRegistry {
    active: HashMap<String, ActiveAccess>,
    /// Folder paths whose persisted grant failed on startup; the UI offers a
    /// reauthorization prompt until access is restored.
    needs_reauth: HashMap<String, String>,
}

struct ActiveAccess {
    #[cfg(target_os = "macos")]
    url: objc2::rc::Retained<objc2_foundation::NSURL>,
}

fn registry() -> &'static Mutex<AccessRegistry> {
    static REGISTRY: OnceLock<Mutex<AccessRegistry>> = OnceLock::new();
    REGISTRY.get_or_init(|| {
        Mutex::new(AccessRegistry {
            active: HashMap::new(),
            needs_reauth: HashMap::new(),
        })
    })
}

fn lock_registry() -> std::sync::MutexGuard<'static, AccessRegistry> {
    registry()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Record a persisted bookmark for `path` created from the user's folder
/// selection. On macOS this stores security-scoped bookmark bytes; elsewhere
/// it is a no-op that records nothing.
pub fn persist_bookmark_from_selected_path(data_dir: &Path, path: &Path) -> Result<bool, String> {
    #[cfg(target_os = "macos")]
    {
        let bytes = macos::create_security_scoped_bookmark(path)?;
        let encoded = base64_encode(&bytes);
        let mut store = load_store(data_dir);
        store.version = BOOKMARK_VERSION;
        store.bookmarks.insert(store_key(path), encoded);
        save_store(data_dir, &store)?;
        Ok(true)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (data_dir, path);
        Ok(false)
    }
}

/// Drop any persisted bookmark for a removed folder root.
pub fn remove_bookmark(data_dir: &Path, path: &Path) {
    let mut store = load_store(data_dir);
    if store.bookmarks.remove(&store_key(path)).is_some() {
        let _ = save_store(data_dir, &store);
    }
    let mut state = lock_registry();
    if let Some(active) = state.active.remove(&store_key(path)) {
        #[cfg(target_os = "macos")]
        macos::stop_access(&active.url);
        #[cfg(not(target_os = "macos"))]
        let _ = active;
    }
    state.needs_reauth.remove(&store_key(path));
}

/// Restore persisted access for a folder root. Returns the resulting access
/// state; when a stored bookmark fails to resolve, the root is marked as
/// needing reauthorization instead of failing startup.
pub fn restore_folder_access(data_dir: &Path, path: &Path) -> FolderAccessStatus {
    let key = store_key(path);
    if !Path::new(&key).exists() {
        // A mounted network share can disappear after a relaunch; still try
        // to resolve its bookmark, because resolving may trigger automount.
        #[cfg(target_os = "macos")]
        {
            let store = load_store(data_dir);
            if let Some(encoded) = store.bookmarks.get(&key) {
                if let Some(bytes) = base64_decode(encoded) {
                    if let Ok(Some((url, _))) = macos::resolve_and_start(&bytes) {
                        let mut state = lock_registry();
                        state.active.insert(key.clone(), ActiveAccess { url });
                        state.needs_reauth.remove(&key);
                        drop(state);
                        return FolderAccessStatus {
                            folder_id: 0,
                            path: key,
                            state: FolderAccessState::Authorized,
                            detail: None,
                        };
                    }
                }
            }
        }
        return FolderAccessStatus {
            folder_id: 0,
            path: key,
            state: FolderAccessState::Unavailable,
            detail: Some("folder path is not available (volume may be unmounted)".into()),
        };
    }
    let store = load_store(data_dir);
    let Some(encoded) = store.bookmarks.get(&key) else {
        // No persisted grant. On a sandboxed macOS app a folder outside the
        // container still needs user reauthorization after relaunch; probe it
        // to distinguish a working path from a denied one.
        return probe_without_bookmark(key);
    };
    #[cfg(target_os = "macos")]
    {
        let bytes = match base64_decode(encoded) {
            Some(bytes) => bytes,
            None => {
                lock_registry()
                    .needs_reauth
                    .insert(key.clone(), "stored bookmark is invalid".into());
                return FolderAccessStatus {
                    folder_id: 0,
                    path: key,
                    state: FolderAccessState::NeedsReauthorization,
                    detail: Some("stored bookmark is invalid".into()),
                };
            }
        };
        match macos::resolve_and_start(&bytes) {
            Ok(Some((url, stale))) => {
                let mut state = lock_registry();
                state.active.insert(key.clone(), ActiveAccess { url });
                state.needs_reauth.remove(&key);
                drop(state);
                if stale {
                    // Refresh the stale bookmark so future launches do not
                    // keep resolving an obsolete reference, but only while
                    // the old resource is still active.
                    if let Err(error) = persist_bookmark_from_selected_path(data_dir, path) {
                        eprintln!(
                            "could not refresh stale bookmark for {}: {error}",
                            path.display()
                        );
                    }
                }
                FolderAccessStatus {
                    folder_id: 0,
                    path: key,
                    state: FolderAccessState::Authorized,
                    detail: None,
                }
            }
            Ok(None) => {
                lock_registry()
                    .needs_reauth
                    .insert(key.clone(), "sandbox access grant has expired".into());
                FolderAccessStatus {
                    folder_id: 0,
                    path: key,
                    state: FolderAccessState::NeedsReauthorization,
                    detail: Some("sandbox access grant has expired".into()),
                }
            }
            Err(error) => {
                lock_registry()
                    .needs_reauth
                    .insert(key.clone(), error.clone());
                FolderAccessStatus {
                    folder_id: 0,
                    path: key,
                    state: FolderAccessState::NeedsReauthorization,
                    detail: Some(error),
                }
            }
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = encoded;
        FolderAccessStatus {
            folder_id: 0,
            path: key,
            state: FolderAccessState::NotRequired,
            detail: None,
        }
    }
}

fn probe_without_bookmark(path: String) -> FolderAccessStatus {
    match std::fs::read_dir(&path) {
        Ok(_) => {
            lock_registry().needs_reauth.remove(&path);
            FolderAccessStatus {
                folder_id: 0,
                path,
                state: FolderAccessState::NotRequired,
                detail: None,
            }
        }
        Err(error)
            if error.kind() == std::io::ErrorKind::PermissionDenied
                || error.raw_os_error() == Some(1) =>
        {
            let detail = format!("folder is not accessible: {error}");
            lock_registry()
                .needs_reauth
                .insert(path.clone(), detail.clone());
            FolderAccessStatus {
                folder_id: 0,
                path,
                state: FolderAccessState::NeedsReauthorization,
                detail: Some(detail),
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => FolderAccessStatus {
            folder_id: 0,
            path,
            state: FolderAccessState::Unavailable,
            detail: Some(format!("folder path is not available: {error}")),
        },
        Err(error) => {
            // Other I/O errors (for example a disconnected SMB share) are
            // reported as unavailable rather than as a permission problem.
            FolderAccessStatus {
                folder_id: 0,
                path,
                state: FolderAccessState::Unavailable,
                detail: Some(format!("folder cannot be read: {error}")),
            }
        }
    }
}

/// Current access status for a folder root without modifying the grant.
pub fn folder_access_status(data_dir: &Path, path: &Path) -> FolderAccessStatus {
    let key = store_key(path);
    let state = lock_registry();
    let known = if let Some(detail) = state.needs_reauth.get(&key) {
        Some(FolderAccessStatus {
            folder_id: 0,
            path: key.clone(),
            state: FolderAccessState::NeedsReauthorization,
            detail: Some(detail.clone()),
        })
    } else if state.active.contains_key(&key) {
        Some(FolderAccessStatus {
            folder_id: 0,
            path: key.clone(),
            state: FolderAccessState::Authorized,
            detail: None,
        })
    } else {
        None
    };
    drop(state);
    if let Some(status) = known {
        return status;
    }
    if !Path::new(&key).exists() {
        return FolderAccessStatus {
            folder_id: 0,
            path: key,
            state: FolderAccessState::Unavailable,
            detail: Some("folder path is not available (volume may be unmounted)".into()),
        };
    }
    let _ = data_dir;
    probe_without_bookmark(key)
}

/// Ask the native folder picker for an existing root and persist a fresh
/// security-scoped bookmark without registering a duplicate folder. The
/// picker must run on the main thread.
pub fn reauthorize_folder<F>(
    data_dir: &Path,
    expected_path: &Path,
    pick_directory: F,
) -> Result<FolderReauthorization, String>
where
    F: FnOnce(Option<PathBuf>) -> Result<Option<PathBuf>, String>,
{
    let expected = canonical_or_original(expected_path);
    let picked = pick_directory(Some(expected.clone()))?;
    let Some(picked) = picked else {
        return Ok(FolderReauthorization {
            folder_id: 0,
            path: expected.to_string_lossy().to_string(),
            authorized: false,
            canceled: true,
            state: folder_access_status(data_dir, &expected).state,
        });
    };
    let picked_canonical = canonical_or_original(&picked);
    if picked_canonical != expected {
        return Err(format!(
            "selected folder {} does not match the registered root {}; reauthorize that exact folder",
            picked_canonical.display(),
            expected.display()
        ));
    }
    // The native picker's selection is already security-scoped for this
    // process. Hold that handle while creating the bookmark (so the bookmark
    // is created from an authorized URL), persist it, then resolve the stored
    // bookmark to verify that access survives a relaunch.
    #[cfg(target_os = "macos")]
    {
        let picked_handle = macos::start_access_for_selected(&picked_canonical)?;
        persist_bookmark_from_selected_path(data_dir, &picked_canonical)?;
        if let Some(url) = picked_handle.as_ref() {
            macos::stop_access(url);
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        persist_bookmark_from_selected_path(data_dir, &picked_canonical)?;
    }
    let status = restore_folder_access(data_dir, &expected);
    if status.state != FolderAccessState::Authorized
        && status.state != FolderAccessState::NotRequired
    {
        return Err(status
            .detail
            .unwrap_or_else(|| "folder access could not be restored".into()));
    }
    Ok(FolderReauthorization {
        folder_id: 0,
        path: expected.to_string_lossy().to_string(),
        authorized: true,
        canceled: false,
        state: status.state,
    })
}

fn canonical_or_original(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

/// Whether a thumbnail failure should trigger a folder reauthorization prompt.
pub fn error_indicates_permission_denied(message: &str) -> bool {
    message.contains("permission_denied")
        || message.contains("Operation not permitted")
        || message.contains("Permission denied")
}

#[cfg(target_os = "macos")]
mod macos {
    use std::path::Path;

    use objc2::rc::autoreleasepool;
    use objc2::rc::Retained;
    use objc2::runtime::Bool;
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSModalResponseOK, NSOpenPanel};
    use objc2_foundation::{
        NSArray, NSData, NSString, NSURLBookmarkCreationOptions, NSURLBookmarkResolutionOptions,
        NSURL,
    };

    pub fn create_security_scoped_bookmark(path: &Path) -> Result<Vec<u8>, String> {
        autoreleasepool(|_| {
            let url = NSURL::from_file_path(path)
                .ok_or_else(|| format!("invalid folder path: {}", path.display()))?;
            let data = url
                .bookmarkDataWithOptions_includingResourceValuesForKeys_relativeToURL_error(
                    NSURLBookmarkCreationOptions::WithSecurityScope,
                    None,
                    None,
                )
                .map_err(|error| error.localizedDescription().to_string())?;
            Ok(data.to_vec())
        })
    }

    /// Start security-scoped access for a freshly picked URL without a
    /// round-trip through the bookmark. The returned handle must stay alive.
    pub fn start_access_for_selected(path: &Path) -> Result<Option<Retained<NSURL>>, String> {
        let url = NSURL::from_file_path(path)
            .ok_or_else(|| format!("invalid folder path: {}", path.display()))?;
        let started = unsafe { url.startAccessingSecurityScopedResource() };
        if started {
            Ok(Some(url))
        } else {
            Ok(None)
        }
    }

    pub fn resolve_and_start(bytes: &[u8]) -> Result<Option<(Retained<NSURL>, bool)>, String> {
        let (url, stale) = autoreleasepool(|_| {
            let data = NSData::with_bytes(bytes);
            let mut is_stale = Bool::NO;
            let options = NSURLBookmarkResolutionOptions::WithSecurityScope
                | NSURLBookmarkResolutionOptions::WithoutImplicitStartAccessing
                | NSURLBookmarkResolutionOptions::WithoutUI;
            let resolved = unsafe {
                NSURL::URLByResolvingBookmarkData_options_relativeToURL_bookmarkDataIsStale_error(
                    &data,
                    options,
                    None,
                    &mut is_stale,
                )
            };
            resolved
                .map(|url| (url, is_stale.as_bool()))
                .map_err(|error| error.localizedDescription().to_string())
        })?;
        // `startAccessingSecurityScopedResource` returns a process-wide handle
        // that stays valid until balanced by `stopAccessingSecurityScopedResource`,
        // so starting it after the autorelease pool pops is safe.
        let started = unsafe { url.startAccessingSecurityScopedResource() };
        if started {
            Ok(Some((url, stale)))
        } else {
            Ok(None)
        }
    }

    pub fn stop_access(url: &Retained<NSURL>) {
        unsafe { url.stopAccessingSecurityScopedResource() };
    }

    /// Present the native folder picker on the main thread and return the
    /// chosen directory, or `None` when the user cancels.
    pub fn pick_folder_dialog(
        app: &tauri::AppHandle,
        start: Option<std::path::PathBuf>,
    ) -> Result<Option<std::path::PathBuf>, String> {
        let (sender, receiver) = std::sync::mpsc::channel();
        app.run_on_main_thread(move || {
            let result = autoreleasepool(|_| {
                let Some(mtm) = MainThreadMarker::new() else {
                    return Err("folder picker must run on the main thread".to_string());
                };
                let panel = NSOpenPanel::openPanel(mtm);
                panel.setCanChooseFiles(false);
                panel.setCanChooseDirectories(true);
                panel.setAllowsMultipleSelection(false);
                panel.setCanCreateDirectories(false);
                if let Some(start) = start {
                    if let Some(url) = NSURL::from_file_path(&start) {
                        panel.setDirectoryURL(Some(&url));
                    }
                }
                panel.setTitle(Some(&NSString::from_str("Reauthorize folder access")));
                panel.setMessage(Some(&NSString::from_str(
                    "Select the same linked folder to restore Omera's access.",
                )));
                panel.setPrompt(Some(&NSString::from_str("Authorize")));
                if panel.runModal() != NSModalResponseOK {
                    return Ok(None);
                }
                let urls: Retained<NSArray<NSURL>> = panel.URLs();
                let Some(url) = urls.firstObject() else {
                    return Ok(None);
                };
                Ok(url.to_file_path())
            });
            let _ = sender.send(result);
        })
        .map_err(|error| error.to_string())?;
        receiver.recv().map_err(|error| error.to_string())?
    }
}

/// Native folder picker helper used by the reauthorization command.
#[cfg(target_os = "macos")]
pub fn pick_folder_on_main_thread(
    app: &tauri::AppHandle,
    start: Option<PathBuf>,
) -> Result<Option<PathBuf>, String> {
    macos::pick_folder_dialog(app, start)
}

#[cfg(not(target_os = "macos"))]
pub fn pick_folder_on_main_thread(
    _app: &tauri::AppHandle,
    _start: Option<PathBuf>,
) -> Result<Option<PathBuf>, String> {
    Ok(None)
}

#[cfg(target_os = "macos")]
fn base64_encode(bytes: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

#[cfg(target_os = "macos")]
fn base64_decode(text: &str) -> Option<Vec<u8>> {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.decode(text).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bookmark_store_roundtrips_and_removes() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        std::fs::create_dir_all(&root).unwrap();
        let store_path = bookmark_store_path(dir.path());
        let store = BookmarkStore {
            version: BOOKMARK_VERSION,
            bookmarks: HashMap::from([(store_key(&root), "encoded".to_string())]),
        };
        save_store(dir.path(), &store).unwrap();
        assert!(store_path.is_file());
        let loaded = load_store(dir.path());
        assert_eq!(
            loaded.bookmarks.get(&store_key(&root)).map(String::as_str),
            Some("encoded")
        );
        remove_bookmark(dir.path(), &root);
        assert!(!load_store(dir.path())
            .bookmarks
            .contains_key(&store_key(&root)));
    }

    #[test]
    fn restore_without_bookmark_probes_the_folder() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("readable");
        std::fs::create_dir_all(&root).unwrap();
        let status = restore_folder_access(dir.path(), &root);
        assert_eq!(status.state, FolderAccessState::NotRequired);

        let missing = dir.path().join("missing");
        let status = restore_folder_access(dir.path(), &missing);
        assert_eq!(status.state, FolderAccessState::Unavailable);
    }

    #[test]
    fn reauthorize_rejects_a_different_folder_and_accepts_cancel() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        let other = dir.path().join("other");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&other).unwrap();

        let canceled = reauthorize_folder(dir.path(), &root, |_| Ok(None)).unwrap();
        assert!(canceled.canceled);
        assert!(!canceled.authorized);

        let error = reauthorize_folder(dir.path(), &root, |_| Ok(Some(other.clone()))).unwrap_err();
        assert!(error.contains("does not match"));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_bookmark_roundtrip_restores_access_for_a_real_folder() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        std::fs::create_dir_all(&root).unwrap();
        persist_bookmark_from_selected_path(dir.path(), &root).unwrap();
        let status = restore_folder_access(dir.path(), &root);
        assert_eq!(status.state, FolderAccessState::Authorized, "{status:?}");
        remove_bookmark(dir.path(), &root);
        assert!(
            !bookmark_store_path(dir.path()).exists()
                || load_store(dir.path()).bookmarks.is_empty()
        );
    }

    #[test]
    fn permission_error_detection() {
        assert!(error_indicates_permission_denied(
            "thumbnail_error:permission_denied: Failed to open"
        ));
        assert!(!error_indicates_permission_denied(
            "thumbnail_error:unavailable: Source image"
        ));
    }
}
