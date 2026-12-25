//! Ordered SQL migrations.
//!
//! Each entry is applied inside a single transaction and advances
//! `PRAGMA user_version` by one. **Never reorder, edit, or remove an applied
//! migration** — append a new one instead. Deployed databases rely on this.

/// The ordered list of migrations. Index `i` migrates the schema from version
/// `i` to version `i + 1`.
pub const MIGRATIONS: &[&str] = &[
    // v1: foundation tables.
    r#"
    CREATE TABLE meta (
        key   TEXT PRIMARY KEY,
        value TEXT NOT NULL
    ) STRICT;
    "#,
    // v2: folder and file indexing.
    r#"
    CREATE TABLE folders (
        id        INTEGER PRIMARY KEY,
        path      TEXT NOT NULL UNIQUE,
        added_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
    ) STRICT;

    CREATE TABLE files (
        id          INTEGER PRIMARY KEY,
        folder_id   INTEGER NOT NULL REFERENCES folders(id) ON DELETE CASCADE,
        path        TEXT NOT NULL UNIQUE,
        container   TEXT NOT NULL,      -- stable Container id: png|jpg|webp|mp4
        size_bytes  INTEGER NOT NULL,
        modified_at INTEGER NOT NULL,   -- unix seconds; incremental-scan cache
        metadata    TEXT,               -- JSON ExtractedMetadata, NULL until extracted
        indexed_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
    ) STRICT;

    CREATE INDEX idx_files_folder ON files(folder_id);
    "#,
    // v3: ratings, aesthetics score, and browsing indexes.
    r#"
    ALTER TABLE files ADD COLUMN rating INTEGER;
    ALTER TABLE files ADD COLUMN aesthetic_score REAL;

    CREATE INDEX idx_files_modified ON files(modified_at);
    CREATE INDEX idx_files_rating ON files(rating);
    CREATE INDEX idx_files_aesthetic ON files(aesthetic_score);
    "#,
    // v4: albums, tags, favorites, and nsfw flag.
    r#"
    CREATE TABLE albums (
        id          INTEGER PRIMARY KEY,
        name        TEXT NOT NULL UNIQUE,
        description TEXT,
        created_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
    ) STRICT;

    CREATE TABLE album_files (
        album_id    INTEGER NOT NULL REFERENCES albums(id) ON DELETE CASCADE,
        file_id     INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
        added_at    TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
        PRIMARY KEY (album_id, file_id)
    ) STRICT;

    CREATE INDEX idx_album_files_file ON album_files(file_id);

    CREATE TABLE tags (
        id          INTEGER PRIMARY KEY,
        name        TEXT NOT NULL UNIQUE,
        color       TEXT,
        created_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
    ) STRICT;

    CREATE TABLE file_tags (
        file_id     INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
        tag_id      INTEGER NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
        PRIMARY KEY (file_id, tag_id)
    ) STRICT;

    CREATE INDEX idx_file_tags_tag ON file_tags(tag_id);

    ALTER TABLE files ADD COLUMN is_favorite INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE files ADD COLUMN is_nsfw INTEGER NOT NULL DEFAULT 0;

    CREATE INDEX idx_files_favorite ON files(is_favorite);
    CREATE INDEX idx_files_nsfw ON files(is_nsfw);
    "#,
    // v5: checkpoint model cache table.
    r#"
    CREATE TABLE model_cache (
        hash        TEXT PRIMARY KEY,
        name        TEXT NOT NULL,
        title       TEXT,
        sha256      TEXT,
        updated_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
    ) STRICT;

    CREATE INDEX idx_model_cache_name ON model_cache(name);
    "#,
    // v6: performance indexing for composite and size_bytes sorting.
    r#"
    CREATE INDEX IF NOT EXISTS idx_files_folder_modified ON files(folder_id, modified_at DESC);
    CREATE INDEX IF NOT EXISTS idx_files_size ON files(size_bytes DESC);
    "#,
    // v7: file embeddings table and index.
    r#"
    CREATE TABLE file_embeddings (
        file_id     INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
        model_id    TEXT NOT NULL,
        dimensions  INTEGER NOT NULL CHECK (dimensions > 0),
        embedding   BLOB NOT NULL,
        updated_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
        PRIMARY KEY (file_id, model_id)
    ) STRICT;

    CREATE INDEX idx_file_embeddings_model ON file_embeddings(model_id);
    "#,
    // v8: loras table for trigger words and catalog.
    r#"
    CREATE TABLE loras (
        id              INTEGER PRIMARY KEY,
        name            TEXT NOT NULL UNIQUE,
        hash            TEXT,
        trigger_words   TEXT NOT NULL,
        preview_url     TEXT,
        description     TEXT,
        weight_default  REAL NOT NULL DEFAULT 1.0,
        created_at      TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
        updated_at      TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
    ) STRICT;

    CREATE INDEX idx_loras_name ON loras(name);
    CREATE INDEX idx_loras_hash ON loras(hash);
    "#,
    // v9: multi-mode folders, image stacking, and pipeline cleanup queue.
    r#"
    ALTER TABLE folders ADD COLUMN folder_type TEXT NOT NULL DEFAULT 'link';
    ALTER TABLE folders ADD COLUMN source_path TEXT;
    ALTER TABLE folders ADD COLUMN ingest_action TEXT DEFAULT 'copy';
    ALTER TABLE folders ADD COLUMN grace_period_hours INTEGER DEFAULT 24;
    ALTER TABLE folders ADD COLUMN auto_harvest INTEGER NOT NULL DEFAULT 1;

    ALTER TABLE files ADD COLUMN stack_id TEXT;
    ALTER TABLE files ADD COLUMN stack_order INTEGER NOT NULL DEFAULT 0;

    CREATE INDEX IF NOT EXISTS idx_files_stack_id ON files(stack_id);
    CREATE INDEX IF NOT EXISTS idx_folders_type ON folders(folder_type);

    CREATE TABLE pipeline_cleanup_queue (
        id                  INTEGER PRIMARY KEY,
        source_file_path    TEXT NOT NULL UNIQUE,
        target_file_id      INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
        scheduled_delete_at INTEGER NOT NULL,
        created_at          INTEGER NOT NULL,
        status              TEXT NOT NULL DEFAULT 'pending'
    ) STRICT;

    CREATE INDEX idx_cleanup_schedule ON pipeline_cleanup_queue(scheduled_delete_at, status);
    "#,
    // v10: durable coalesced filesystem events for targeted reconciliation.
    r#"
    CREATE TABLE filesystem_change_journal (
        folder_id   INTEGER NOT NULL REFERENCES folders(id) ON DELETE CASCADE,
        path        TEXT NOT NULL,
        event_kind  TEXT NOT NULL,
        observed_at INTEGER NOT NULL,
        PRIMARY KEY (folder_id, path)
    ) STRICT;

    CREATE INDEX idx_filesystem_change_observed
        ON filesystem_change_journal(observed_at);
    "#,
    // v11: persistent thumbnail cache manifest for size tiers and LRU cleanup.
    r#"
    CREATE TABLE thumbnail_cache_entries (
        file_id          INTEGER NOT NULL,
        modified_at      INTEGER NOT NULL,
        max_edge         INTEGER NOT NULL,
        codec            TEXT NOT NULL,
        path             TEXT NOT NULL UNIQUE,
        size_bytes       INTEGER NOT NULL,
        last_accessed_at INTEGER NOT NULL,
        PRIMARY KEY (file_id, modified_at, max_edge, codec)
    ) STRICT;

    CREATE INDEX idx_thumbnail_cache_lru
        ON thumbnail_cache_entries(last_accessed_at, path);
    "#,
    // v12: keyset cursor indexes for high-capacity pagination.
    r#"
    CREATE INDEX IF NOT EXISTS idx_files_cursor_mtime ON files(modified_at DESC, id DESC);
    CREATE INDEX IF NOT EXISTS idx_files_cursor_size ON files(size_bytes DESC, id DESC);
    CREATE INDEX IF NOT EXISTS idx_files_cursor_rating ON files(rating DESC, id DESC);
    "#,
    // v13: cross-platform storage roots table for multi-workstation mapping.
    r#"
    CREATE TABLE storage_roots (
        root_uuid    TEXT PRIMARY KEY,
        display_name TEXT NOT NULL,
        root_type    TEXT NOT NULL DEFAULT 'local_mount',
        created_at   INTEGER NOT NULL,
        updated_at   INTEGER NOT NULL
    ) STRICT;
    "#,
    // v14: OCC versioning on files and change log journal for multi-user synchronization.
    r#"
    ALTER TABLE files ADD COLUMN version INTEGER NOT NULL DEFAULT 1;

    CREATE TABLE change_log (
        id           INTEGER PRIMARY KEY,
        event_type   TEXT NOT NULL,
        entity_id    INTEGER NOT NULL,
        secondary_id TEXT,
        client_id    TEXT NOT NULL,
        payload      TEXT,
        created_at   INTEGER NOT NULL
    ) STRICT;

    CREATE INDEX idx_change_log_sync ON change_log(id, client_id);
    "#,
    // v15: revision-aware inference failures do not starve later images.
    r#"
    CREATE TABLE embedding_failures (
        file_id INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
        model_id TEXT NOT NULL,
        modified_at INTEGER NOT NULL,
        error TEXT NOT NULL,
        PRIMARY KEY(file_id, model_id)
    ) STRICT;
    "#,
    // v16: Add source identity fields to pipeline_cleanup_queue for safe validation.
    r#"
    ALTER TABLE pipeline_cleanup_queue ADD COLUMN source_size_bytes INTEGER;
    ALTER TABLE pipeline_cleanup_queue ADD COLUMN source_hash TEXT;
    "#,
    // v17: stable cloud namespaces independent of folder names and local IDs.
    r#"
    CREATE TABLE cloud_sync_roots (
        folder_id       INTEGER PRIMARY KEY REFERENCES folders(id) ON DELETE CASCADE,
        root_uuid       TEXT NOT NULL UNIQUE,
        legacy_basename TEXT NOT NULL
    ) STRICT;
    "#,
    // v18: cached Civitai model lookups keyed by local model hash.
    r#"
    CREATE TABLE civitai_cache (
        hash        TEXT PRIMARY KEY,
        model_id    INTEGER NOT NULL,
        version_id  INTEGER NOT NULL,
        model_name  TEXT NOT NULL,
        payload     TEXT NOT NULL,
        checked_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
    ) STRICT;

    CREATE INDEX idx_civitai_cache_model ON civitai_cache(model_id);
    "#,
    // v19: derived motion score for video assets, measured by the WebView
    // decode path. Nullable with no default: NULL means "not measured yet".
    r#"
    ALTER TABLE files ADD COLUMN motion_score REAL;

    CREATE INDEX idx_files_motion_score ON files(motion_score);
    "#,
    // v20: library-continuity organization layer. Adds what the Eagle import,
    // Inbox, Smart Folders, folder tags and clipboard/drag ingest write:
    //
    // - `folders.parent_id` materializes Eagle's nested folder tree on top of
    //   the existing path-addressed folders. NULL is a top-level folder.
    // - `folders.inherit_tags` opts a folder into applying its `folder_tags`
    //   to items beneath it; off by default and never written into a linked
    //   folder on disk.
    // - `files.folder_id` becomes nullable: an imported, captured or dropped
    //   item with no destination has no folder and shows in the Inbox. The
    //   `ON DELETE SET NULL` replaces the old cascade so removing a folder no
    //   longer deletes the items it held; they become unfiled instead.
    //   SQLite cannot alter a foreign-key action in place, so `files` is
    //   rebuilt with the same columns and every index recreated.
    // - `files.notes` and `files.source_url` carry Eagle `annotation`/`url`.
    // - `files.content_hash` is the stored SHA-256 used by duplicate prompts
    //   on paste, drop and capture.
    // - `smart_folders` persists rule-based collections as a query string.
    r#"
    ALTER TABLE folders ADD COLUMN parent_id INTEGER REFERENCES folders(id) ON DELETE SET NULL;
    ALTER TABLE folders ADD COLUMN inherit_tags INTEGER NOT NULL DEFAULT 0;

    CREATE INDEX IF NOT EXISTS idx_folders_parent ON folders(parent_id);

    CREATE TABLE folder_tags (
        folder_id   INTEGER NOT NULL REFERENCES folders(id) ON DELETE CASCADE,
        tag_id      INTEGER NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
        created_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
        PRIMARY KEY (folder_id, tag_id)
    ) STRICT;

    CREATE INDEX idx_folder_tags_tag ON folder_tags(tag_id);

    CREATE TABLE smart_folders (
        id              INTEGER PRIMARY KEY,
        name            TEXT NOT NULL,
        query           TEXT NOT NULL,
        grammar_version INTEGER NOT NULL DEFAULT 1,
        sort_field      TEXT,
        sort_direction  TEXT,
        icon            TEXT,
        created_at      TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
        updated_at      TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
    ) STRICT;

    CREATE UNIQUE INDEX idx_smart_folders_name ON smart_folders(name);

    CREATE TABLE files_v20 (
        id              INTEGER PRIMARY KEY,
        folder_id       INTEGER REFERENCES folders(id) ON DELETE SET NULL,
        path            TEXT NOT NULL UNIQUE,
        container       TEXT NOT NULL,
        size_bytes      INTEGER NOT NULL,
        modified_at     INTEGER NOT NULL,
        metadata        TEXT,
        indexed_at      TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
        rating          INTEGER,
        aesthetic_score REAL,
        is_favorite     INTEGER NOT NULL DEFAULT 0,
        is_nsfw         INTEGER NOT NULL DEFAULT 0,
        stack_id        TEXT,
        stack_order     INTEGER NOT NULL DEFAULT 0,
        version         INTEGER NOT NULL DEFAULT 1,
        motion_score    REAL,
        notes           TEXT,
        source_url      TEXT,
        content_hash    TEXT
    ) STRICT;

    INSERT INTO files_v20 (
        id, folder_id, path, container, size_bytes, modified_at, metadata,
        indexed_at, rating, aesthetic_score, is_favorite, is_nsfw, stack_id,
        stack_order, version, motion_score
    )
    SELECT
        id, folder_id, path, container, size_bytes, modified_at, metadata,
        indexed_at, rating, aesthetic_score, is_favorite, is_nsfw, stack_id,
        stack_order, version, motion_score
    FROM files;

    DROP TABLE files;
    ALTER TABLE files_v20 RENAME TO files;

    CREATE INDEX idx_files_folder ON files(folder_id);
    CREATE INDEX idx_files_modified ON files(modified_at);
    CREATE INDEX idx_files_rating ON files(rating);
    CREATE INDEX idx_files_aesthetic ON files(aesthetic_score);
    CREATE INDEX idx_files_favorite ON files(is_favorite);
    CREATE INDEX idx_files_nsfw ON files(is_nsfw);
    CREATE INDEX idx_files_folder_modified ON files(folder_id, modified_at DESC);
    CREATE INDEX idx_files_size ON files(size_bytes DESC);
    CREATE INDEX idx_files_stack_id ON files(stack_id);
    CREATE INDEX idx_files_motion_score ON files(motion_score);
    CREATE INDEX idx_files_cursor_mtime ON files(modified_at DESC, id DESC);
    CREATE INDEX idx_files_cursor_size ON files(size_bytes DESC, id DESC);
    CREATE INDEX idx_files_cursor_rating ON files(rating DESC, id DESC);
    CREATE INDEX idx_files_content_hash ON files(content_hash) WHERE content_hash IS NOT NULL;
    "#,
    // v21: capture provenance. `source_url` and `content_hash` already exist
    // from v20 because import and clipboard ingest write them a release
    // earlier; this adds the capture-specific columns beside them.
    r#"
    ALTER TABLE files ADD COLUMN source_title TEXT;
    ALTER TABLE files ADD COLUMN captured_at TEXT;
    ALTER TABLE files ADD COLUMN capture_channel TEXT;

    CREATE INDEX IF NOT EXISTS idx_files_captured_at ON files(captured_at);

    CREATE TABLE capture_pairings (
        id           INTEGER PRIMARY KEY,
        token_ref    TEXT NOT NULL,
        created_at   TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
        revoked_at   TEXT,
        last_used_at TEXT
    ) STRICT;
    "#,
    // v22: embeddings are a derived cache of the decoded image. Drop them when
    // the source revision changes so a transformed, replaced or re-scanned file
    // cannot keep matching on a vector of its previous pixels. `get_unindexed_files`
    // then queues the file again; no application write path can miss this.
    r#"
    CREATE TRIGGER IF NOT EXISTS files_invalidate_embeddings
    AFTER UPDATE OF modified_at, size_bytes ON files
    FOR EACH ROW
    WHEN OLD.modified_at IS NOT NEW.modified_at
      OR OLD.size_bytes IS NOT NEW.size_bytes
    BEGIN
        DELETE FROM file_embeddings WHERE file_id = NEW.id;
    END;
    "#,
    // v23: missing-media retention. A file that disappears from its indexed
    // path is marked instead of deleted, preserving ratings, tags, albums,
    // stacks and notes for automatic recovery when the path returns. Regular
    // views filter `missing_at IS NULL`; the reserved system album groups the
    // marked rows until the user explicitly removes or relinks them.
    r#"
    ALTER TABLE files ADD COLUMN missing_at TEXT;

    CREATE INDEX idx_files_missing_at ON files(missing_at)
        WHERE missing_at IS NOT NULL;

    ALTER TABLE albums ADD COLUMN system_kind TEXT;

    CREATE UNIQUE INDEX idx_albums_system_kind ON albums(system_kind)
        WHERE system_kind IS NOT NULL;

    INSERT INTO albums (name, description, system_kind)
    SELECT '__omera_missing_media__', NULL, 'missing'
    WHERE NOT EXISTS (SELECT 1 FROM albums WHERE system_kind = 'missing');
    "#,
    // v24: CLI/MCP foundation. A per-library stable identity, per-root and
    // per-asset persistent identities (surviving rescans, renames and moves),
    // plus the persisted tables for background jobs, dry-run execution plans
    // and the file-operation journal. Existing rows are backfilled in place;
    // new rows receive identities from triggers so every insert path agrees.
    r#"
    INSERT OR IGNORE INTO meta (key, value)
    VALUES ('library_id', lower(hex(randomblob(4)) || '-' || hex(randomblob(2)) || '-4' || substr(hex(randomblob(2)), 2) || '-' || substr('89ab', 1 + (abs(random()) % 4), 1) || substr(hex(randomblob(2)), 2) || '-' || hex(randomblob(6))));

    ALTER TABLE folders ADD COLUMN root_id TEXT;
    UPDATE folders SET root_id = lower(hex(randomblob(4)) || '-' || hex(randomblob(2)) || '-4' || substr(hex(randomblob(2)), 2) || '-' || substr('89ab', 1 + (abs(random()) % 4), 1) || substr(hex(randomblob(2)), 2) || '-' || hex(randomblob(6))) WHERE root_id IS NULL;
    CREATE UNIQUE INDEX idx_folders_root_id ON folders(root_id);
    CREATE TRIGGER folders_assign_root_id
    AFTER INSERT ON folders
    FOR EACH ROW
    WHEN NEW.root_id IS NULL
    BEGIN
        UPDATE folders SET root_id = lower(hex(randomblob(4)) || '-' || hex(randomblob(2)) || '-4' || substr(hex(randomblob(2)), 2) || '-' || substr('89ab', 1 + (abs(random()) % 4), 1) || substr(hex(randomblob(2)), 2) || '-' || hex(randomblob(6)))
        WHERE id = NEW.id;
    END;

    ALTER TABLE files ADD COLUMN asset_id TEXT;
    UPDATE files SET asset_id = lower(hex(randomblob(4)) || '-' || hex(randomblob(2)) || '-4' || substr(hex(randomblob(2)), 2) || '-' || substr('89ab', 1 + (abs(random()) % 4), 1) || substr(hex(randomblob(2)), 2) || '-' || hex(randomblob(6))) WHERE asset_id IS NULL;
    CREATE UNIQUE INDEX idx_files_asset_id ON files(asset_id);
    CREATE TRIGGER files_assign_asset_id
    AFTER INSERT ON files
    FOR EACH ROW
    WHEN NEW.asset_id IS NULL
    BEGIN
        UPDATE files SET asset_id = lower(hex(randomblob(4)) || '-' || hex(randomblob(2)) || '-4' || substr(hex(randomblob(2)), 2) || '-' || substr('89ab', 1 + (abs(random()) % 4), 1) || substr(hex(randomblob(2)), 2) || '-' || hex(randomblob(6)))
        WHERE id = NEW.id;
    END;

    CREATE TABLE jobs (
        id                   TEXT PRIMARY KEY,
        job_type             TEXT NOT NULL,
        state                TEXT NOT NULL DEFAULT 'queued'
                             CHECK (state IN ('queued', 'running', 'succeeded', 'failed', 'cancelled', 'interrupted')),
        progress_json        TEXT,
        checkpoint_json      TEXT,
        required_permissions TEXT NOT NULL DEFAULT '[]',
        owner_pid            INTEGER,
        owner_started_at     INTEGER,
        created_at           TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
        updated_at           TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
        started_at           TEXT,
        finished_at          TEXT,
        error                TEXT
    ) STRICT;

    CREATE INDEX idx_jobs_state ON jobs(state);
    CREATE INDEX idx_jobs_created_at ON jobs(created_at);

    CREATE TABLE operation_plans (
        plan_id              TEXT PRIMARY KEY,
        operation            TEXT NOT NULL,
        library_id           TEXT,
        target_root_ids      TEXT NOT NULL DEFAULT '[]',
        target_dir           TEXT,
        params_hash          TEXT NOT NULL,
        params_json          TEXT,
        required_permissions TEXT NOT NULL DEFAULT '[]',
        matched              INTEGER NOT NULL,
        affected_ids         TEXT NOT NULL,
        items_json           TEXT NOT NULL,
        expires_at           INTEGER NOT NULL,
        created_at           TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
        used_at              TEXT
    ) STRICT;

    CREATE INDEX idx_operation_plans_expires_at ON operation_plans(expires_at);

    CREATE TABLE operation_journal (
        id            INTEGER PRIMARY KEY,
        operation     TEXT NOT NULL,
        plan_id       TEXT REFERENCES operation_plans(plan_id) ON DELETE SET NULL,
        state         TEXT NOT NULL,
        item_index    INTEGER NOT NULL DEFAULT 0,
        item_json     TEXT NOT NULL,
        expected_json TEXT,
        created_at    TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
        updated_at    TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
        finished_at   TEXT
    ) STRICT;

    CREATE INDEX idx_operation_journal_state ON operation_journal(state);
    "#,
    // v25: M4 background jobs. Run parameters, the library identity the job was
    // created against, a cooperative cancel flag and the final result are kept
    // on the job row so a detached worker can resume and report from the
    // persisted record alone.
    r#"
    ALTER TABLE jobs ADD COLUMN cancel_requested INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE jobs ADD COLUMN params_json TEXT;
    ALTER TABLE jobs ADD COLUMN result_json TEXT;
    ALTER TABLE jobs ADD COLUMN library_id TEXT;
    "#,
    // v26: M6 multi-device and Git LFS awareness. `files.storage_backend`
    // distinguishes locally indexed media from undownloaded Git LFS pointer
    // rows (whose `content_hash` is the pointer oid and whose
    // `remote_size_bytes` is the expected object size). `root_mappings` binds
    // a stable `root_id` to the local absolute directory on this device so the
    // same asset can be located by `(root_id, relative_path)` across Windows,
    // macOS and NAS mounts. Existing folders are backfilled in place.
    r#"
    ALTER TABLE files ADD COLUMN storage_backend TEXT NOT NULL DEFAULT 'local';
    ALTER TABLE files ADD COLUMN remote_size_bytes INTEGER;

    CREATE TABLE root_mappings (
        root_id    TEXT PRIMARY KEY,
        local_path TEXT NOT NULL,
        updated_at INTEGER NOT NULL
    ) STRICT;

    INSERT OR IGNORE INTO root_mappings (root_id, local_path, updated_at)
    SELECT root_id, path, CAST(strftime('%s', 'now') AS INTEGER)
    FROM folders WHERE root_id IS NOT NULL;
    "#,
    // v27: M7 explicit asset relations. Relations are keyed by stable
    // `asset_id` values so they survive rescans, renames and moves and can be
    // exported in cross-device manifests. Deleting an asset's relation rows is
    // explicit (the files table is never rewritten by relation changes).
    r#"
    CREATE TABLE file_relations (
        id             INTEGER PRIMARY KEY,
        from_asset_id  TEXT NOT NULL,
        to_asset_id    TEXT NOT NULL,
        kind           TEXT NOT NULL,
        note           TEXT,
        created_at     TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
        UNIQUE (from_asset_id, to_asset_id, kind)
    ) STRICT;

    CREATE INDEX idx_file_relations_from ON file_relations(from_asset_id);
    CREATE INDEX idx_file_relations_to ON file_relations(to_asset_id);
    "#,
    // v28: M7+ version management. Version groups collect historical
    // iterations of one asset, keyed by stable `asset_id` (the group id is the
    // anchor asset id). A partial unique index allows at most one final
    // version per group. Labels and the final marker survive rescans, moves
    // and manifest import.
    r#"
    CREATE TABLE asset_versions (
        asset_id    TEXT PRIMARY KEY,
        group_id    TEXT NOT NULL,
        label       TEXT,
        is_final    INTEGER NOT NULL DEFAULT 0,
        created_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
        updated_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
    ) STRICT;

    CREATE INDEX idx_asset_versions_group ON asset_versions(group_id);
    CREATE UNIQUE INDEX idx_asset_versions_final
        ON asset_versions(group_id) WHERE is_final = 1;
    "#,
    // v29: M8+ multi-file project assets. A project (for example a Live2D
    // model directory with `.model3.json`/`.moc3`, textures, motions and
    // physics) is indexed as one asset with a stable `project_id` and
    // `asset_id`; `project_members` records each member file (relative path,
    // role, size and linked media file id when the member is an indexed image
    // or video). Member rows linked by `file_id` survive moves and rescans.
    r#"
    CREATE TABLE project_assets (
        id              INTEGER PRIMARY KEY,
        project_id      TEXT NOT NULL UNIQUE,
        asset_id        TEXT NOT NULL UNIQUE,
        root_id         TEXT,
        relative_dir    TEXT NOT NULL,
        manifest_path   TEXT NOT NULL,
        kind            TEXT NOT NULL,
        name            TEXT NOT NULL,
        created_at      TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
        updated_at      TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
    ) STRICT;

    CREATE UNIQUE INDEX idx_project_assets_location
        ON project_assets(root_id, relative_dir) WHERE root_id IS NOT NULL;

    CREATE TABLE project_members (
        project_id    TEXT NOT NULL REFERENCES project_assets(project_id) ON DELETE CASCADE,
        relative_path TEXT NOT NULL,
        path          TEXT NOT NULL,
        role          TEXT NOT NULL DEFAULT 'other',
        size_bytes    INTEGER NOT NULL DEFAULT 0,
        file_id       INTEGER,
        PRIMARY KEY (project_id, relative_path)
    ) STRICT;

    CREATE INDEX idx_project_members_file ON project_members(file_id)
        WHERE file_id IS NOT NULL;
    "#,
    // v30: M8+ IP character taxonomy. Structured attributes alongside tags and
    // smart albums: each file can carry a character, costume, expression,
    // action and art style. Attributes are keyed by stable `asset_id` so they
    // survive rescans, moves and manifest import; `character_taxonomy` keeps a
    // per-library distinct value list for suggestions.
    r#"
    CREATE TABLE file_taxonomy (
        asset_id   TEXT PRIMARY KEY,
        character  TEXT,
        costume    TEXT,
        expression TEXT,
        action     TEXT,
        style      TEXT,
        updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
    ) STRICT;

    CREATE INDEX idx_file_taxonomy_character ON file_taxonomy(character) WHERE character IS NOT NULL;
    CREATE INDEX idx_file_taxonomy_style ON file_taxonomy(style) WHERE style IS NOT NULL;

    CREATE TABLE character_taxonomy (
        dimension  TEXT NOT NULL CHECK (dimension IN ('character', 'costume', 'expression', 'action', 'style')),
        value      TEXT NOT NULL COLLATE NOCASE,
        created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
        PRIMARY KEY (dimension, value)
    ) STRICT;
    "#,
];

/// The schema version the current code migrates databases to.
pub const LATEST_VERSION: i64 = MIGRATIONS.len() as i64;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Database;
    use rusqlite::Connection;

    #[test]
    fn cloud_root_migration_preserves_v16_library() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("library.db");
        {
            let conn = Connection::open(&path).unwrap();
            for migration in &MIGRATIONS[..16] {
                conn.execute_batch(migration).unwrap();
            }
            conn.pragma_update(None, "user_version", 16).unwrap();
            conn.execute_batch(
                "INSERT INTO meta VALUES ('fixture', 'preserved');
                 INSERT INTO folders(id, path) VALUES (42, '/a/outputs');
                 INSERT INTO files(id, folder_id, path, container, size_bytes, modified_at, rating)
                 VALUES (73, 42, '/a/outputs/image.png', 'png', 100, 20, 7);",
            )
            .unwrap();
        }
        let db = Database::connect(&path).unwrap();
        assert_eq!(db.user_version().unwrap(), LATEST_VERSION);
        assert_eq!(
            db.meta_get("fixture").unwrap().as_deref(),
            Some("preserved")
        );
        let record = db.get_file_by_id(73).unwrap().unwrap();
        assert_eq!(record.folder_id, Some(42));
        assert_eq!(record.rating, Some(7));
        let count: i64 = db
            .connection()
            .query_row("SELECT count(*) FROM cloud_sync_roots", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(count, 0); // No eager backfill or existing namespace switch.
        let integrity: String = db
            .connection()
            .query_row("PRAGMA integrity_check", [], |row| row.get(0))
            .unwrap();
        assert_eq!(integrity, "ok");
        assert!(db
            .connection()
            .prepare("PRAGMA foreign_key_check")
            .unwrap()
            .query([])
            .unwrap()
            .next()
            .unwrap()
            .is_none());
    }
}

#[cfg(test)]
mod cli_foundation_tests {
    use super::*;
    use crate::Database;
    use rusqlite::Connection;

    #[test]
    fn v24_backfills_and_assigns_asset_and_root_identities() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("omera.db");
        {
            let conn = Connection::open(&path).unwrap();
            for migration in &MIGRATIONS[..23] {
                conn.execute_batch(migration).unwrap();
            }
            conn.pragma_update(None, "user_version", 23).unwrap();
            conn.execute_batch(
                "INSERT INTO folders(id, path) VALUES (1, '/lib/one');
                 INSERT INTO files(id, folder_id, path, container, size_bytes, modified_at)
                 VALUES (10, 1, '/lib/one/a.png', 'png', 10, 20);",
            )
            .unwrap();
        }

        let db = Database::connect(&path).unwrap();
        assert_eq!(db.user_version().unwrap(), LATEST_VERSION);
        let library_id = db.meta_get("library_id").unwrap().unwrap();
        assert_eq!(library_id.len(), 36);

        let roots = db.folder_root_ids().unwrap();
        let root_id = roots.get(&1).unwrap();
        assert_eq!(root_id.len(), 36);

        let ids = db.file_asset_identities(&[10]).unwrap();
        let asset_id = ids[&10].asset_id.clone().unwrap();
        assert_eq!(asset_id.len(), 36);
        assert_eq!(ids[&10].root_id.as_deref(), Some(root_id.as_str()));

        // New rows receive identities from the triggers.
        db.connection()
            .execute_batch(
                "INSERT INTO folders(id, path) VALUES (2, '/lib/two');
                 INSERT INTO files(id, folder_id, path, container, size_bytes, modified_at)
                 VALUES (11, 2, '/lib/two/b.png', 'png', 11, 21);",
            )
            .unwrap();
        let roots = db.folder_root_ids().unwrap();
        assert_ne!(roots[&2], *root_id);
        let ids = db.file_asset_identities(&[10, 11]).unwrap();
        assert_ne!(ids[&10].asset_id, ids[&11].asset_id);
        assert!(ids[&11].asset_id.is_some());

        // Foundation tables exist.
        let tables: i64 = db
            .connection()
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name IN ('jobs', 'operation_plans', 'operation_journal')",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(tables, 3);
    }
}
