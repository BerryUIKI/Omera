//! Storage for explicit asset relations keyed by stable `asset_id` values.

use omera_domain::{FileRelation, RelationKind};
use rusqlite::{params, OptionalExtension};

use crate::{Database, DatabaseError};

/// Errors raised by relation mutations.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RelationError {
    #[error("asset {0} was not found")]
    AssetNotFound(String),
    #[error("an asset cannot be related to itself")]
    SelfRelation,
    #[error("a '{kind}' relation already exists between these assets")]
    Duplicate { kind: RelationKind },
    #[error("relation {0} was not found")]
    NotFound(i64),
    #[error("database error: {0}")]
    Database(String),
}

impl From<DatabaseError> for RelationError {
    fn from(error: DatabaseError) -> Self {
        Self::Database(error.to_string())
    }
}

fn map_relation(row: &rusqlite::Row<'_>) -> rusqlite::Result<FileRelation> {
    let kind_text: String = row.get(3)?;
    Ok(FileRelation {
        id: row.get(0)?,
        from_asset_id: row.get(1)?,
        to_asset_id: row.get(2)?,
        kind: RelationKind::parse(&kind_text).unwrap_or(RelationKind::Derived),
        note: row.get(4)?,
        created_at: row.get(5)?,
    })
}

impl Database {
    /// Whether an asset id currently exists in this library.
    pub fn asset_exists(&self, asset_id: &str) -> Result<bool, DatabaseError> {
        let found: Option<i64> = self
            .connection()
            .query_row(
                "SELECT 1 FROM files WHERE asset_id = ?1 LIMIT 1",
                [asset_id],
                |row| row.get(0),
            )
            .optional()?;
        Ok(found.is_some())
    }

    /// Create a directed relation between two assets. Duplicate relations are
    /// rejected by the unique constraint.
    pub fn create_relation(
        &self,
        from_asset_id: &str,
        to_asset_id: &str,
        kind: RelationKind,
        note: Option<&str>,
    ) -> Result<FileRelation, RelationError> {
        if from_asset_id == to_asset_id {
            return Err(RelationError::SelfRelation);
        }
        if !self.asset_exists(from_asset_id)? {
            return Err(RelationError::AssetNotFound(from_asset_id.to_string()));
        }
        if !self.asset_exists(to_asset_id)? {
            return Err(RelationError::AssetNotFound(to_asset_id.to_string()));
        }
        let note = note.map(str::trim).filter(|value| !value.is_empty());
        let result = self.connection().execute(
            "INSERT INTO file_relations (from_asset_id, to_asset_id, kind, note)
             VALUES (?1, ?2, ?3, ?4)",
            params![from_asset_id, to_asset_id, kind.as_str(), note],
        );
        match result {
            Ok(_) => {}
            Err(error) if error.to_string().contains("UNIQUE") => {
                return Err(RelationError::Duplicate { kind });
            }
            Err(error) => return Err(DatabaseError::from(error).into()),
        }
        let id = self.connection().last_insert_rowid();
        self.get_relation(id)?.ok_or(RelationError::NotFound(id))
    }

    /// One relation by row id.
    pub fn get_relation(&self, id: i64) -> Result<Option<FileRelation>, DatabaseError> {
        let mut stmt = self.connection().prepare_cached(
            "SELECT id, from_asset_id, to_asset_id, kind, note, created_at
             FROM file_relations WHERE id = ?1",
        )?;
        let mut rows = stmt.query([id])?;
        match rows.next()? {
            Some(row) => Ok(Some(map_relation(row)?)),
            None => Ok(None),
        }
    }

    /// Relations where the asset is either side (both outgoing and incoming).
    pub fn list_relations_for_asset(
        &self,
        asset_id: &str,
    ) -> Result<Vec<FileRelation>, DatabaseError> {
        let mut stmt = self.connection().prepare_cached(
            "SELECT id, from_asset_id, to_asset_id, kind, note, created_at
             FROM file_relations
             WHERE from_asset_id = ?1 OR to_asset_id = ?1
             ORDER BY kind ASC, id ASC",
        )?;
        let rows = stmt.query_map([asset_id], map_relation)?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(Into::into)
    }

    /// All relations in the library, ordered by id (portable manifests).
    pub fn list_all_relations(&self) -> Result<Vec<FileRelation>, DatabaseError> {
        let mut stmt = self.connection().prepare_cached(
            "SELECT id, from_asset_id, to_asset_id, kind, note, created_at
             FROM file_relations ORDER BY id ASC",
        )?;
        let rows = stmt.query_map([], map_relation)?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(Into::into)
    }

    /// Remove one relation by row id. Returns whether a row was deleted.
    pub fn delete_relation(&self, id: i64) -> Result<bool, DatabaseError> {
        let affected = self
            .connection()
            .execute("DELETE FROM file_relations WHERE id = ?1", [id])?;
        Ok(affected > 0)
    }

    /// Remove a specific relation edge. Returns whether a row was deleted.
    pub fn delete_relation_edge(
        &self,
        from_asset_id: &str,
        to_asset_id: &str,
        kind: RelationKind,
    ) -> Result<bool, DatabaseError> {
        let affected = self.connection().execute(
            "DELETE FROM file_relations
             WHERE from_asset_id = ?1 AND to_asset_id = ?2 AND kind = ?3",
            params![from_asset_id, to_asset_id, kind.as_str()],
        )?;
        Ok(affected > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use omera_domain::{Container, ImageFile};

    fn insert_file(db: &Database, path: &str) -> (i64, String) {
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
        let asset_id = db
            .file_asset_identities(&[id])
            .unwrap()
            .remove(&id)
            .unwrap()
            .asset_id
            .unwrap();
        (id, asset_id)
    }

    #[test]
    fn relations_are_unique_bidirectional_and_deletable() {
        let db = Database::connect_in_memory().unwrap();
        let (_a, asset_a) = insert_file(&db, "/lib/a.png");
        let (_b, asset_b) = insert_file(&db, "/lib/b.png");
        let relation = db
            .create_relation(
                &asset_a,
                &asset_b,
                RelationKind::Transparent,
                Some("cutout"),
            )
            .unwrap();
        assert_eq!(relation.kind, RelationKind::Transparent);
        assert_eq!(relation.note.as_deref(), Some("cutout"));

        let duplicate = db.create_relation(&asset_a, &asset_b, RelationKind::Transparent, None);
        assert!(matches!(duplicate, Err(RelationError::Duplicate { .. })));
        let self_relation = db.create_relation(&asset_a, &asset_a, RelationKind::Derived, None);
        assert_eq!(self_relation, Err(RelationError::SelfRelation));
        let missing = db.create_relation(&asset_a, "missing", RelationKind::Final, None);
        assert_eq!(
            missing,
            Err(RelationError::AssetNotFound("missing".to_string()))
        );

        // The reverse relation is a distinct edge; both appear for either asset.
        db.create_relation(&asset_b, &asset_a, RelationKind::Original, None)
            .unwrap();
        let for_a = db.list_relations_for_asset(&asset_a).unwrap();
        assert_eq!(for_a.len(), 2);
        let for_b = db.list_relations_for_asset(&asset_b).unwrap();
        assert_eq!(for_b.len(), 2);
        assert_eq!(db.list_all_relations().unwrap().len(), 2);

        assert!(db.delete_relation(relation.id).unwrap());
        assert!(!db.delete_relation(relation.id).unwrap());
        assert_eq!(db.list_relations_for_asset(&asset_a).unwrap().len(), 1);
        assert!(db
            .delete_relation_edge(&asset_b, &asset_a, RelationKind::Original)
            .unwrap());
        assert!(db.list_relations_for_asset(&asset_a).unwrap().is_empty());
    }
}
