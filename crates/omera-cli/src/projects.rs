//! M8+ multi-file project asset commands (`projects list` / `projects show`).
//!
//! Projects are detected by the scanner from project manifests and indexed as
//! one asset with stable `project_id`/`asset_id` and member files.

use std::collections::HashMap;

use omera_storage::projects::ProjectAsset;
use omera_storage::Database;
use serde_json::{json, Value};

use crate::args::{Command, GlobalOptions, ProjectShowArgs};
use crate::error::CliError;
use crate::library::resolve;

fn member_json(
    db: &Database,
    member: &omera_storage::projects::ProjectMember,
) -> Result<Value, CliError> {
    let file = match member.file_id {
        Some(file_id) => db.get_file_by_id(file_id)?,
        None => None,
    };
    Ok(json!({
        "relative_path": member.relative_path,
        "path": member.path,
        "role": member.role,
        "size_bytes": member.size_bytes,
        "file_id": member.file_id,
        "media_file": file.as_ref().map(|file| json!({
            "id": file.id,
            "container": file.container.id(),
            "is_nsfw": file.is_nsfw,
            "content_hash": file.content_hash,
            "missing_at": file.missing_at,
        })),
        "linked": file.is_some(),
        "exists_on_disk": std::path::Path::new(&member.path).is_file(),
    }))
}

fn project_json(db: &Database, project: &ProjectAsset) -> Result<Value, CliError> {
    let members = db.list_project_members(&project.project_id)?;
    let mut roles: HashMap<&str, usize> = HashMap::new();
    for member in &members {
        *roles.entry(member.role.as_str()).or_insert(0) += 1;
    }
    let mut entries = Vec::with_capacity(members.len());
    for member in &members {
        entries.push(member_json(db, member)?);
    }
    Ok(json!({
        "project_id": project.project_id,
        "asset_id": project.asset_id,
        "root_id": project.root_id,
        "relative_dir": project.relative_dir,
        "manifest_path": project.manifest_path,
        "kind": project.kind,
        "name": project.name,
        "created_at": project.created_at,
        "updated_at": project.updated_at,
        "member_count": entries.len(),
        "roles": roles,
        "members": entries,
    }))
}

fn normalize_path_for_match(path: &str) -> String {
    let stripped = path.strip_prefix(r"\\?\").unwrap_or(path);
    stripped
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_ascii_lowercase()
}

fn resolve_project(db: &Database, selector: &str) -> Result<ProjectAsset, CliError> {
    if let Some(project) = db.get_project(selector)? {
        return Ok(project);
    }
    if let Some(project) = db.find_project_by_asset_id(selector)? {
        return Ok(project);
    }
    if let Some(project) = db.find_project_by_manifest_path(selector)? {
        return Ok(project);
    }
    // Windows short names (RUNNER~1) vs long names (runneradmin) and differing
    // separators/case can make the same manifest path compare unequal. Fall
    // back to a canonicalized, case-insensitive path comparison.
    let selector_normalized = normalize_path_for_match(selector);
    let selector_canonical = std::fs::canonicalize(selector)
        .ok()
        .map(|path| normalize_path_for_match(&path.to_string_lossy()));
    for project in db.list_projects()? {
        if normalize_path_for_match(&project.manifest_path) == selector_normalized {
            return Ok(project);
        }
        if let Some(canonical) = &selector_canonical {
            if std::fs::canonicalize(&project.manifest_path)
                .ok()
                .map(|path| normalize_path_for_match(&path.to_string_lossy()))
                .as_deref()
                == Some(canonical.as_str())
            {
                return Ok(project);
            }
        }
    }
    Err(CliError::not_found(
        "project_not_found",
        format!("no project with id, asset id or manifest path '{selector}'"),
    ))
}

pub fn execute(global: &GlobalOptions, command: &Command) -> Result<Value, CliError> {
    match command {
        Command::ProjectsList => {
            let resolved = resolve(global)?;
            let db = resolved.open_read_only()?;
            let projects = db.list_projects()?;
            let mut entries = Vec::with_capacity(projects.len());
            for project in &projects {
                let members = db.list_project_members(&project.project_id)?;
                let linked = members
                    .iter()
                    .filter(|member| member.file_id.is_some())
                    .count();
                entries.push(json!({
                    "project_id": project.project_id,
                    "asset_id": project.asset_id,
                    "root_id": project.root_id,
                    "relative_dir": project.relative_dir,
                    "manifest_path": project.manifest_path,
                    "kind": project.kind,
                    "name": project.name,
                    "member_count": members.len(),
                    "linked_media_count": linked,
                }));
            }
            Ok(json!({
                "projects": entries,
                "total": entries.len(),
            }))
        }
        Command::ProjectShow(args) => project_show(global, args),
        _ => Err(CliError::usage("not a project command")),
    }
}

fn project_show(global: &GlobalOptions, args: &ProjectShowArgs) -> Result<Value, CliError> {
    let resolved = resolve(global)?;
    let db = resolved.open_read_only()?;
    let project = resolve_project(&db, &args.selector)?;
    project_json(&db, &project)
}
