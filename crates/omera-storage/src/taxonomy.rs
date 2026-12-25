//! Storage for structured IP character taxonomy attributes.
//!
//! Attributes are keyed by stable `asset_id`, so they survive rescans, moves
//! and cross-device manifest import. `character_taxonomy` keeps the distinct
//! values per dimension for suggestions.

use std::collections::HashMap;

use omera_domain::{AssetTaxonomy, TaxonomyDimension, TaxonomyValue};
use rusqlite::params;

use crate::{Database, DatabaseError};

fn row_to_taxonomy(row: &rusqlite::Row<'_>) -> rusqlite::Result<AssetTaxonomy> {
    Ok(AssetTaxonomy {
        asset_id: row.get(0)?,
        character: row.get(1)?,
        costume: row.get(2)?,
        expression: row.get(3)?,
        action: row.get(4)?,
        style: row.get(5)?,
        updated_at: row.get(6)?,
    })
}

const TAXONOMY_COLUMNS: &str =
    "asset_id, character, costume, expression, action, style, updated_at";

impl Database {
    /// Taxonomy attributes for one asset, if any are stored.
    pub fn get_taxonomy(&self, asset_id: &str) -> Result<Option<AssetTaxonomy>, DatabaseError> {
        let mut stmt = self.connection().prepare_cached(&format!(
            "SELECT {TAXONOMY_COLUMNS} FROM file_taxonomy WHERE asset_id = ?1"
        ))?;
        let mut rows = stmt.query([asset_id])?;
        match rows.next()? {
            Some(row) => Ok(Some(row_to_taxonomy(row)?)),
            None => Ok(None),
        }
    }

    /// Taxonomy attributes for a bounded set of assets, keyed by asset id.
    pub fn taxonomies_for(
        &self,
        asset_ids: &[String],
    ) -> Result<HashMap<String, AssetTaxonomy>, DatabaseError> {
        let mut result = HashMap::new();
        for chunk in asset_ids.chunks(500) {
            let placeholders = vec!["?"; chunk.len()].join(",");
            let sql = format!(
                "SELECT {TAXONOMY_COLUMNS} FROM file_taxonomy WHERE asset_id IN ({placeholders})"
            );
            let mut stmt = self.connection().prepare(&sql)?;
            let rows = stmt.query_map(rusqlite::params_from_iter(chunk.iter()), row_to_taxonomy)?;
            for row in rows {
                let taxonomy = row?;
                result.insert(taxonomy.asset_id.clone(), taxonomy);
            }
        }
        Ok(result)
    }

    /// Update one taxonomy dimension for an asset, recording the value in the
    /// distinct-value suggestion list. Blank values clear the dimension.
    pub fn set_taxonomy_dimension(
        &self,
        asset_id: &str,
        dimension: TaxonomyDimension,
        value: Option<&str>,
    ) -> Result<Option<AssetTaxonomy>, DatabaseError> {
        if !self.asset_exists(asset_id)? {
            return Err(DatabaseError::FileNotFound(0));
        }
        let normalized = value
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        let column = dimension.as_str();
        // `column` comes from the closed TaxonomyDimension enum, never input.
        self.connection().execute(
            &format!(
                "INSERT INTO file_taxonomy (asset_id, {column})
                 VALUES (?1, ?2)
                 ON CONFLICT(asset_id) DO UPDATE SET
                     {column} = excluded.{column},
                     updated_at = strftime('%Y-%m-%dT%H:%M:%fZ','now')",
            ),
            params![asset_id, normalized],
        )?;
        if let Some(value) = &normalized {
            self.record_taxonomy_value(dimension, value)?;
        }
        let taxonomy = self.get_taxonomy(asset_id)?;
        match taxonomy {
            Some(taxonomy) if taxonomy.is_empty() => {
                self.connection()
                    .execute("DELETE FROM file_taxonomy WHERE asset_id = ?1", [asset_id])?;
                Ok(None)
            }
            other => Ok(other),
        }
    }

    /// Record a taxonomy value in the suggestion table.
    pub fn record_taxonomy_value(
        &self,
        dimension: TaxonomyDimension,
        value: &str,
    ) -> Result<(), DatabaseError> {
        let trimmed = value.trim();
        if trimmed.is_empty() {
            return Ok(());
        }
        self.connection().execute(
            "INSERT OR IGNORE INTO character_taxonomy (dimension, value) VALUES (?1, ?2)",
            params![dimension.as_str(), trimmed],
        )?;
        Ok(())
    }

    /// Distinct taxonomy values with file counts, optionally filtered to one
    /// dimension. Values match case-insensitively but are reported as stored.
    pub fn list_taxonomy_values(
        &self,
        dimension: Option<TaxonomyDimension>,
    ) -> Result<Vec<TaxonomyValue>, DatabaseError> {
        let mut values = Vec::new();
        for current in TaxonomyDimension::ALL {
            if dimension.is_some_and(|wanted| wanted != current) {
                continue;
            }
            let column = current.as_str();
            let sql = format!(
                "SELECT t.value, COUNT(f.asset_id)
                 FROM file_taxonomy f
                 JOIN character_taxonomy t
                   ON t.dimension = '{column}' AND t.value = f.{column} COLLATE NOCASE
                 WHERE f.{column} IS NOT NULL AND trim(f.{column}) != ''
                 GROUP BY t.value
                 ORDER BY COUNT(f.asset_id) DESC, t.value ASC"
            );
            let mut stmt = self.connection().prepare(&sql)?;
            let rows = stmt.query_map([], |row| {
                Ok(TaxonomyValue {
                    dimension: current,
                    value: row.get(0)?,
                    count: row.get(1)?,
                })
            })?;
            for row in rows {
                values.push(row?);
            }
            // Values stored on files but not yet in the suggestion table.
            let missing_sql = format!(
                "SELECT f.{column}, COUNT(*)
                 FROM file_taxonomy f
                 WHERE f.{column} IS NOT NULL AND trim(f.{column}) != ''
                   AND NOT EXISTS (
                       SELECT 1 FROM character_taxonomy t
                       WHERE t.dimension = '{column}' AND t.value = f.{column} COLLATE NOCASE
                   )
                 GROUP BY f.{column} COLLATE NOCASE
                 ORDER BY COUNT(*) DESC, f.{column} ASC"
            );
            let mut missing_stmt = self.connection().prepare(&missing_sql)?;
            let missing_rows = missing_stmt.query_map([], |row| {
                Ok(TaxonomyValue {
                    dimension: current,
                    value: row.get(0)?,
                    count: row.get(1)?,
                })
            })?;
            for row in missing_rows {
                values.push(row?);
            }
        }
        Ok(values)
    }

    /// Taxonomy rows for manifest export, keyed by asset id.
    pub fn taxonomies_for_manifest(
        &self,
        asset_ids: &[String],
    ) -> Result<Vec<AssetTaxonomy>, DatabaseError> {
        let mut rows: Vec<AssetTaxonomy> = self
            .taxonomies_for(asset_ids)?
            .into_values()
            .filter(|taxonomy| !taxonomy.is_empty())
            .collect();
        rows.sort_by(|left, right| left.asset_id.cmp(&right.asset_id));
        Ok(rows)
    }

    /// Restore taxonomy rows from a portable manifest when the asset exists.
    /// Returns (restored, skipped).
    pub fn import_taxonomies(
        &self,
        rows: &[AssetTaxonomy],
        dry_run: bool,
    ) -> Result<(usize, usize), DatabaseError> {
        let mut restored = 0usize;
        let mut skipped = 0usize;
        for row in rows {
            if !self.asset_exists(&row.asset_id)? {
                skipped += 1;
                continue;
            }
            if dry_run {
                restored += 1;
                continue;
            }
            for dimension in TaxonomyDimension::ALL {
                let value = row.get(dimension);
                if value.is_some() {
                    self.set_taxonomy_dimension(&row.asset_id, dimension, value)?;
                } else if self.get_taxonomy(&row.asset_id)?.is_some() {
                    // Existing local values are preserved when the manifest
                    // leaves a dimension empty.
                }
            }
            restored += 1;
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
    fn taxonomy_set_clear_counts_and_manifest_roundtrip() {
        let db = Database::connect_in_memory().unwrap();
        let first = insert_asset(&db, "/lib/a.png");
        let second = insert_asset(&db, "/lib/b.png");
        let third = insert_asset(&db, "/lib/c.png");

        db.set_taxonomy_dimension(&first, TaxonomyDimension::Character, Some("Miku"))
            .unwrap();
        db.set_taxonomy_dimension(&first, TaxonomyDimension::Style, Some("anime"))
            .unwrap();
        db.set_taxonomy_dimension(&second, TaxonomyDimension::Character, Some("miku"))
            .unwrap();
        db.set_taxonomy_dimension(&third, TaxonomyDimension::Costume, Some("kimono"))
            .unwrap();

        let taxonomy = db.get_taxonomy(&first).unwrap().unwrap();
        assert_eq!(taxonomy.character.as_deref(), Some("Miku"));
        assert_eq!(taxonomy.style.as_deref(), Some("anime"));
        assert_eq!(taxonomy.filled_count(), 2);

        let characters = db
            .list_taxonomy_values(Some(TaxonomyDimension::Character))
            .unwrap();
        assert_eq!(characters.len(), 1);
        assert_eq!(characters[0].value, "Miku");
        assert_eq!(characters[0].count, 2);
        let all = db.list_taxonomy_values(None).unwrap();
        assert!(all
            .iter()
            .any(|value| value.dimension == TaxonomyDimension::Costume && value.value == "kimono"));

        // Clearing the last dimension removes the row.
        db.set_taxonomy_dimension(&third, TaxonomyDimension::Costume, Some("  "))
            .unwrap();
        assert!(db.get_taxonomy(&third).unwrap().is_none());

        let manifest = db
            .taxonomies_for_manifest(&[first.clone(), second.clone(), third.clone()])
            .unwrap();
        assert_eq!(manifest.len(), 2);
        let (restored, skipped) = db.import_taxonomies(&manifest, false).unwrap();
        assert_eq!((restored, skipped), (2, 0));
        let unknown = AssetTaxonomy {
            asset_id: "missing".into(),
            character: Some("X".into()),
            ..Default::default()
        };
        let (restored, skipped) = db.import_taxonomies(&[unknown], false).unwrap();
        assert_eq!((restored, skipped), (0, 1));
    }
}
