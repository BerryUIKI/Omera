//! `.txt` sidecar metadata reading.
//!
//! Some generators (or users organizing their output folders) keep the prompt /
//! parameters in a sibling `<image>.txt` file alongside the image. We read that
//! file and reuse the A1111 parameter parser — sidecars are always treated as
//! A1111-style even when the image itself carries no embedded metadata.

use std::path::Path;

use crate::{comfyui, easydiffusion, fooocus, invokeai, novelai, parameters};

/// Upper bound for sidecar content checks; generation sidecars are small.
const MAX_SIDECAR_BYTES: u64 = 8 * 1024 * 1024;

/// Read the sibling `<path>.txt` file's contents, if it exists.
pub fn read_sidecar(path: &Path) -> Option<String> {
    let sidecar = path.with_extension("txt");
    if !sidecar.is_file() {
        return None;
    }
    std::fs::read_to_string(&sidecar).ok()
}

/// Whether `path` is a same-stem `.txt`/`.json` file whose contents look like
/// generation metadata rather than an unrelated document.
///
/// File operations use this before moving or trashing a sibling sidecar.
/// Extraction keeps its permissive prompt-only fallback; this check is
/// intentionally stricter so ambiguous or unrelated text stays in place.
pub fn looks_like_metadata_sidecar(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    let Some(extension) = path.extension().and_then(|value| value.to_str()) else {
        return false;
    };
    let is_txt = extension.eq_ignore_ascii_case("txt");
    let is_json = extension.eq_ignore_ascii_case("json");
    if !is_txt && !is_json {
        return false;
    }
    let Ok(metadata) = std::fs::metadata(path) else {
        return false;
    };
    if metadata.len() == 0 || metadata.len() > MAX_SIDECAR_BYTES {
        return false;
    }
    let Ok(text) = std::fs::read_to_string(path) else {
        return false;
    };
    if is_json {
        json_metadata_plausible(&text)
    } else {
        text_metadata_plausible(&text)
    }
}

fn text_metadata_plausible(text: &str) -> bool {
    if comfyui::parse_comfyui(text).is_some() || fooocus::parse_fooocus(text).is_some() {
        return true;
    }
    let parsed = parameters::parse_parameters(text);
    parsed.negative_prompt.is_some()
        || parsed.steps.is_some()
        || parsed.sampler.is_some()
        || parsed.cfg_scale.is_some()
        || parsed.guidance_scale.is_some()
        || parsed.distilled_cfg_scale.is_some()
        || parsed.shift.is_some()
        || parsed.schedule_type.is_some()
        || parsed.seed.is_some()
        || parsed.width.is_some()
        || parsed.height.is_some()
        || parsed.model_name.is_some()
        || parsed.model_hash.is_some()
}

fn json_metadata_plausible(text: &str) -> bool {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(text) else {
        return false;
    };
    let Some(object) = value.as_object() else {
        return false;
    };
    if comfyui::parse_comfyui(text).is_some()
        || easydiffusion::parse_easydiffusion(text).is_some()
        || novelai::parse_novelai(text, None).is_some()
        || invokeai::parse_invokeai(text).is_some()
    {
        return true;
    }
    const METADATA_KEYS: &[&str] = &[
        "prompt",
        "negative_prompt",
        "parameters",
        "raw",
        "workflow",
        "positive_prompt",
        "use_stable_diffusion_model",
        "sui_image_params",
        "guidance_scale",
        "clip_l_prompt",
        "t5xxl_prompt",
    ];
    if METADATA_KEYS
        .iter()
        .any(|key| object.get(*key).is_some_and(|value| !value.is_null()))
    {
        return true;
    }
    // Exported `ExtractedMetadata` JSON carries `format` plus generation fields.
    object.get("format").is_some_and(|value| !value.is_null())
        && ["steps", "seed", "sampler", "model_name", "cfg_scale"]
            .iter()
            .any(|key| object.get(*key).is_some_and(|value| !value.is_null()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_sibling_txt() {
        let dir = std::env::temp_dir().join(format!("omera-sidecar-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let image = dir.join("image.png");
        std::fs::write(&image, b"fake png").unwrap();
        std::fs::write(dir.join("image.txt"), "a cat\nSteps: 20, Seed: 1").unwrap();

        assert_eq!(
            read_sidecar(&image).as_deref(),
            Some("a cat\nSteps: 20, Seed: 1")
        );

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn missing_sidecar_returns_none() {
        let dir = std::env::temp_dir().join(format!("omera-sidecar-none-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let image = dir.join("image.png");
        std::fs::write(&image, b"fake png").unwrap();

        assert_eq!(read_sidecar(&image), None);

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn unreadable_sidecar_returns_none() {
        let dir = std::env::temp_dir().join(format!("omera-sidecar-bad-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let image = dir.join("image.png");
        std::fs::write(&image, b"fake png").unwrap();
        // A directory named image.txt is "not a file", so read_sidecar skips it.
        std::fs::create_dir_all(dir.join("image.txt")).unwrap();

        assert_eq!(read_sidecar(&image), None);

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn accepts_generation_metadata_sidecars_and_rejects_unrelated_files() {
        let dir =
            std::env::temp_dir().join(format!("omera-sidecar-plausible-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let generated_txt = dir.join("frame.txt");
        std::fs::write(&generated_txt, "a cat\nSteps: 20, Seed: 1").unwrap();
        assert!(looks_like_metadata_sidecar(&generated_txt));

        let notes_txt = dir.join("notes.txt");
        std::fs::write(&notes_txt, "remember to clean the lens").unwrap();
        assert!(!looks_like_metadata_sidecar(&notes_txt));

        let generated_json = dir.join("frame.json");
        std::fs::write(&generated_json, r#"{"prompt":"a cat","steps":20,"seed":1}"#).unwrap();
        assert!(looks_like_metadata_sidecar(&generated_json));

        let exported_json = dir.join("export.json");
        std::fs::write(
            &exported_json,
            r#"{"format":"A1111","steps":20,"seed":"1"}"#,
        )
        .unwrap();
        assert!(looks_like_metadata_sidecar(&exported_json));

        let unrelated_json = dir.join("config.json");
        std::fs::write(&unrelated_json, r#"{"theme":"dark","columns":4}"#).unwrap();
        assert!(!looks_like_metadata_sidecar(&unrelated_json));

        let malformed_json = dir.join("broken.json");
        std::fs::write(&malformed_json, "{not json").unwrap();
        assert!(!looks_like_metadata_sidecar(&malformed_json));

        let empty_txt = dir.join("empty.txt");
        std::fs::write(&empty_txt, "").unwrap();
        assert!(!looks_like_metadata_sidecar(&empty_txt));

        assert!(!looks_like_metadata_sidecar(&dir.join("missing.txt")));
        assert!(!looks_like_metadata_sidecar(&dir.join("frame.png")));

        std::fs::remove_dir_all(&dir).unwrap();
    }
}
