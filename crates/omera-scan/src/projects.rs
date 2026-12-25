//! Multi-file project asset detection (Live2D and generic project manifests).
//!
//! A project directory is recognized by its manifest (`.model3.json`,
//! `.model.json` for Live2D, or `.omera-project.json` for a generic project).
//! The directory is indexed as one project asset with member files carrying
//! relative paths, roles and links to indexed media rows.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use omera_storage::projects::ProjectMemberDraft;
use omera_storage::Database;
use walkdir::WalkDir;

/// Manifest suffixes that identify a multi-file project directory.
const LIVE2D_MANIFEST_SUFFIXES: &[&str] = &[".model3.json", ".model.json"];
const GENERIC_MANIFEST_SUFFIX: &str = ".omera-project.json";

/// A detected project directory before syncing to the database.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetectedProject {
    pub kind: &'static str,
    pub relative_dir: String,
    pub manifest_path: String,
    pub name: String,
    pub members: Vec<ProjectMemberDraft>,
}

fn is_hidden_entry(entry: &walkdir::DirEntry) -> bool {
    entry.depth() > 0
        && entry.file_type().is_dir()
        && entry
            .file_name()
            .to_str()
            .map(|name| name.starts_with('.'))
            .unwrap_or(false)
}

fn manifest_kind(file_name: &str) -> Option<&'static str> {
    let lower = file_name.to_ascii_lowercase();
    if LIVE2D_MANIFEST_SUFFIXES
        .iter()
        .any(|suffix| lower.ends_with(suffix))
    {
        Some("live2d")
    } else if lower.ends_with(GENERIC_MANIFEST_SUFFIX) {
        Some("generic")
    } else {
        None
    }
}

fn member_role(relative_path: &str) -> &'static str {
    let lower = relative_path.to_ascii_lowercase();
    let file_name = lower.rsplit('/').next().unwrap_or(&lower);
    if LIVE2D_MANIFEST_SUFFIXES
        .iter()
        .any(|suffix| file_name.ends_with(suffix))
        || file_name.ends_with(GENERIC_MANIFEST_SUFFIX)
    {
        "manifest"
    } else if file_name.ends_with(".moc3") || file_name.ends_with(".moc") {
        "model"
    } else if file_name.ends_with(".physics3.json") || file_name == "physics3.json" {
        "physics"
    } else if file_name.ends_with(".motion3.json") {
        "motion"
    } else if file_name.ends_with(".exp3.json") {
        "expression"
    } else if file_name.ends_with(".pose3.json") {
        "pose"
    } else if file_name.ends_with(".cdi3.json") {
        "display_info"
    } else if file_name.ends_with(".userdata3.json") {
        "userdata"
    } else if file_name.ends_with(".png")
        || file_name.ends_with(".jpg")
        || file_name.ends_with(".jpeg")
        || file_name.ends_with(".webp")
        || file_name.ends_with(".avif")
    {
        if file_name.contains("texture") || lower.starts_with("textures/") {
            "texture"
        } else {
            "image"
        }
    } else if file_name.ends_with(".wav")
        || file_name.ends_with(".mp3")
        || file_name.ends_with(".ogg")
    {
        "audio"
    } else {
        "other"
    }
}

fn normalized_relative(path: &Path, root: &Path) -> Option<String> {
    let relative = path.strip_prefix(root).ok()?;
    let parts: Vec<String> = relative
        .components()
        .filter_map(|component| match component {
            std::path::Component::Normal(part) => Some(part.to_string_lossy().to_string()),
            _ => None,
        })
        .collect();
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("/"))
    }
}

fn collect_members(project_dir: &Path) -> Vec<ProjectMemberDraft> {
    let mut members = Vec::new();
    for entry in WalkDir::new(project_dir)
        .into_iter()
        .filter_entry(|entry| !is_hidden_entry(entry))
    {
        let Ok(entry) = entry else { continue };
        if !entry.file_type().is_file() {
            continue;
        }
        let Some(relative_path) = normalized_relative(entry.path(), project_dir) else {
            continue;
        };
        let size_bytes = entry.metadata().map(|meta| meta.len() as i64).unwrap_or(0);
        members.push(ProjectMemberDraft {
            role: member_role(&relative_path).to_string(),
            relative_path,
            path: entry.path().to_string_lossy().to_string(),
            size_bytes,
        });
    }
    members.sort_by(|left, right| left.relative_path.cmp(&right.relative_path));
    members
}

/// Discover project directories under a scan root.
///
/// Each manifest identifies its parent directory as a project. Hidden
/// directories (`.git`, `.omera_inbox`) are skipped. If a directory contains
/// more than one manifest, the first in canonical suffix order wins.
pub fn detect_projects(root: &Path) -> Vec<DetectedProject> {
    let mut manifests: Vec<(PathBuf, &'static str)> = Vec::new();
    for entry in WalkDir::new(root)
        .into_iter()
        .filter_entry(|entry| !is_hidden_entry(entry))
    {
        let Ok(entry) = entry else { continue };
        if !entry.file_type().is_file() {
            continue;
        }
        let Some(name) = entry.file_name().to_str() else {
            continue;
        };
        if let Some(kind) = manifest_kind(name) {
            manifests.push((entry.path().to_path_buf(), kind));
        }
    }
    let mut seen_dirs = BTreeSet::new();
    let mut projects = Vec::new();
    for (manifest_path, kind) in manifests {
        let Some(project_dir) = manifest_path.parent() else {
            continue;
        };
        let Some(relative_dir) = normalized_relative(project_dir, root) else {
            continue;
        };
        if !seen_dirs.insert((relative_dir.clone(), kind)) {
            continue;
        }
        let name = project_dir
            .file_name()
            .map(|value| value.to_string_lossy().to_string())
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| relative_dir.clone());
        let members = collect_members(project_dir);
        projects.push(DetectedProject {
            kind,
            relative_dir,
            manifest_path: manifest_path.to_string_lossy().to_string(),
            name,
            members,
        });
    }
    projects.sort_by(|left, right| left.relative_dir.cmp(&right.relative_dir));
    projects
}

/// Sync detected projects for a scanned folder and prune vanished ones.
pub fn sync_projects(
    db: &Database,
    folder_id: i64,
    _root: &Path,
    projects: &[DetectedProject],
) -> Result<u64, omera_storage::DatabaseError> {
    let root_id = db.root_id_for_folder(folder_id)?;
    let mut observed = Vec::with_capacity(projects.len());
    let mut synced = 0u64;
    for project in projects {
        let synced_project = db.sync_project(
            root_id.as_deref(),
            &project.relative_dir,
            &project.manifest_path,
            project.kind,
            &project.name,
            &project.members,
        )?;
        observed.push(synced_project.project_id);
        synced += 1;
    }
    db.prune_missing_projects(root_id.as_deref(), &observed)?;
    Ok(synced)
}

/// Sync projects touching a specific changed path during reconciliation.
///
/// Looks for a manifest in the changed file's directory or any ancestor inside
/// the root, plus manifests inside a changed directory.
pub fn sync_projects_for_paths(
    db: &Database,
    folder_id: i64,
    root: &Path,
    changed_paths: &[PathBuf],
) -> Result<u64, omera_storage::DatabaseError> {
    let mut project_dirs: BTreeSet<PathBuf> = BTreeSet::new();
    for path in changed_paths {
        if !path.starts_with(root) {
            continue;
        }
        let start_dir = if path.is_dir() {
            path.clone()
        } else {
            path.parent().map(Path::to_path_buf).unwrap_or_default()
        };
        if path.is_dir() {
            for entry in WalkDir::new(&start_dir)
                .max_depth(2)
                .into_iter()
                .filter_entry(|entry| !is_hidden_entry(entry))
            {
                let Ok(entry) = entry else { continue };
                if entry.file_type().is_file()
                    && entry
                        .file_name()
                        .to_str()
                        .is_some_and(|name| manifest_kind(name).is_some())
                {
                    if let Some(parent) = entry.path().parent() {
                        project_dirs.insert(parent.to_path_buf());
                    }
                }
            }
        }
        let mut current = Some(start_dir.as_path());
        while let Some(dir) = current {
            if !dir.starts_with(root) {
                break;
            }
            if std::fs::read_dir(dir).ok().is_some_and(|entries| {
                entries.filter_map(Result::ok).any(|entry| {
                    entry
                        .file_type()
                        .map(|kind| kind.is_file())
                        .unwrap_or(false)
                        && entry
                            .file_name()
                            .to_str()
                            .is_some_and(|name| manifest_kind(name).is_some())
                })
            }) {
                project_dirs.insert(dir.to_path_buf());
            }
            if dir == root {
                break;
            }
            current = dir.parent();
        }
    }
    let root_id = db.root_id_for_folder(folder_id)?;
    let mut synced = 0u64;
    for project_dir in project_dirs {
        let Some(relative_dir) = normalized_relative(&project_dir, root) else {
            continue;
        };
        let manifest = std::fs::read_dir(&project_dir)
            .ok()
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .filter(|entry| {
                entry
                    .file_type()
                    .map(|kind| kind.is_file())
                    .unwrap_or(false)
            })
            .filter_map(|entry| {
                let name = entry.file_name().to_string_lossy().to_string();
                manifest_kind(&name).map(|kind| (kind, entry.path()))
            })
            .min_by_key(|(kind, path)| (if *kind == "live2d" { 0 } else { 1 }, path.clone()));
        let Some((kind, manifest_path)) = manifest else {
            continue;
        };
        let name = project_dir
            .file_name()
            .map(|value| value.to_string_lossy().to_string())
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| relative_dir.clone());
        let members = collect_members(&project_dir);
        db.sync_project(
            root_id.as_deref(),
            &relative_dir,
            &manifest_path.to_string_lossy(),
            kind,
            &name,
            &members,
        )?;
        synced += 1;
    }
    Ok(synced)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, bytes: &[u8]) {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(path, bytes).unwrap();
    }

    #[test]
    fn detects_live2d_and_generic_projects_with_roles() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let model = root.join("characters").join("hero");
        write(&model.join("hero.model3.json"), b"{}");
        write(&model.join("hero.moc3"), b"moc");
        write(&model.join("textures").join("texture_00.png"), b"png");
        write(&model.join("motions").join("idle.motion3.json"), b"{}");
        write(&model.join("physics3.json"), b"{}");
        write(&model.join("expressions").join("smile.exp3.json"), b"{}");
        write(&model.join(".hidden").join("secret.png"), b"x");
        let generic = root.join("game");
        write(&generic.join("game.omera-project.json"), b"{}");
        write(&generic.join("cover.png"), b"png");

        let projects = detect_projects(root);
        assert_eq!(projects.len(), 2);
        let hero = projects
            .iter()
            .find(|project| project.kind == "live2d")
            .unwrap();
        assert_eq!(hero.relative_dir, "characters/hero");
        assert_eq!(hero.name, "hero");
        let roles: std::collections::HashMap<&str, &str> = hero
            .members
            .iter()
            .map(|member| (member.relative_path.as_str(), member.role.as_str()))
            .collect();
        assert_eq!(roles["hero.model3.json"], "manifest");
        assert_eq!(roles["hero.moc3"], "model");
        assert_eq!(roles["textures/texture_00.png"], "texture");
        assert_eq!(roles["motions/idle.motion3.json"], "motion");
        assert_eq!(roles["physics3.json"], "physics");
        assert_eq!(roles["expressions/smile.exp3.json"], "expression");
        assert!(!roles.contains_key(".hidden/secret.png"));
        let generic_project = projects
            .iter()
            .find(|project| project.kind == "generic")
            .unwrap();
        assert_eq!(generic_project.relative_dir, "game");
        assert_eq!(generic_project.members.len(), 2);
    }
}
