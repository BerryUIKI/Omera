//! Desktop Tauri bridge for the shared embedding model download code.
//!
//! The manifest, installation checks, checksum verification and streaming
//! fetch live in `omera-clip::download` so the desktop app and the CLI share
//! one implementation. This module only forwards progress to Tauri events.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use tauri::{AppHandle, Emitter};

pub use omera_clip::download::{
    is_installed, manifest, model_dir, ClipDownloadProgress, DownloadableModel, ModelFile,
};

/// Download every file for one model into its directory, emitting
/// `clip-download-progress` events as the shared core reports them.
pub fn download_model(
    app: &AppHandle,
    cancel_flag: &Arc<AtomicBool>,
    app_data: &Path,
    model: &DownloadableModel,
) -> Result<PathBuf, String> {
    omera_clip::download::download_model(cancel_flag, app_data, model, |progress| {
        let _ = app.emit("clip-download-progress", progress.clone());
    })
}
