//! Storage for asset version groups (history, labels and final markers).
//!
//! Every version row is keyed by the stable `asset_id`; the group id is the
//! anchor asset id. At most one asset per group is marked final (enforced by
//! a partial unique index).

use rusqlite::params;

use crate::{Database, DatabaseError};

/// One asset's membership in a version group.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AssetVersion {
    /// Stable asset id of this version.
    pub asset_id: String,
    /// Version group id (the anchor asset id).
    pub group_id: String,
    /// Optional human label (e.g. "v2 sketch").
    pub label: Option<String>,
    /// Whether this asset is the group's final version.
    pub is_final: bool,
    /// Creation timestamp (ISO-8601 UTC).
    pub created_at: String,
    /// Last update timestamp (ISO-8601 UTC).
    pub updated_at: String,
}

/// Errors raised by version mutations.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum VersionError {
    #[error("asset {0} was not found")]
    AssetNotFound(String),
    #[error("an asset cannot be a version of itself")]
    SelfVersion,
    #[error("asset is already a version in group {0}")]
    AlreadyInGroup(String),
    #[error("asset is not a member of any version group")]
    NotInGroup(String),
    #[error("database error: {0}")]
    Database(String),
}

impl From<DatabaseError> for VersionError {
    fn from(error: DatabaseError) -> Self {
        Self::Database(error.to_string())
    }
}

impl From<rusqlite::Error> for VersionError {
    fn from(error: rusqlite::Error) -> Self {
        Self::Database(error.to_string())
    }
}

fn map_version(row: &rusqlite::Row<'_>) -> rusqlite::Result<AssetVersion> {
    let is_final: i64 = row.get(3)?;
    Ok(AssetVersion {
        asset_id: row.get(0)?,
        group_id: row.get(1)?,
        label: row.get(2)?,
        is_final: is_final != 0,
        created_at: row.get(4)?,
        updated_at: row.get(5)?,
    })
}

impl Database {
    /// Version membership for one asset, if any.
    pub fn get_asset_version(&self, asset_id: &str) -> Result<Option<AssetVersion>, DatabaseError> {
        let mut stmt = self.connection().prepare_cached(
            "SELECT asset_id, group_id, label, is_final, created_at, updated_at
             FROM asset_versions WHERE asset_id = ?1",
        )?;
        let mut rows = stmt.query([asset_id])?;
        match rows.next()? {
            Some(row) => Ok(Some(map_version(row)?)),
            None => Ok(None),
        }
    }

    /// All members of a version group, oldest first.
    pub fn list_asset_versions(&self, group_id: &str) -> Result<Vec<AssetVersion>, DatabaseError> {
        let mut stmt = self.connection().prepare_cached(
            "SELECT asset_id, group_id, label, is_final, created_at, updated_at
             FROM asset_versions WHERE group_id = ?1
             ORDER BY created_at ASC, asset_id ASC",
        )?;
        let rows = stmt.query_map([group_id], map_version)?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(Into::into)
    }

    /// Version rows for a bounded set of assets (manifest export).
    pub fn asset_versions_for(
        &self,
        asset_ids: &[String],
    ) -> Result<std::collections::HashMap<String, AssetVersion>, DatabaseError> {
        let mut result = std::collections::HashMap::new();
        if asset_ids.is_empty() {
            return Ok(result);
        }
        for chunk in asset_ids.chunks(500) {
            let placeholders = vec!["?"; chunk.len()].join(",");
            let sql = format!(
                "SELECT asset_id, group_id, label, is_final, created_at, updated_at
                 FROM asset_versions WHERE asset_id IN ({placeholders})"
            );
            let mut stmt = self.connection().prepare(&sql)?;
            let rows = stmt.query_map(rusqlite::params_from_iter(chunk.iter()), map_version)?;
            for row in rows {
                let version = row?;
                result.insert(version.asset_id.clone(), version);
            }
        }
        Ok(result)
    }

    /// Every final version marker in the library.
    pub fn list_final_versions(&self) -> Result<Vec<AssetVersion>, DatabaseError> {
        let mut stmt = self.connection().prepare_cached(
            "SELECT asset_id, group_id, label, is_final, created_at, updated_at
             FROM asset_versions WHERE is_final = 1 ORDER BY group_id ASC",
        )?;
        let rows = stmt.query_map([], map_version)?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(Into::into)
    }

    /// Add an asset to a version group anchored at `anchor_asset_id`.
    ///
    /// The anchor becomes a member (root) of its own group when it is not yet
    /// a member. Re-adding an existing member updates its label.
    pub fn add_asset_version(
        &self,
        anchor_asset_id: &str,
        asset_id: &str,
        label: Option<&str>,
    ) -> Result<AssetVersion, VersionError> {
        if anchor_asset_id == asset_id {
            return Err(VersionError::SelfVersion);
        }
        if !self.asset_exists(anchor_asset_id)? {
            return Err(VersionError::AssetNotFound(anchor_asset_id.to_string()));
        }
        if !self.asset_exists(asset_id)? {
            return Err(VersionError::AssetNotFound(asset_id.to_string()));
        }
        let label = label.map(str::trim).filter(|value| !value.is_empty());
        let anchor_version = self.get_asset_version(anchor_asset_id)?;
        let member_version = self.get_asset_version(asset_id)?;
        if let Some(existing) = &member_version {
            let compatible = anchor_version
                .as_ref()
                .is_some_and(|anchor| anchor.group_id == existing.group_id);
            if !compatible {
                // Do not create an anchor row when the member already belongs
                // to another group (or the anchor has no group yet).
                return Err(VersionError::AlreadyInGroup(existing.group_id.clone()));
            }
        }
        let group_id = match anchor_version {
            Some(existing) => existing.group_id,
            None => {
                self.connection().execute(
                    "INSERT INTO asset_versions (asset_id, group_id) VALUES (?1, ?1)",
                    [anchor_asset_id],
                )?;
                anchor_asset_id.to_string()
            }
        };
        if member_version.is_some() {
            self.connection().execute(
                "UPDATE asset_versions SET label = ?1, updated_at = strftime('%Y-%m-%dT%H:%M:%fZ','now')
                 WHERE asset_id = ?2",
                params![label, asset_id],
            )?;
        } else {
            self.connection().execute(
                "INSERT INTO asset_versions (asset_id, group_id, label) VALUES (?1, ?2, ?3)",
                params![asset_id, group_id, label],
            )?;
        }
        self.get_asset_version(asset_id)?
            .ok_or_else(|| VersionError::Database("version row missing after write".into()))
    }

    /// Mark an asset as the final version of its group.
    ///
    /// An asset outside any group becomes a single-member group (its own
    /// group id). The previous final marker in the group is cleared.
    pub fn mark_final_version(&self, asset_id: &str) -> Result<AssetVersion, VersionError> {
        if !self.asset_exists(asset_id)? {
            return Err(VersionError::AssetNotFound(asset_id.to_string()));
        }
        if self.get_asset_version(asset_id)?.is_none() {
            self.connection().execute(
                "INSERT INTO asset_versions (asset_id, group_id) VALUES (?1, ?1)",
                [asset_id],
            )?;
        }
        let version = self
            .get_asset_version(asset_id)?
            .ok_or_else(|| VersionError::Database("version row missing".into()))?;
        let tx = self.connection().unchecked_transaction()?;
        tx.execute(
            "UPDATE asset_versions
             SET is_final = 0, updated_at = strftime('%Y-%m-%dT%H:%M:%fZ','now')
             WHERE group_id = ?1 AND is_final = 1 AND asset_id != ?2",
            params![version.group_id, asset_id],
        )?;
        tx.execute(
            "UPDATE asset_versions
             SET is_final = 1, updated_at = strftime('%Y-%m-%dT%H:%M:%fZ','now')
             WHERE asset_id = ?1",
            [asset_id],
        )?;
        tx.commit()?;
        self.get_asset_version(asset_id)?
            .ok_or_else(|| VersionError::Database("version row missing after mark".into()))
    }

    /// Clear the final marker on an asset (it stays a group member).
    pub fn unmark_final_version(&self, asset_id: &str) -> Result<bool, VersionError> {
        let affected = self.connection().execute(
            "UPDATE asset_versions
             SET is_final = 0, updated_at = strftime('%Y-%m-%dT%H:%M:%fZ','now')
             WHERE asset_id = ?1 AND is_final = 1",
            [asset_id],
        )?;
        Ok(affected > 0)
    }

    /// Remove an asset from its version group. The group's other members stay.
    pub fn remove_asset_version(&self, asset_id: &str) -> Result<bool, DatabaseError> {
        let affected = self
            .connection()
            .execute("DELETE FROM asset_versions WHERE asset_id = ?1", [asset_id])?;
        Ok(affected > 0)
    }

    /// Restore version rows from a portable manifest when the asset and its
    /// group anchor (if different) exist locally. Returns (restored, skipped).
    pub fn import_asset_versions(
        &self,
        rows: &[AssetVersion],
        dry_run: bool,
    ) -> Result<(usize, usize), DatabaseError> {
        let mut restored = 0usize;
        let mut skipped = 0usize;
        for row in rows {
            if row.asset_id == row.group_id {
                if !self.asset_exists(&row.asset_id)? {
                    skipped += 1;
                    continue;
                }
            } else if !self.asset_exists(&row.asset_id)? || !self.asset_exists(&row.group_id)? {
                skipped += 1;
                continue;
            }
            if dry_run {
                restored += 1;
                continue;
            }
            let label = row
                .label
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty());
            let result = self.connection().execute(
                "INSERT INTO asset_versions (asset_id, group_id, label, is_final)
                 VALUES (?1, ?2, ?3, 0)
                 ON CONFLICT(asset_id) DO UPDATE SET
                     label = coalesce(excluded.label, asset_versions.label),
                     updated_at = strftime('%Y-%m-%dT%H:%M:%fZ','now')",
                params![row.asset_id, row.group_id, label],
            );
            match result {
                Ok(_) => restored += 1,
                Err(_) => skipped += 1,
            }
        }
        // Apply final markers after memberships so the partial unique index
        // never collides with a previously imported final in the same group.
        if !dry_run {
            for row in rows {
                if !row.is_final {
                    continue;
                }
                let _ = self.mark_final_version(&row.asset_id);
            }
        }
        Ok((restored, skipped))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use omera_domain::{Container, ImageFile};

    fn insert_asset(db: &Database, path: &str) -> String {
        let id = db
            .upsert_file(&ImageFile {
                id: None,
                folder_id: None,
                path: path.to_string(),
                size_bytes: 1,
                modified_at: 1,
                container: Container::Png,
                metadata: None,
                rating: None,
                aesthetic_score: None,
                motion_score: None,
                is_favorite: false,
                is_nsfw: false,
                stack_id: None,
                stack_order: 0,
                notes: None,
                source_url: None,
                content_hash: None,
                source_title: None,
                captured_at: None,
                capture_channel: None,
                missing_at: None,
            })
            .unwrap();
        db.file_asset_identities(&[id])
            .unwrap()
            .remove(&id)
            .unwrap()
            .asset_id
            .unwrap()
    }

    #[test]
    fn version_groups_final_marker_and_removal() {
        let db = Database::connect_in_memory().unwrap();
        let anchor = insert_asset(&db, "/lib/v1.png");
        let second = insert_asset(&db, "/lib/v2.png");
        let third = insert_asset(&db, "/lib/v3.png");

        let root = db
            .add_asset_version(&anchor, &second, Some("v2 sketch"))
            .unwrap();
        assert_eq!(root.group_id, anchor);
        assert_eq!(root.label.as_deref(), Some("v2 sketch"));
        assert!(!root.is_final);
        // Anchor is a member of its own group.
        let anchor_row = db.get_asset_version(&anchor).unwrap().unwrap();
        assert_eq!(anchor_row.group_id, anchor);
        // Re-adding updates the label.
        let relabeled = db
            .add_asset_version(&anchor, &second, Some("v2 final sketch"))
            .unwrap();
        assert_eq!(relabeled.label.as_deref(), Some("v2 final sketch"));

        // A different anchor cannot steal an existing member, and a failed
        // add leaves no stray anchor membership behind.
        let other_anchor = insert_asset(&db, "/lib/other.png");
        assert!(matches!(
            db.add_asset_version(&other_anchor, &second, None),
            Err(VersionError::AlreadyInGroup(_))
        ));
        assert!(db.get_asset_version(&other_anchor).unwrap().is_none());
        assert!(matches!(
            db.add_asset_version(&anchor, &anchor, None),
            Err(VersionError::SelfVersion)
        ));
        assert!(matches!(
            db.add_asset_version(&anchor, "missing", None),
            Err(VersionError::AssetNotFound(_))
        ));

        db.add_asset_version(&anchor, &third, Some("v3")).unwrap();
        let members = db.list_asset_versions(&anchor).unwrap();
        assert_eq!(members.len(), 3);

        let final_second = db.mark_final_version(&second).unwrap();
        assert!(final_second.is_final);
        assert_eq!(db.list_final_versions().unwrap().len(), 1);
        let final_third = db.mark_final_version(&third).unwrap();
        assert!(final_third.is_final);
        assert!(!db.get_asset_version(&second).unwrap().unwrap().is_final);
        let finals = db.list_final_versions().unwrap();
        assert_eq!(finals.len(), 1);
        assert_eq!(finals[0].asset_id, third);

        // Marking final on a lone asset creates a single-member group.
        let lone = insert_asset(&db, "/lib/lone.png");
        let lone_final = db.mark_final_version(&lone).unwrap();
        assert_eq!(lone_final.group_id, lone);
        assert!(lone_final.is_final);

        assert!(db.unmark_final_version(&third).unwrap());
        assert!(!db.unmark_final_version(&third).unwrap());
        assert!(db.remove_asset_version(&second).unwrap());
        assert!(!db.remove_asset_version(&second).unwrap());
        assert_eq!(db.list_asset_versions(&anchor).unwrap().len(), 2);
    }

    #[test]
    fn manifest_import_restores_versions_idempotently() {
        let db = Database::connect_in_memory().unwrap();
        let anchor = insert_asset(&db, "/lib/a.png");
        let second = insert_asset(&db, "/lib/b.png");
        db.add_asset_version(&anchor, &second, Some("v2")).unwrap();
        db.mark_final_version(&second).unwrap();
        let rows: Vec<AssetVersion> = db.list_asset_versions(&anchor).unwrap();
        assert_eq!(rows.len(), 2);

        // Importing into the same library keeps existing rows and markers.
        let (restored, skipped) = db.import_asset_versions(&rows, false).unwrap();
        assert_eq!(restored, 2);
        assert_eq!(skipped, 0);
        assert!(db.get_asset_version(&second).unwrap().unwrap().is_final);

        let (would, _) = db.import_asset_versions(&rows, true).unwrap();
        assert_eq!(would, 2);
        // Unknown assets are skipped.
        let unknown = vec![AssetVersion {
            asset_id: "missing".into(),
            group_id: "missing".into(),
            label: None,
            is_final: false,
            created_at: String::new(),
            updated_at: String::new(),
        }];
        let (restored, skipped) = db.import_asset_versions(&unknown, false).unwrap();
        assert_eq!((restored, skipped), (0, 1));
    }
}
