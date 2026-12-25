//! Multi-file project assets (Live2D and generic project directories).
//!
//! A project is indexed as one asset with a stable `project_id` and
//! `asset_id`; `project_members` records each member file relative to the
//! project directory. Media members are linked by `file_id`, so moving or
//! rescanning the underlying files keeps the project intact.

use std::collections::HashMap;

use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{Database, DatabaseError};

/// One project member row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectMember {
    pub project_id: String,
    pub relative_path: String,
    pub path: String,
    pub role: String,
    pub size_bytes: i64,
    pub file_id: Option<i64>,
}

/// A project asset row plus its members.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectAsset {
    pub project_id: String,
    pub asset_id: String,
    pub root_id: Option<String>,
    pub relative_dir: String,
    pub manifest_path: String,
    pub kind: String,
    pub name: String,
    pub created_at: String,
    pub updated_at: String,
}

/// Lightweight project reference attached to member file DTOs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectRef {
    pub project_id: String,
    pub asset_id: String,
    pub kind: String,
    pub name: String,
    pub manifest_path: String,
    pub relative_dir: String,
    pub member_count: i64,
}

/// Member supplied by the scanner when syncing a detected project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectMemberDraft {
    pub relative_path: String,
    pub path: String,
    pub role: String,
    pub size_bytes: i64,
}

/// Result of one project sync during a scan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncedProject {
    pub project_id: String,
    pub asset_id: String,
    pub inserted: bool,
    pub member_count: usize,
}

fn map_project(row: &rusqlite::Row<'_>) -> rusqlite::Result<ProjectAsset> {
    Ok(ProjectAsset {
        project_id: row.get(0)?,
        asset_id: row.get(1)?,
        root_id: row.get(2)?,
        relative_dir: row.get(3)?,
        manifest_path: row.get(4)?,
        kind: row.get(5)?,
        name: row.get(6)?,
        created_at: row.get(7)?,
        updated_at: row.get(8)?,
    })
}

fn map_member(row: &rusqlite::Row<'_>) -> rusqlite::Result<ProjectMember> {
    Ok(ProjectMember {
        project_id: row.get(0)?,
        relative_path: row.get(1)?,
        path: row.get(2)?,
        role: row.get(3)?,
        size_bytes: row.get(4)?,
        file_id: row.get(5)?,
    })
}

const PROJECT_COLUMNS: &str =
    "project_id, asset_id, root_id, relative_dir, manifest_path, kind, name, created_at, updated_at";

impl Database {
    /// List every indexed project asset, ordered by name/path.
    pub fn list_projects(&self) -> Result<Vec<ProjectAsset>, DatabaseError> {
        let mut stmt = self.connection().prepare_cached(&format!(
            "SELECT {PROJECT_COLUMNS} FROM project_assets ORDER BY relative_dir ASC, project_id ASC"
        ))?;
        let rows = stmt.query_map([], map_project)?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(Into::into)
    }

    /// One project by stable project id.
    pub fn get_project(&self, project_id: &str) -> Result<Option<ProjectAsset>, DatabaseError> {
        let mut stmt = self.connection().prepare_cached(&format!(
            "SELECT {PROJECT_COLUMNS} FROM project_assets WHERE project_id = ?1"
        ))?;
        let mut rows = stmt.query([project_id])?;
        match rows.next()? {
            Some(row) => Ok(Some(map_project(row)?)),
            None => Ok(None),
        }
    }

    /// One project by its manifest path.
    pub fn find_project_by_manifest_path(
        &self,
        manifest_path: &str,
    ) -> Result<Option<ProjectAsset>, DatabaseError> {
        let mut stmt = self.connection().prepare_cached(&format!(
            "SELECT {PROJECT_COLUMNS} FROM project_assets WHERE manifest_path = ?1"
        ))?;
        let mut rows = stmt.query([manifest_path])?;
        match rows.next()? {
            Some(row) => Ok(Some(map_project(row)?)),
            None => Ok(None),
        }
    }

    /// One project by its stable project asset id.
    pub fn find_project_by_asset_id(
        &self,
        asset_id: &str,
    ) -> Result<Option<ProjectAsset>, DatabaseError> {
        let mut stmt = self.connection().prepare_cached(&format!(
            "SELECT {PROJECT_COLUMNS} FROM project_assets WHERE asset_id = ?1"
        ))?;
        let mut rows = stmt.query([asset_id])?;
        match rows.next()? {
            Some(row) => Ok(Some(map_project(row)?)),
            None => Ok(None),
        }
    }

    /// One project by its stable location `(root_id, relative_dir)`.
    pub fn find_project_by_location(
        &self,
        root_id: Option<&str>,
        relative_dir: &str,
    ) -> Result<Option<ProjectAsset>, DatabaseError> {
        let mut stmt = self.connection().prepare_cached(&format!(
            "SELECT {PROJECT_COLUMNS} FROM project_assets
             WHERE ((root_id IS NULL AND ?1 IS NULL) OR root_id = ?1)
               AND relative_dir = ?2"
        ))?;
        let mut rows = stmt.query(params![root_id, relative_dir])?;
        match rows.next()? {
            Some(row) => Ok(Some(map_project(row)?)),
            None => Ok(None),
        }
    }

    /// Members of a project ordered by relative path.
    pub fn list_project_members(
        &self,
        project_id: &str,
    ) -> Result<Vec<ProjectMember>, DatabaseError> {
        let mut stmt = self.connection().prepare_cached(
            "SELECT project_id, relative_path, path, role, size_bytes, file_id
             FROM project_members WHERE project_id = ?1 ORDER BY relative_path ASC",
        )?;
        let rows = stmt.query_map([project_id], map_member)?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(Into::into)
    }

    /// Projects a set of media file ids belong to, keyed by file id.
    pub fn project_refs_for_files(
        &self,
        file_ids: &[i64],
    ) -> Result<HashMap<i64, ProjectRef>, DatabaseError> {
        let mut result = HashMap::new();
        if file_ids.is_empty() {
            return Ok(result);
        }
        for chunk in file_ids.chunks(500) {
            let placeholders = vec!["?"; chunk.len()].join(",");
            let sql = format!(
                "SELECT pm.file_id, p.project_id, p.asset_id, p.kind, p.name, p.manifest_path,
                        p.relative_dir, (SELECT COUNT(*) FROM project_members c WHERE c.project_id = p.project_id)
                 FROM project_members pm
                 JOIN project_assets p ON p.project_id = pm.project_id
                 WHERE pm.file_id IN ({placeholders})"
            );
            let mut stmt = self.connection().prepare(&sql)?;
            let rows = stmt.query_map(rusqlite::params_from_iter(chunk.iter()), |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    ProjectRef {
                        project_id: row.get(1)?,
                        asset_id: row.get(2)?,
                        kind: row.get(3)?,
                        name: row.get(4)?,
                        manifest_path: row.get(5)?,
                        relative_dir: row.get(6)?,
                        member_count: row.get(7)?,
                    },
                ))
            })?;
            for row in rows {
                let (file_id, reference) = row?;
                result.insert(file_id, reference);
            }
        }
        Ok(result)
    }

    /// Index or refresh a detected project and its members.
    ///
    /// Identity is preserved by location `(root_id, relative_dir)` or manifest
    /// path, so rescans keep the same `project_id`/`asset_id`. Media members
    /// already linked by `file_id` keep their link; members no longer present
    /// in the directory are removed unless linked to a still-existing file row.
    pub fn sync_project(
        &self,
        root_id: Option<&str>,
        relative_dir: &str,
        manifest_path: &str,
        kind: &str,
        name: &str,
        members: &[ProjectMemberDraft],
    ) -> Result<SyncedProject, DatabaseError> {
        let existing = match self.find_project_by_location(root_id, relative_dir)? {
            Some(project) => Some(project),
            None => self.find_project_by_manifest_path(manifest_path)?,
        };
        let now = crate::db::utc_now_iso8601();
        let (project_id, asset_id, inserted) = match existing {
            Some(project) => {
                self.connection().execute(
                    "UPDATE project_assets
                     SET root_id = ?1, relative_dir = ?2, manifest_path = ?3, kind = ?4,
                         name = ?5, updated_at = ?6
                     WHERE project_id = ?7",
                    params![
                        root_id,
                        relative_dir,
                        manifest_path,
                        kind,
                        name,
                        now,
                        project.project_id
                    ],
                )?;
                (project.project_id, project.asset_id, false)
            }
            None => {
                let project_id = Uuid::new_v4().to_string();
                let asset_id = Uuid::new_v4().to_string();
                self.connection().execute(
                    "INSERT INTO project_assets
                     (project_id, asset_id, root_id, relative_dir, manifest_path, kind, name, created_at, updated_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8)",
                    params![
                        project_id,
                        asset_id,
                        root_id,
                        relative_dir,
                        manifest_path,
                        kind,
                        name,
                        now
                    ],
                )?;
                (project_id, asset_id, true)
            }
        };

        // Existing member rows by relative path (to preserve file_id links).
        let existing_members: Vec<ProjectMember> = self.list_project_members(&project_id)?;
        let mut existing_by_relative: HashMap<String, ProjectMember> = existing_members
            .into_iter()
            .map(|member| (member.relative_path.clone(), member))
            .collect();
        let mut seen = std::collections::HashSet::new();
        let tx = self.connection().unchecked_transaction()?;
        for member in members {
            seen.insert(member.relative_path.clone());
            let linked_file_id = existing_by_relative
                .remove(&member.relative_path)
                .and_then(|existing| existing.file_id)
                .or_else(|| {
                    self.connection()
                        .query_row(
                            "SELECT id FROM files WHERE path = ?1 LIMIT 1",
                            [member.path.as_str()],
                            |row| row.get::<_, i64>(0),
                        )
                        .optional()
                        .ok()
                        .flatten()
                });
            tx.execute(
                "INSERT INTO project_members (project_id, relative_path, path, role, size_bytes, file_id)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(project_id, relative_path) DO UPDATE SET
                     path = excluded.path,
                     role = excluded.role,
                     size_bytes = excluded.size_bytes,
                     file_id = coalesce(excluded.file_id, project_members.file_id)",
                params![
                    project_id,
                    member.relative_path,
                    member.path,
                    member.role,
                    member.size_bytes,
                    linked_file_id
                ],
            )?;
        }
        // Members no longer in the scanned directory: keep rows still linked
        // to an existing file row (member moves survive rescans); drop others.
        for (relative_path, member) in existing_by_relative {
            if seen.contains(&relative_path) {
                continue;
            }
            let keep = match member.file_id {
                Some(file_id) => self.get_file_by_id(file_id)?.is_some(),
                None => false,
            };
            if keep {
                if let Some(file) = member
                    .file_id
                    .and_then(|id| self.get_file_by_id(id).ok().flatten())
                {
                    tx.execute(
                        "UPDATE project_members SET path = ?1, size_bytes = ?2
                         WHERE project_id = ?3 AND relative_path = ?4",
                        params![file.path, file.size_bytes as i64, project_id, relative_path],
                    )?;
                }
            } else {
                tx.execute(
                    "DELETE FROM project_members WHERE project_id = ?1 AND relative_path = ?2",
                    params![project_id, relative_path],
                )?;
            }
        }
        tx.commit()?;
        let member_count = self.list_project_members(&project_id)?.len();
        Ok(SyncedProject {
            project_id,
            asset_id,
            inserted,
            member_count,
        })
    }

    /// Remove projects under a folder that no longer have a manifest on disk.
    pub fn prune_missing_projects(
        &self,
        root_id: Option<&str>,
        observed_project_ids: &[String],
    ) -> Result<u64, DatabaseError> {
        let existing: Vec<ProjectAsset> = self
            .list_projects()?
            .into_iter()
            .filter(|project| project.root_id.as_deref() == root_id)
            .collect();
        let mut removed = 0u64;
        for project in existing {
            if observed_project_ids.contains(&project.project_id) {
                continue;
            }
            if std::path::Path::new(&project.manifest_path).is_file() {
                continue;
            }
            removed += self.connection().execute(
                "DELETE FROM project_assets WHERE project_id = ?1",
                [project.project_id.as_str()],
            )? as u64;
        }
        Ok(removed)
    }

    /// Link an existing media file row to a project member by relative path.
    pub fn link_project_member_file(
        &self,
        project_id: &str,
        relative_path: &str,
        file_id: i64,
    ) -> Result<bool, DatabaseError> {
        let affected = self.connection().execute(
            "UPDATE project_members SET file_id = ?1 WHERE project_id = ?2 AND relative_path = ?3",
            params![file_id, project_id, relative_path],
        )?;
        Ok(affected > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft(relative: &str, role: &str, size: i64) -> ProjectMemberDraft {
        ProjectMemberDraft {
            relative_path: relative.to_string(),
            path: format!("/lib/model/{relative}"),
            role: role.to_string(),
            size_bytes: size,
        }
    }

    #[test]
    fn sync_project_preserves_identity_and_members_across_rescans() {
        let db = Database::connect_in_memory().unwrap();
        let first = db
            .sync_project(
                Some("root-1"),
                "model",
                "/lib/model/model.model3.json",
                "live2d",
                "model",
                &[
                    draft("model.model3.json", "manifest", 10),
                    draft("model.moc3", "model", 20),
                ],
            )
            .unwrap();
        assert!(first.inserted);
        assert_eq!(first.member_count, 2);

        // Rescan with an added texture keeps the same project/asset ids.
        let second = db
            .sync_project(
                Some("root-1"),
                "model",
                "/lib/model/model.model3.json",
                "live2d",
                "model",
                &[
                    draft("model.model3.json", "manifest", 10),
                    draft("model.moc3", "model", 20),
                    draft("texture_00.png", "texture", 30),
                ],
            )
            .unwrap();
        assert!(!second.inserted);
        assert_eq!(second.project_id, first.project_id);
        assert_eq!(second.asset_id, first.asset_id);
        assert_eq!(second.member_count, 3);

        let members = db.list_project_members(&first.project_id).unwrap();
        assert_eq!(members.len(), 3);
        assert!(members
            .iter()
            .any(|member| member.relative_path == "texture_00.png" && member.role == "texture"));

        // A manifest removed from disk can be pruned.
        let pruned = db
            .prune_missing_projects(Some("root-1"), std::slice::from_ref(&first.project_id))
            .unwrap();
        assert_eq!(pruned, 0);
        let pruned = db.prune_missing_projects(Some("root-1"), &[]).unwrap();
        assert_eq!(pruned, 1);
        assert!(db.list_projects().unwrap().is_empty());
    }
}
