//! WD14 tagger model discovery, download and verification.
//!
//! Shared by the desktop app and the CLI. Downloads are explicit only: the
//! caller chooses a model id, the files are fetched from ordered public mirrors
//! into a staging directory, verified non-empty, and published atomically.
//! Progress is reported through a callback and cancellation is cooperative.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Default tagger model id offered for download.
pub const DEFAULT_MODEL_ID: &str = "wd-v1-4-convnext-tagger-v2";

/// Approximate sizes used for progress reporting until the model is published.
const APPROX_TAGS_BYTES: u64 = 253_906;
const APPROX_MODEL_BYTES: u64 = 387_820_405;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaggerDownloadProgress {
    pub phase: String,
    pub current_file: String,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub percent: f64,
    pub speed_bytes_per_sec: u64,
    pub error: Option<String>,
}

/// A WD14 model directory discovered under `<app_data>/models/wd14`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstalledTaggerModel {
    /// Directory name, or `default` for files placed directly in `models/wd14`.
    pub id: String,
    pub name: String,
    pub dir_path: PathBuf,
    pub model_path: PathBuf,
    pub tags_path: PathBuf,
}

/// Destination directory for a downloaded tagger model.
pub fn model_dir(app_data: &Path, model_id: &str) -> PathBuf {
    app_data.join("models").join("wd14").join(model_id)
}

/// A model id must be a single safe path segment.
pub fn validate_model_id(model_id: &str) -> Result<(), String> {
    let trimmed = model_id.trim();
    if trimmed.is_empty()
        || trimmed != model_id
        || trimmed == "."
        || trimmed == ".."
        || !trimmed
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.'))
    {
        return Err(format!(
            "invalid tagger model id '{model_id}'; use letters, digits, '-', '_' or '.'"
        ));
    }
    Ok(())
}

/// Whether `model.onnx` and `selected_tags.csv` exist and are non-empty.
pub fn is_installed(app_data: &Path, model_id: &str) -> bool {
    let dir = model_dir(app_data, model_id);
    [dir.join("model.onnx"), dir.join("selected_tags.csv")]
        .iter()
        .all(|path| {
            std::fs::metadata(path)
                .map(|meta| meta.is_file() && meta.len() > 0)
                .unwrap_or(false)
        })
}

/// Discover installed tagger models under `<app_data>/models/wd14`.
///
/// Subdirectories with both `model.onnx` and `selected_tags.csv` are listed
/// first in model-id order; loose files directly in `models/wd14` are reported
/// as the `default` model.
pub fn installed_models(app_data: &Path) -> Vec<InstalledTaggerModel> {
    let wd14_dir = app_data.join("models").join("wd14");
    let mut models = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&wd14_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let model_path = path.join("model.onnx");
            let tags_path = path.join("selected_tags.csv");
            if model_path.is_file() && tags_path.is_file() {
                let dir_name = path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or("wd14")
                    .to_string();
                models.push(InstalledTaggerModel {
                    id: dir_name.clone(),
                    name: dir_name,
                    dir_path: path,
                    model_path,
                    tags_path,
                });
            }
        }
    }
    models.sort_by(|a, b| a.id.cmp(&b.id));

    let root_model = wd14_dir.join("model.onnx");
    let root_tags = wd14_dir.join("selected_tags.csv");
    if root_model.is_file() && root_tags.is_file() {
        models.push(InstalledTaggerModel {
            id: "default".to_string(),
            name: "WD14 (Default)".to_string(),
            dir_path: wd14_dir,
            model_path: root_model,
            tags_path: root_tags,
        });
    }
    models
}

/// SHA-256 helper used by callers that audit downloaded artifacts.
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

fn url_lists(model_id: &str, mirror_mode: &str) -> (Vec<String>, Vec<String>) {
    let ms_tags = format!(
        "https://modelscope.cn/models/BerryUIKI/{model_id}/resolve/master/selected_tags.csv"
    );
    let ms_model =
        format!("https://modelscope.cn/models/BerryUIKI/{model_id}/resolve/master/model.onnx");
    let mirror_tags =
        format!("https://hf-mirror.com/SmilingWolf/{model_id}/resolve/main/selected_tags.csv");
    let mirror_model =
        format!("https://hf-mirror.com/SmilingWolf/{model_id}/resolve/main/model.onnx");
    let hf_tags =
        format!("https://huggingface.co/SmilingWolf/{model_id}/resolve/main/selected_tags.csv");
    let hf_model = format!("https://huggingface.co/SmilingWolf/{model_id}/resolve/main/model.onnx");

    match mirror_mode {
        "modelscope" => (
            vec![ms_tags, mirror_tags, hf_tags],
            vec![ms_model, mirror_model, hf_model],
        ),
        "hf-mirror" => (
            vec![mirror_tags, ms_tags, hf_tags],
            vec![mirror_model, ms_model, hf_model],
        ),
        "huggingface" => (
            vec![hf_tags, ms_tags, mirror_tags],
            vec![hf_model, ms_model, mirror_model],
        ),
        // "auto" (and any unknown value for compatibility): ModelScope first.
        _ => (
            vec![ms_tags, mirror_tags, hf_tags],
            vec![ms_model, mirror_model, hf_model],
        ),
    }
}

fn emit_progress<F: FnMut(&TaggerDownloadProgress)>(
    on_progress: &mut F,
    phase: &str,
    current_file: &str,
    downloaded_bytes: u64,
    total_bytes: u64,
    percent: f64,
    speed: u64,
) {
    on_progress(&TaggerDownloadProgress {
        phase: phase.to_string(),
        current_file: current_file.to_string(),
        downloaded_bytes,
        total_bytes,
        percent,
        speed_bytes_per_sec: speed,
        error: None,
    });
}

struct StreamSpec<'a> {
    urls: &'a [String],
    dest_path: &'a Path,
    filename: &'a str,
    phase_label: &'a str,
    base_downloaded: u64,
    estimated_total: u64,
    is_final_file: bool,
}

fn stream_download_file<F: FnMut(&TaggerDownloadProgress)>(
    cancel_flag: &AtomicBool,
    spec: StreamSpec<'_>,
    on_progress: &mut F,
) -> Result<u64, String> {
    use std::io::{Read, Write};
    let agent = ureq::builder()
        .redirects(10)
        .timeout(std::time::Duration::from_secs(600))
        .build();

    let mut last_err = String::new();
    for url in spec.urls {
        if cancel_flag.load(Ordering::Relaxed) {
            return Err("Download canceled by user".into());
        }

        let resp = match agent
            .get(url)
            .set("User-Agent", "Omera-Tagger/0.5.0")
            .call()
        {
            Ok(response) => response,
            Err(error) => {
                last_err = format!("Failed requesting {url}: {error}");
                continue;
            }
        };

        let file_total = resp
            .header("content-length")
            .and_then(|value| value.parse::<u64>().ok())
            .unwrap_or(0);

        let tmp_path = spec.dest_path.with_extension("download_tmp");
        let mut file = match std::fs::File::create(&tmp_path) {
            Ok(file) => file,
            Err(error) => return Err(format!("Failed creating temporary file: {error}")),
        };

        let mut reader = resp.into_reader();
        let mut buffer = [0u8; 64 * 1024];
        let mut downloaded_bytes = 0u64;
        let mut last_progress_time = std::time::Instant::now();
        let mut bytes_since_last = 0u64;
        let mut speed = 0u64;
        let mut failed = false;

        loop {
            if cancel_flag.load(Ordering::Relaxed) {
                drop(file);
                let _ = std::fs::remove_file(&tmp_path);
                emit_progress(
                    on_progress,
                    "canceled",
                    spec.filename,
                    spec.base_downloaded + downloaded_bytes,
                    spec.estimated_total,
                    0.0,
                    0,
                );
                return Err("Download canceled by user".into());
            }

            match reader.read(&mut buffer) {
                Ok(0) => break,
                Ok(n) => {
                    if let Err(error) = file.write_all(&buffer[..n]) {
                        last_err = format!("Failed writing file: {error}");
                        failed = true;
                        break;
                    }
                    downloaded_bytes += n as u64;
                    bytes_since_last += n as u64;

                    let elapsed = last_progress_time.elapsed();
                    if elapsed >= std::time::Duration::from_millis(200) {
                        let secs = elapsed.as_secs_f64();
                        if secs > 0.0 {
                            speed = (bytes_since_last as f64 / secs) as u64;
                        }
                        last_progress_time = std::time::Instant::now();
                        bytes_since_last = 0;

                        let total_for_calc = if spec.is_final_file && file_total > 0 {
                            spec.base_downloaded + file_total
                        } else if spec.estimated_total > 0 {
                            spec.estimated_total
                        } else if file_total > 0 {
                            spec.base_downloaded + file_total
                        } else {
                            spec.base_downloaded + downloaded_bytes
                        }
                        .max(spec.base_downloaded + downloaded_bytes);

                        let current_total_bytes = spec.base_downloaded + downloaded_bytes;
                        let percent = if total_for_calc > 0 {
                            (current_total_bytes as f64 / total_for_calc as f64 * 100.0)
                                .clamp(0.0, 99.9)
                        } else {
                            0.0
                        };

                        emit_progress(
                            on_progress,
                            spec.phase_label,
                            spec.filename,
                            current_total_bytes,
                            total_for_calc,
                            percent,
                            speed,
                        );
                    }
                }
                Err(error) => {
                    last_err = format!("Failed reading stream from {url}: {error}");
                    failed = true;
                    break;
                }
            }
        }

        if failed {
            drop(file);
            let _ = std::fs::remove_file(&tmp_path);
            continue;
        }

        if let Err(error) = file.flush() {
            drop(file);
            let _ = std::fs::remove_file(&tmp_path);
            last_err = format!("Failed flushing file: {error}");
            continue;
        }
        drop(file);

        if spec.dest_path.exists() {
            let _ = std::fs::remove_file(spec.dest_path);
        }
        if let Err(error) = std::fs::rename(&tmp_path, spec.dest_path) {
            let _ = std::fs::remove_file(&tmp_path);
            last_err = format!("Failed renaming file: {error}");
            continue;
        }

        return Ok(downloaded_bytes);
    }

    Err(if last_err.is_empty() {
        "Failed downloading file from all available endpoints".into()
    } else {
        last_err
    })
}

fn download_from_urls<F: FnMut(&TaggerDownloadProgress)>(
    cancel_flag: &AtomicBool,
    staging: &Path,
    tags_name: &str,
    model_name: &str,
    tags_urls: &[String],
    model_urls: &[String],
    on_progress: &mut F,
) -> Result<(), String> {
    let tags_dest = staging.join(tags_name);
    let model_dest = staging.join(model_name);
    let estimated_total = APPROX_TAGS_BYTES + APPROX_MODEL_BYTES;

    let tags_len = stream_download_file(
        cancel_flag,
        StreamSpec {
            urls: tags_urls,
            dest_path: &tags_dest,
            filename: tags_name,
            phase_label: "downloading_tags",
            base_downloaded: 0,
            estimated_total,
            is_final_file: false,
        },
        on_progress,
    )?;

    let model_len = stream_download_file(
        cancel_flag,
        StreamSpec {
            urls: model_urls,
            dest_path: &model_dest,
            filename: model_name,
            phase_label: "downloading_model",
            base_downloaded: tags_len,
            estimated_total: tags_len + APPROX_MODEL_BYTES,
            is_final_file: true,
        },
        on_progress,
    )?;

    for (path, name) in [(&tags_dest, tags_name), (&model_dest, model_name)] {
        let size = std::fs::metadata(path)
            .map_err(|error| format!("{name} missing after download: {error}"))?
            .len();
        if size == 0 {
            return Err(format!("{name} downloaded empty"));
        }
    }

    let final_total = tags_len + model_len;
    emit_progress(
        on_progress,
        "complete",
        model_name,
        final_total,
        final_total,
        100.0,
        0,
    );
    Ok(())
}

/// Download a WD14 tagger model (`selected_tags.csv` and `model.onnx`) into
/// `<app_data>/models/wd14/<model_id>`.
///
/// `mirror` accepts `auto` (default), `modelscope`, `hf-mirror` or
/// `huggingface`, matching the desktop source selector. Files are staged,
/// verified non-empty, and published atomically; on failure or cancel the
/// staging directory is removed.
pub fn download_model<F: FnMut(&TaggerDownloadProgress)>(
    cancel_flag: &AtomicBool,
    app_data: &Path,
    model_id: &str,
    mirror: &str,
    mut on_progress: F,
) -> Result<PathBuf, String> {
    validate_model_id(model_id)?;
    let dir = model_dir(app_data, model_id);
    std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    let staging = dir.join(".staging");
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&staging).map_err(|error| error.to_string())?;

    let (tags_urls, model_urls) = url_lists(model_id, mirror);
    let result = download_from_urls(
        cancel_flag,
        &staging,
        "selected_tags.csv",
        "model.onnx",
        &tags_urls,
        &model_urls,
        &mut on_progress,
    );
    if let Err(error) = result {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(error);
    }

    for name in ["selected_tags.csv", "model.onnx"] {
        let from = staging.join(name);
        let to = dir.join(name);
        if to.exists() {
            let _ = std::fs::remove_file(&to);
        }
        std::fs::rename(&from, &to).map_err(|error| error.to_string())?;
    }
    let _ = std::fs::remove_dir_all(&staging);
    Ok(dir)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::Arc;

    #[test]
    fn model_ids_must_be_a_safe_path_segment() {
        assert!(validate_model_id("wd-v1-4-convnext-tagger-v2").is_ok());
        for bad in ["", " ", "../evil", "a/b", "a\\b", ".", ".."] {
            assert!(validate_model_id(bad).is_err(), "accepted {bad:?}");
        }
    }

    #[test]
    fn installed_models_lists_directories_and_the_default_root() {
        let dir = tempfile::tempdir().unwrap();
        let wd14 = dir.path().join("models/wd14");
        let nested = wd14.join("wd-v1-4");
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::write(nested.join("model.onnx"), b"m").unwrap();
        std::fs::write(nested.join("selected_tags.csv"), b"t").unwrap();
        let incomplete = wd14.join("incomplete");
        std::fs::create_dir_all(&incomplete).unwrap();
        std::fs::write(incomplete.join("model.onnx"), b"m").unwrap();
        std::fs::write(wd14.join("model.onnx"), b"m").unwrap();
        std::fs::write(wd14.join("selected_tags.csv"), b"t").unwrap();

        let models = installed_models(dir.path());
        let ids: Vec<&str> = models.iter().map(|model| model.id.as_str()).collect();
        assert_eq!(ids, vec!["wd-v1-4", "default"]);
        assert!(is_installed(dir.path(), "wd-v1-4"));
        assert!(!is_installed(dir.path(), "incomplete"));
    }

    #[test]
    fn shared_download_streams_staged_files_and_reports_progress() {
        let bodies = vec![b"tag_id,name,category,count\n".to_vec(), b"onnx".to_vec()];
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let url = format!("http://{addr}/file");
        let expected = bodies.clone();
        std::thread::spawn(move || {
            for body in expected {
                let (mut stream, _) = listener.accept().unwrap();
                let mut buffer = [0u8; 1024];
                let _ = stream.read(&mut buffer);
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(header.as_bytes());
                let _ = stream.write_all(&body);
            }
        });

        let dir = tempfile::tempdir().unwrap();
        let staging = dir.path().join("staging");
        std::fs::create_dir_all(&staging).unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let mut phases = Vec::new();
        download_from_urls(
            &cancel,
            &staging,
            "selected_tags.csv",
            "model.onnx",
            std::slice::from_ref(&url),
            std::slice::from_ref(&url),
            &mut |progress| phases.push(progress.phase.clone()),
        )
        .unwrap();
        assert_eq!(
            std::fs::read(staging.join("selected_tags.csv")).unwrap(),
            bodies[0]
        );
        assert_eq!(
            std::fs::read(staging.join("model.onnx")).unwrap(),
            bodies[1]
        );
        // Small local files finish before the 200 ms progress throttle, so only
        // the completion event is guaranteed.
        assert!(phases.contains(&"complete".to_string()));

        let canceled = Arc::new(AtomicBool::new(true));
        let error =
            download_model(&canceled, dir.path(), "canceled-model", "auto", |_| {}).unwrap_err();
        assert!(error.contains("canceled"), "{error}");
        assert!(!dir
            .path()
            .join("models/wd14/canceled-model/model.onnx")
            .exists());
    }
}
