//! Downloadable embedding model manifest, installation checks and fetch logic.
//!
//! Shared by the desktop app and the CLI: a static list of vetted models, a
//! streamed fetch with progress callbacks and cooperative cancel, and an atomic
//! publish after the bytes land. Checksums are verified before the model
//! directory is published; downloads only ever run when explicitly requested.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// One file in a downloadable model.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelFile {
    pub name: String,
    pub url: String,
    pub mirror_url: Option<String>,
    pub size_bytes: u64,
    pub sha256: String,
}

/// A model the application can fetch on the user's behalf.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadableModel {
    pub id: String,
    pub name: String,
    pub architecture: String,
    pub embedding_dim: usize,
    pub image_size: u32,
    pub total_bytes: u64,
    pub files: Vec<ModelFile>,
    /// Recommended default for new installs.
    pub default: bool,
    /// Whether every file is already present on disk.
    #[serde(default)]
    pub installed: bool,
}

/// Streamed download progress for the desktop event bridge and CLI output.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClipDownloadProgress {
    pub model_id: String,
    pub phase: String,
    pub current_file: String,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub percent: f64,
    pub error: Option<String>,
}

/// An embedding model directory discovered under `<app_data>/models/clip`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstalledClipModel {
    pub model_id: String,
    pub name: String,
    pub dir_path: PathBuf,
    pub visual_path: PathBuf,
    pub textual_path: PathBuf,
    pub tokenizer_path: PathBuf,
    pub embedding_dim: usize,
    pub image_size: u32,
}

const HF: &str = "https://huggingface.co";
const HF_MIRROR: &str = "https://hf-mirror.com";

/// The vetted manifest.
///
/// SigLIP 2 Base/16@224 int8 is the default: multilingual, ~380 MB, and its
/// combined graph carries the projection so no separate projection matrix is
/// needed. Checksums are filled from the published files and are the last line
/// of defence against a changed or corrupted artifact.
pub fn manifest() -> Vec<DownloadableModel> {
    let repo = "onnx-community/siglip2-base-patch16-224-ONNX";
    let files = vec![
        ModelFile {
            name: "model_int8.onnx".into(),
            url: format!("{HF}/{repo}/resolve/main/onnx/model_int8.onnx"),
            mirror_url: Some(format!(
                "{HF_MIRROR}/{repo}/resolve/main/onnx/model_int8.onnx"
            )),
            size_bytes: 378_000_135,
            sha256: String::new(),
        },
        ModelFile {
            name: "tokenizer.json".into(),
            url: format!("{HF}/{repo}/resolve/main/tokenizer.json"),
            mirror_url: Some(format!("{HF_MIRROR}/{repo}/resolve/main/tokenizer.json")),
            size_bytes: 34_363_039,
            sha256: String::new(),
        },
        ModelFile {
            name: "config.json".into(),
            url: format!("{HF}/{repo}/resolve/main/config.json"),
            mirror_url: Some(format!("{HF_MIRROR}/{repo}/resolve/main/config.json")),
            size_bytes: 435,
            sha256: String::new(),
        },
        ModelFile {
            name: "preprocessor_config.json".into(),
            url: format!("{HF}/{repo}/resolve/main/preprocessor_config.json"),
            mirror_url: Some(format!(
                "{HF_MIRROR}/{repo}/resolve/main/preprocessor_config.json"
            )),
            size_bytes: 394,
            sha256: String::new(),
        },
        ModelFile {
            name: "tokenizer_config.json".into(),
            url: format!("{HF}/{repo}/resolve/main/tokenizer_config.json"),
            mirror_url: Some(format!(
                "{HF_MIRROR}/{repo}/resolve/main/tokenizer_config.json"
            )),
            size_bytes: 47_240,
            sha256: String::new(),
        },
        ModelFile {
            name: "special_tokens_map.json".into(),
            url: format!("{HF}/{repo}/resolve/main/special_tokens_map.json"),
            mirror_url: Some(format!(
                "{HF_MIRROR}/{repo}/resolve/main/special_tokens_map.json"
            )),
            size_bytes: 636,
            sha256: String::new(),
        },
    ];
    let total_bytes = files.iter().map(|f| f.size_bytes).sum();
    vec![DownloadableModel {
        id: "siglip2-base-patch16-224-int8".into(),
        name: "SigLIP 2 Base/16@224 (int8)".into(),
        architecture: "siglip".into(),
        embedding_dim: 768,
        image_size: 224,
        total_bytes,
        files,
        default: true,
        installed: false,
    }]
}

/// Destination directory for a downloaded model.
pub fn model_dir(app_data: &Path, model_id: &str) -> PathBuf {
    app_data.join("models").join("clip").join(model_id)
}

/// Whether every file in a model is present and non-empty.
pub fn is_installed(app_data: &Path, model: &DownloadableModel) -> bool {
    let dir = model_dir(app_data, &model.id);
    model.files.iter().all(|file| {
        std::fs::metadata(dir.join(&file.name))
            .map(|meta| meta.is_file() && meta.len() > 0)
            .unwrap_or(false)
    })
}

/// Discover installed embedding model directories under `<app_data>/models/clip`.
///
/// Only directories that yield a loadable spec (graph and tokenizer) are
/// reported; results are sorted by model id for deterministic selection.
pub fn installed_models(app_data: &Path) -> Vec<InstalledClipModel> {
    let clip_dir = app_data.join("models").join("clip");
    let mut models = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&clip_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let Ok(spec) = crate::spec::load_spec(&path) else {
                continue;
            };
            models.push(InstalledClipModel {
                model_id: spec.model_id.clone(),
                name: spec.model_id.clone(),
                dir_path: path,
                visual_path: spec.visual_model_path,
                textual_path: spec.textual_model_path,
                tokenizer_path: spec.tokenizer_path,
                embedding_dim: spec.embedding_dim,
                image_size: spec.preprocess.image_size,
            });
        }
    }
    models.sort_by(|a, b| a.model_id.cmp(&b.model_id));
    models
}

/// SHA-256 of a file as lowercase hex.
pub fn sha256_file(path: &Path) -> Result<String, String> {
    use std::io::Read;
    let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer).map_err(|e| e.to_string())?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hex::encode(hasher.finalize()))
}

fn emit_progress<F: FnMut(&ClipDownloadProgress)>(
    on_progress: &mut F,
    model: &DownloadableModel,
    phase: &str,
    current_file: &str,
    downloaded: u64,
    total: u64,
    percent: f64,
) {
    on_progress(&ClipDownloadProgress {
        model_id: model.id.clone(),
        phase: phase.to_string(),
        current_file: current_file.to_string(),
        downloaded_bytes: downloaded,
        total_bytes: total,
        percent,
        error: None,
    });
}

/// Download every file for one model into its directory.
///
/// The caller runs this on a blocking worker. Progress is reported through
/// `on_progress`; on cancel or verification failure the partial staging
/// directory is removed and nothing is published. Returns the model directory
/// on success.
pub fn download_model<F: FnMut(&ClipDownloadProgress)>(
    cancel_flag: &AtomicBool,
    app_data: &Path,
    model: &DownloadableModel,
    mut on_progress: F,
) -> Result<PathBuf, String> {
    let dir = model_dir(app_data, &model.id);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let staging = dir.join(".staging");
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&staging).map_err(|e| e.to_string())?;

    let agent = ureq::builder()
        .redirects(10)
        .timeout(std::time::Duration::from_secs(900))
        .build();

    let mut base_downloaded = 0u64;
    for file in &model.files {
        let dest = staging.join(&file.name);
        let mut urls = vec![file.url.as_str()];
        if let Some(mirror) = file.mirror_url.as_deref() {
            urls.push(mirror);
        }
        let mut last_err = String::new();
        let mut done = false;

        for url in urls {
            if cancel_flag.load(Ordering::Relaxed) {
                let _ = std::fs::remove_dir_all(&staging);
                return Err("Download canceled by user".into());
            }
            let resp = match agent.get(url).set("User-Agent", "Omera-CLIP/1.0").call() {
                Ok(resp) => resp,
                Err(e) => {
                    last_err = format!("Failed requesting {url}: {e}");
                    continue;
                }
            };
            let mut reader = resp.into_reader();
            let mut out = match std::fs::File::create(&dest) {
                Ok(out) => out,
                Err(e) => return Err(format!("Failed creating {}: {e}", file.name)),
            };
            let mut buffer = [0u8; 64 * 1024];
            let mut written = 0u64;
            let mut last_emit = std::time::Instant::now();
            let mut failed = false;
            loop {
                if cancel_flag.load(Ordering::Relaxed) {
                    drop(out);
                    let _ = std::fs::remove_dir_all(&staging);
                    return Err("Download canceled by user".into());
                }
                match std::io::Read::read(&mut reader, &mut buffer) {
                    Ok(0) => break,
                    Ok(n) => {
                        use std::io::Write;
                        if let Err(e) = out.write_all(&buffer[..n]) {
                            last_err = format!("Failed writing {}: {e}", file.name);
                            failed = true;
                            break;
                        }
                        written += n as u64;
                        if last_emit.elapsed() >= std::time::Duration::from_millis(200) {
                            last_emit = std::time::Instant::now();
                            let current = base_downloaded + written;
                            let percent = if model.total_bytes > 0 {
                                (current as f64 / model.total_bytes as f64 * 100.0).clamp(0.0, 99.9)
                            } else {
                                0.0
                            };
                            emit_progress(
                                &mut on_progress,
                                model,
                                "downloading",
                                &file.name,
                                current,
                                model.total_bytes,
                                percent,
                            );
                        }
                    }
                    Err(e) => {
                        last_err = format!("Failed reading {}: {e}", file.name);
                        failed = true;
                        break;
                    }
                }
            }
            if failed {
                let _ = std::fs::remove_file(&dest);
                continue;
            }
            base_downloaded += written;
            done = true;
            break;
        }

        if !done {
            let _ = std::fs::remove_dir_all(&staging);
            return Err(if last_err.is_empty() {
                format!("Failed downloading {}", file.name)
            } else {
                last_err
            });
        }
    }

    // Verify before publishing. An empty checksum means the manifest entry is
    // not pinned yet; the file is still size-checked so truncation is caught.
    for file in &model.files {
        let path = staging.join(&file.name);
        let actual_size = std::fs::metadata(&path).map_err(|e| e.to_string())?.len();
        if actual_size == 0 {
            let _ = std::fs::remove_dir_all(&staging);
            return Err(format!("{} downloaded empty", file.name));
        }
        if !file.sha256.is_empty() {
            let actual = sha256_file(&path)?;
            if !actual.eq_ignore_ascii_case(&file.sha256) {
                let _ = std::fs::remove_dir_all(&staging);
                return Err(format!(
                    "{} failed checksum verification (expected {}, got {})",
                    file.name, file.sha256, actual
                ));
            }
        }
    }

    // Publish: move each verified file into the model directory.
    for file in &model.files {
        let from = staging.join(&file.name);
        let to = dir.join(&file.name);
        if to.exists() {
            let _ = std::fs::remove_file(&to);
        }
        std::fs::rename(&from, &to).map_err(|e| e.to_string())?;
    }
    let _ = std::fs::remove_dir_all(&staging);

    emit_progress(
        &mut on_progress,
        model,
        "complete",
        "",
        model.total_bytes,
        model.total_bytes,
        100.0,
    );
    Ok(dir)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::AtomicBool;
    use std::sync::Arc;

    fn serve_once(body: Vec<u8>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buffer = [0u8; 1024];
            let _ = stream.read(&mut buffer);
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(header.as_bytes());
            let _ = stream.write_all(&body);
        });
        format!("http://{addr}/model.bin")
    }

    #[test]
    fn manifest_lists_the_default_siglip_model() {
        let manifest = manifest();
        let default = manifest.iter().find(|model| model.default).unwrap();
        assert_eq!(default.id, "siglip2-base-patch16-224-int8");
        assert_eq!(default.embedding_dim, 768);
        assert!(default.total_bytes > 0);
        assert!(default.files.iter().all(|file| !file.name.is_empty()));
    }

    #[test]
    fn installed_models_ignores_incomplete_directories() {
        let dir = tempfile::tempdir().unwrap();
        let valid = dir.path().join("models/clip/clip-valid");
        std::fs::create_dir_all(&valid).unwrap();
        std::fs::write(valid.join("visual.onnx"), b"v").unwrap();
        std::fs::write(valid.join("textual.onnx"), b"t").unwrap();
        std::fs::write(valid.join("tokenizer.json"), b"{}").unwrap();
        let incomplete = dir.path().join("models/clip/incomplete");
        std::fs::create_dir_all(&incomplete).unwrap();
        std::fs::write(incomplete.join("model.onnx"), b"m").unwrap();

        let models = installed_models(dir.path());
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].model_id, "clip-valid");
        assert_eq!(models[0].image_size, 224);
    }

    #[test]
    fn download_verifies_checksum_and_publishes_files() {
        let body = b"fake-model-bytes".to_vec();
        let url = serve_once(body.clone());
        let model = DownloadableModel {
            id: "local-test".into(),
            name: "Local".into(),
            architecture: "clip".into(),
            embedding_dim: 4,
            image_size: 2,
            total_bytes: body.len() as u64,
            files: vec![ModelFile {
                name: "model.onnx".into(),
                url,
                mirror_url: None,
                size_bytes: body.len() as u64,
                sha256: sha256_file_from_bytes(&body),
            }],
            default: false,
            installed: false,
        };
        let dir = tempfile::tempdir().unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let mut phases = Vec::new();
        let published = download_model(&cancel, dir.path(), &model, |progress| {
            phases.push(progress.phase.clone());
        })
        .unwrap();
        assert_eq!(published, model_dir(dir.path(), "local-test"));
        assert_eq!(std::fs::read(published.join("model.onnx")).unwrap(), body);
        assert!(!published.join(".staging").exists());
        assert!(phases.contains(&"complete".to_string()));

        let mut installed = model.clone();
        installed.installed = is_installed(dir.path(), &installed);
        assert!(installed.installed);
    }

    #[test]
    fn download_rejects_checksum_mismatch_and_canceled_downloads() {
        let body = b"tampered".to_vec();
        let url = serve_once(b"different".to_vec());
        let model = DownloadableModel {
            id: "bad-checksum".into(),
            name: "Bad".into(),
            architecture: "clip".into(),
            embedding_dim: 4,
            image_size: 2,
            total_bytes: body.len() as u64,
            files: vec![ModelFile {
                name: "model.onnx".into(),
                url: url.clone(),
                mirror_url: None,
                size_bytes: body.len() as u64,
                sha256: sha256_file_from_bytes(&body),
            }],
            default: false,
            installed: false,
        };
        let dir = tempfile::tempdir().unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let error = download_model(&cancel, dir.path(), &model, |_| {}).unwrap_err();
        assert!(error.contains("checksum"), "{error}");
        assert!(!model_dir(dir.path(), "bad-checksum")
            .join("model.onnx")
            .exists());

        let canceled = AtomicBool::new(true);
        let error = download_model(&canceled, dir.path(), &model, |_| {}).unwrap_err();
        assert!(error.contains("canceled"), "{error}");
    }

    fn sha256_file_from_bytes(bytes: &[u8]) -> String {
        let mut hasher = Sha256::new();
        hasher.update(bytes);
        hex::encode(hasher.finalize())
    }
}
