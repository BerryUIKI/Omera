# CLI and MCP Access for AI Agents (RFC)

Status: **Final draft v4 for review** — not implemented yet.
Date: 2026-12-21
Scope: a local command-line interface and a Model Context Protocol (MCP) server
that let third-party AI agents (Claude Code, Codex, MCP clients, workflow
scripts) search, inspect, organize, import, preview and process an Omera
library. v4 incorporates the A-team review (read-only database access,
granular MCP permissions, library-scoped locks, job lifecycle, dry-run plans,
visual preview, asset identity) and the additional Omera capability
requirements (Git LFS awareness, asset relations and related product features,
Section 10).

## 1. Problem

Omera's library is only reachable through the desktop window. An AI agent
working with generated images (Claude Code, Codex, a coding or workflow agent,
an MCP client such as Claude Desktop) cannot:

- search the library by the same structured query grammar the app uses, or page
  through results;
- read prompt, model, sampler, LoRA and workflow metadata for a file;
- resolve a file ID to a path it can open, or find a file by path/name;
- list folders, tags, albums, models and library counts;
- organize the library (tags, albums, ratings, favorites, NSFW flags);
- scan a folder, import new images, move/trash/cull files and observe outcomes;
- run semantic search, auto-tagging, batch transforms or exports;
- look at images (thumbnails, contact sheets) while selecting assets.

Today the only external automation surface is the loopback capture endpoint,
which only accepts new images from the browser extension. The 205 Tauri IPC
commands are explicitly not network or external surfaces
(`docs/API_CONTRACTS.md`), and the capture endpoint's security model (loopback
only, pairing token in the OS credential store, opt-in) shows the shape a safe
external surface should take.

## 2. Goals

1. An agent can **discover** assets: search with the app's real query grammar
   and filters, page results, inspect metadata, resolve paths.
2. An agent can **see** assets: low-resolution thumbnails and numbered contact
   sheets for visual selection, behind an explicit permission.
3. An agent can **organize** assets with the same rules and stored data as the
   app: tags, albums, ratings, favorites, NSFW flag.
4. An agent can **bring assets in and act on files**: add folders, scan,
   import, move, trash, cull — through the same safety rules as the desktop
   app (linked-folder protection, sidecar preservation, per-item outcomes,
   dry-run plans, OS trash only).
5. An agent can **enrich and export** assets: semantic search and visual
   similarity, WD14 auto-tagging, model management, batch transforms, exports
   and manifests.
6. It works **locally and headlessly**: no network listener by default and no
   dependency on the desktop window being open. Scripts get predictable output
   (`--json`, stable exit codes, versioned schema); agents can use it either as
   a CLI (shell tool) or through the MCP server.
7. The MCP server is a curated facade over the same code path as the CLI; we
   do not mirror all 205 IPC commands one-for-one. It is least-privilege by
   default: only `read` is granted, and every other capability is an explicit
   permission.
8. It is **ready for multiple libraries and cross-device assets**: every
   command names the target library (implicitly the active one until the
   multi-library registry lands), and file DTOs carry stable asset identity
   fields from the start (Section 4.8).

## 3. Non-goals for the first generation

- Remote/network access to a library, multi-user auth, or cloud hosting.
- Arbitrary SQL or raw database access.
- Permanent deletion of files (trash only, matching the desktop app).
- Image generation, ComfyUI/WebUI orchestration, model training.
- Replacing or deprecating Tauri IPC for the desktop UI.
- Changing the app's existing safety semantics or file-operation rules.
- Implementing asset relations, version management, project files, IP
  character management or Git LFS transport inside this RFC; the contract
  reserves their fields and hooks (Section 10) and they ship under separate
  designs in M6+.

## 4. Proposed architecture

### 4.1 One crate, one binary, two fronts

A new workspace crate `crates/omera-cli` produces a binary `omera-cli`:

- `omera-cli <command> …` — human and script CLI, usable by any agent that can
  run shell commands (Claude Code, Codex, etc.).
- `omera-cli mcp` — MCP server over stdio (JSON-RPC 2.0), speaking only to
  stdout/stderr; logs go to stderr so stdout stays protocol-clean.

It depends on the existing core crates (`omera-domain`, `omera-storage`,
`omera-scan`, `omera-metadata`, `omera-clip`, `omera-tagger`) rather than on
Tauri. Business logic stays in the crates; the CLI is an adapter just like
`src-tauri`. Any logic currently living in `src-tauri/src/commands.rs` that the
CLI needs is moved down into the core crates and shared, not copy-pasted.

Why a separate binary: the desktop executable is named `omera` and is bundled
as a GUI app; a separate `omera-cli` can be shipped alongside it, invoked from
scripts, and registered as an MCP server without ambiguity.

### 4.2 Library resolution and multiple libraries

The CLI resolves the active library exactly like the app:

1. `--db <path>` (explicit SQLite file), else
2. `--library <name>` (named library; see below), else
3. `--data-dir <dir>` (OS app-data directory override), else
4. the standard OS app-data directory: `omera.db`, or the database recorded in
   `library-location.json` (same `omera_storage::library_location` logic as
   `active_database_path`).

Model directories (`<AppData>/models/wd14`, `<AppData>/models/clip`, …) are
resolved from the same app-data directory. Because libraries can live anywhere
after "set library directory", the active selection must be read from the
app-data directory, never guessed from CWD.

**Multiple libraries.** Omera will later support registering and switching
between multiple libraries (M6). The contract is designed for that from day
one:

- Every CLI command accepts an optional `--library <name|id>` selector; when
  omitted, the active library is used. A named library resolves through the
  library registry managed by the app; until it exists, the CLI accepts the
  active library plus `--db` paths, and `omera-cli libraries list` reports what
  is resolvable.
- Core CLI operations take a library handle rather than reading a global
  singleton, so one process or one MCP session can serve several libraries.
- `--data-dir` and model directories are treated per library where they
  differ, with the app-data directory as the shared default.
- Adding `libraries add/remove/switch` is additive and does not change existing
  contracts.
- For MCP, the library is a **security boundary**, not just a default: see
  Section 6.1.

`omera-cli info` prints the resolved library (name/ID when known), database
path, schema version, CLI/app version, model directories and whether the
desktop app appears to be running.

### 4.3 Access model and explicit database open modes

The CLI is **not** a client of the running desktop app. It opens the same
`omera.db` through `omera_storage` and calls the same core crates for file
operations and inference. The desktop app does not need to be running; nothing
in the CLI goes through Tauri IPC or a GUI IPC bridge.

The existing `Database::connect` is not safe to reuse blindly for read-only
work: it opens with `SQLITE_OPEN_READ_WRITE | SQLITE_OPEN_CREATE`, sets
persistent PRAGMAs (`journal_mode = WAL`, `synchronous`), and runs
`migrate()`. A search-only agent could therefore create a database or trigger
a migration. The storage crate must expose explicit modes:

```rust
Database::open_read_only(path) -> Result<Database, DatabaseError>
Database::open_read_write(path) -> Result<Database, DatabaseError>
```

**`open_read_only`**

- Opens with `SQLITE_OPEN_READ_ONLY` only (no `READ_WRITE`, no `CREATE`);
  missing file → `library_not_found`.
- Sets only connection-local PRAGMAs (`busy_timeout`, `cache_size`,
  `temp_store`, `query_only = ON`). It never changes `journal_mode`,
  `synchronous`, or any persistent setting.
- Never runs migrations. After reading `PRAGMA user_version`:
  - older than the CLI's `LATEST_VERSION` → `schema_upgrade_required` (exit
    code 5), telling the caller to open the library with the desktop app or a
    write-enabled CLI command;
  - newer → `schema_too_new` (exit code 5).
- No write statement can succeed; writes are rejected before reaching SQLite
  by the permission layer and by `query_only`.

**`open_read_write`**

- Opens an **existing** library (the CLI never creates a library implicitly;
  missing file → `library_not_found`), validates `user_version` (newer →
  `schema_too_new`), acquires the library operation lock (Section 4.4), and
  applies pending migrations inside a transaction before returning.
- Used only by commands/tools whose permission allows mutation. `--read-only`
  forces `open_read_only` and rejects write commands with `read_only`.

The desktop app keeps `connect` semantics. Read-only mode still permits
generating previews into the app's cache directory (Section 5.4), because that
does not mutate the library database or media.

### 4.4 Coherence, library-scoped locks and crash recovery

- **Writes are immediate and atomic.** CLI connections use a busy timeout and
  short transactions; the app already re-queries SQLite, so no in-memory state
  is authoritative.
- **Desktop refresh without restart.** The app's database connection checks
  SQLite's `PRAGMA data_version`, which changes only when a *different*
  connection commits. On window focus and on a short idle interval (about 3 s)
  the app compares the value and triggers its existing library refresh when it
  changed. No schema change and no polling of file content.
- **Locks are bound to the library, not the app-data directory.** The lock
  identity is derived from the canonicalized database path (plus platform file
  identity where available), not from `--data-dir`. The lock file lives in the
  OS temp directory keyed by a hash of that identity, so two processes using
  different `--data-dir` values against the same `omera.db` still share one
  lock, while different libraries proceed independently. It is an OS advisory
  file lock (released automatically if a process dies) with owner metadata
  (pid, start time, operation) for diagnostics. A busy lock yields exit code
  `4` (`operation_in_progress`).
- **One coordinator for all mutating work.** Migrations, restore/recovery,
  scans, imports, file operations, transforms/exports and background jobs take
  the same library lock. Reads do not take it. A pending restore or migration
  marker blocks CLI writes with a clear error rather than racing recovery.
- **Filesystem operations are not transactional.** SQLite transactions cannot
  roll back files that were already moved or trashed. Each mutating file
  operation writes an operation journal (per-item states: planned → applied →
  verified, with size/mtime/hash expectations). At the start of any mutating
  command, on desktop startup, and via `omera-cli recover [--dry-run]`, the
  journal is reconciled against the filesystem: verified items are finalized,
  interrupted items are rolled forward or compensated where the existing
  operation supports it, and unresolved items are reported per item. Batch
  operations are atomic per item, never as a whole; outcomes are always
  returned per item.

### 4.5 Job lifecycle

Long-running work (scan, import, embedding indexing, auto-tagging, batch
transform/export, model download) is a **job** with a persisted record in the
library database (new table via an append-only migration): id, type, state,
progress, checkpoint, owner, timestamps, error and permission domain.

- **Foreground by default** for interactive CLI use: progress on stderr,
  Ctrl-C cancels cooperatively between items.
- **`--detach`** runs the job in a background worker process that holds the
  library operation lock and survives CLI exit and MCP client disconnect. The
  command returns the job ID immediately.
- **MCP tools** that can run long return a job handle by default; an optional
  `wait` with a bounded timeout lets a client wait inline. Disconnecting the
  MCP client does not kill a detached job.
- States: `queued`, `running`, `succeeded`, `failed`, `cancelled`,
  `interrupted`. Cancellation is cooperative between items. A worker that dies
  leaves the job `interrupted` (detected by owner liveness); `jobs resume`
  restarts it from the last checkpoint where the job type is resumable.
- Resumability is declared per job type: scan (re-fingerprints, idempotent),
  embeddings index (skips already-indexed files), auto-tag (checkpointed),
  export/transform (skips verified outputs), import (duplicate detection makes
  re-run safe). Jobs that cannot checkpoint are marked restart-only and say so.
- CLI: `jobs list`, `jobs status <id>`, `jobs cancel <id>`, `jobs resume <id>`.
  MCP: `list_jobs`, `get_job`, `cancel_job`, `resume_job`. Cancelling or
  resuming a job requires the permission of the job's domain (Section 6.1).

### 4.6 Dry-run plans for destructive operations

Previewing a destructive operation and then executing it later must not act on
a different set of files. Destructive commands (`move`, `trash`, `cull`,
`import` with move/overwrite implications) therefore use a two-step plan:

```json
{
  "plan_id": "plan_01J...",
  "matched": 10,
  "expires_in": 300,
  "affected_ids": [101, 102, 103],
  "items": [{ "file_id": 101, "size_bytes": 1234, "modified_at": 1700000000 }]
}
```

- `--dry-run` (CLI) / `dry_run: true` (MCP) resolves the target set once and
  persists a plan bound to the library, with a default 300 s TTL and one-time
  use. The plan stores the exact target IDs plus their expected state
  (size/mtime/hash where available).
- Execution passes `--plan <plan_id>` / `plan_id`. The executor re-validates
  that every target still exists, matches the expected state and is still
  eligible; it never re-runs the original query. Any mismatch, missing file or
  changed condition returns `plan_stale` (exit code 4) and requires a new
  preview. Expired or already-used plans return `plan_expired` /
  `plan_used`.
- Metadata writes (tags, albums, ratings) are reversible and do not need plans.

### 4.7 Versioning and compatibility

- Each CLI release matches an app release. `--json` output carries
  `schema_version` so agents can detect changes.
- Any new persisted state (jobs, plans, asset IDs, operation journal) follows
  the append-only migration rule; existing migrations are never edited.
- A newer database schema is never modified by an older CLI.

### 4.8 Asset identity and storage awareness

File IDs and absolute paths are local to one database and one machine. The
same asset on Windows, macOS and a NAS may have different IDs and paths. File
DTOs returned by the CLI and MCP therefore include stable identity fields from
M1, even where some are null until later milestones populate them:

```json
{
  "file_id": 12345,
  "asset_id": "persistent-uuid",
  "library_id": "huayuqi",
  "relative_path": "Avatars/GitHub/B-Square.png",
  "content_sha256": "...",
  "availability": "local",
  "storage_backend": "local"
}
```

- `file_id` — current database row ID, for queries in this library.
- `asset_id` — persistent UUID assigned once per asset (new column via
  migration) and kept across rescans, renames and moves. Cross-device sharing
  of the same ID arrives with the synced manifest in M6.
- `library_id` — stable identifier of the library (registry name/ID; a
  deterministic default until the registry exists).
- `relative_path` — path relative to the registered folder root (null for
  unfiled items); combined with the library's root mapping it locates the file
  on any device.
- `content_sha256` — maps to the existing `files.content_hash` SHA-256.
  It is `null` until the file has been hashed (existing lazy hashing or a
  hashing job); agents must handle null.
- `availability` — `local`, `missing`, or `remote_only` (e.g. an undownloaded
  Git LFS pointer, M6). `get_asset_availability` reports it on demand.
- `storage_backend` — `local` until M6 adds `git_lfs` for Git LFS-aware
  libraries (Section 10).

## 5. CLI surface

Every command accepts `--json`, `--db`, `--data-dir`, `--library`,
`--read-only`, and `--help`; `--quiet` is global. Human output is concise plain
text; JSON output is the contract. Commands that take many items accept IDs or
file paths on the command line or from stdin.

### 5.1 Read commands (M1)

| Command | Purpose |
| --- | --- |
| `info` | Library path, schema version, versions, counts, model dirs, app-running hint. |
| `search <query…>` | The app's structured query grammar (`model:`, `rating:>=4`, `tag:`, ranges, quoted text, etc.) with filters (`--folder`, `--album`, `--tag`, `--favorite`, `--nsfw`, `--stack`) and paging (`--limit`, `--cursor` / `--offset`), sort options. Returns bounded summaries and an exact total, matching desktop results. |
| `show <file-id…>` | Full metadata: paths, prompt, negative prompt, model/sampler/steps/CFG/seed/size, LoRA list, format, tags, album membership, rating/favorite/NSFW, stack info, plus the asset identity fields (Section 4.8). `--raw` includes parameters/workflow. |
| `resolve <id-or-path>` | Stable lookup both ways: ID → absolute path(s), path/name → file ID(s). |
| `folders` / `tags` / `albums` / `models` | List with counts. `models` covers checkpoint models and installed inference models. |
| `stats` | Library counts and prompt insights (`--limit`), mirroring `get_library_counts` / `get_prompt_insights`. |
| `libraries list` | Resolvable libraries (active and explicit paths) until the registry exists. |
| `find-duplicates` | Exact duplicate groups by `content_sha256` (missing hashes reported as unhashed). |
| `compare <id…>` | Metadata and parameter diff for several files; optional side-by-side sheet with `--out`. |
| `related <id>` | Stack members now; explicit asset relations (Section 10) later. |
| `availability <id…>` | Whether each file exists locally and its storage backend. |
| `export-manifest <ids…> --out <file>` | JSON/CSV manifest of asset identity fields for the selected files. |

### 5.2 Metadata write commands (M3)

| Command | Notes |
| --- | --- |
| `tags create/delete`, `files tag/untag` | Batch by IDs; idempotent results per item. |
| `albums create/rename/delete`, `albums add/remove` | `--files <ids…>` or stdin list; deleting an album never deletes files. |
| `rate <ids…> <0–10>` | Ten-point scale matching the app: 1–10 set a score, 0 clears it; values outside the range are rejected. |
| `favorite <ids…> on/off` | |
| `nsfw <ids…> on/off` | |

### 5.3 Preview and visual selection (M2)

| Command | Notes |
| --- | --- |
| `thumbnail <id> [--max-edge N] --out <path>` | Low-resolution preview from the thumbnail cache (bounded size), written to an explicit output path. |
| `contact-sheet <ids…> --out <path> [--columns N] [--max-edge N]` | Numbered grid (default 4×4, max 25 images, bounded output dimensions/bytes) for visual comparison and selection. Returns the index → file ID/asset mapping. |
| `compare <ids…> --out <path>` | Optional side-by-side preview plus metadata diff. |

Previews are read-only with respect to the library database and media; only
the preview cache and the explicit `--out` path are written.

### 5.4 Folder, scan, import and file-operation commands (M4)

| Command | Notes |
| --- | --- |
| `folders add <path> --mode link\|managed\|pipeline …` | Same validation as the app. |
| `scan [--folder <id>] [--wait] [--detach]` | Reconciliation scan; progress bounded; creates a job when detached. |
| `import <paths…> --folder <id> [--copy\|--move] [--transform-spec …]` | Uses the existing managed-vault ingest rules, duplicate policy and transform handling; destructive forms use plans. |
| `move <ids…> --to <folder-id>` | Linked-folder and shared-sidecar protection; plan required. |
| `trash <ids…>` | OS trash only, never permanent delete; plan required. |
| `cull [scope]` | Same rules as the app's draft culling; dry-run by default; plan required. |
| `recover [--dry-run]` | Reconcile an interrupted operation journal. |

All file-mutating commands support `--dry-run` (preview per-item actions and
outcomes without touching disk) and return a per-item outcome list. The desktop
behaviour stays the source of truth for safety rules; the CLI calls the same
`omera-scan` functions and its tests mirror the existing linked-folder and
sidecar regression tests.

### 5.5 Semantic search, auto-tagging and models (M5)

| Command | Notes |
| --- | --- |
| `search --semantic <text> [--model <id>] [--limit]` | CLIP/SigLIP text-to-image semantic search over stored embeddings, same ranking and model selection as the app. |
| `similar <file-id> [--model <id>] [--limit] [--threshold]` | Visual similarity to an indexed file. |
| `embeddings index [--folder <id>] [--model <id>] [--detach]` | Batch image embedding indexing as a resumable job; progress and final summary. |
| `embeddings status` | Configured model, indexed/unindexed counts per model. |
| `autotag <ids…> [--model <path-or-id>] [--threshold] [--write] [--detach]` | WD14/Danbooru predictions. Without `--write` it only reports predictions; with `--write` it adds tags using the app's mapping rules. |
| `models list` | Installed inference models (CLIP/SigLIP variants, WD14 taggers) with paths and availability. |
| `models download <id>` | Explicit model download reusing the app's existing download logic (progress, checksums, cancel), writing into the same model directories. Downloads never start implicitly. |

When `--model` is omitted, commands use the app's configured model; if none is
configured, the first installed compatible model; if none is installed, they
return `model_not_installed` with the expected directory and a hint to install
it with `models download` or the desktop app.

### 5.6 Batch transform, export and manifest (M4)

| Command | Notes |
| --- | --- |
| `transform <ids…> --format <fmt> --out <dir> [--max-edge N] [--dry-run]` | Library batch transform using the existing transform validation/staging rules; never overwrites originals. An explicit `--out` is required. |
| `export <ids…> --format <fmt> --out <dir> [--dry-run]` | Batch export using the existing export filename/format rules; returns per-item output paths and totals. An explicit `--out` is required. |
| `estimate-export <id> …` | Pre-flight size/format estimate mirroring `estimate_export_file`. |
| `export-manifest` | See 5.1. |

### 5.7 Jobs (M4)

`jobs list`, `jobs status <id>`, `jobs cancel <id>`, `jobs resume <id>` — see
Section 4.5.

### 5.8 Output contract

JSON (one object, pretty or `--compact`):

```json
{ "schema_version": 1, "ok": true, "data": { } }
```

Errors:

```json
{ "schema_version": 1, "ok": false, "error": { "code": "not_found", "message": "…" } }
```

Exit codes: `0` success, `1` domain error, `2` usage error, `3` not found,
`4` conflict/busy/locked/stale plan (`operation_in_progress`, `plan_stale`),
`5` refused (`read_only`, `permission_denied`, `schema_upgrade_required`,
`schema_too_new`, `library_not_found`, `model_not_installed`, pending
recovery).

Search output is bounded by default (e.g. 50 items, max 200) and includes
`total`, `next_cursor` / `has_more`; it never dumps raw parameter blobs unless
asked.

## 6. MCP server surface

`omera-cli mcp` speaks MCP over stdio. No TCP listener is opened in v1. The
server reads its configuration from flags/environment.

### 6.1 Permissions and library boundary

MCP is **least-privilege by default**: only `read` is granted. Additional
capabilities are granted explicitly, per capability:

```bash
omera-cli mcp --allow organize,export --library Huayuqi
```

| Permission | Capabilities | Default |
| --- | --- | --- |
| `read` | search, metadata reads, lists, stats, resolve, jobs status, duplicate/compare/related/availability/manifest reads | on |
| `preview` | thumbnails and contact sheets (image content) | off |
| `organize` | tags, albums, ratings, favorites, NSFW flags | off |
| `ingest` | add folder, scan, import | off |
| `export` | transform, export, export manifest to disk | off |
| `move` | move files | off |
| `trash` | trash files, cull | off |
| `models` | download models, index embeddings, run auto-tag inference (writing tags also needs `organize`) | off |

- `--allow` takes a comma-separated list; `read` is always implied. There is
  no implicit "write" switch: allowing `organize` never enables `move` or
  `trash`.
- `tools/list` only advertises permitted tools (or marks unpermitted ones
  unavailable); calling an unpermitted tool returns `permission_denied`.
- **The library is pinned at startup and is the access boundary.** The server
  resolves `--library` / `--db` / `--data-dir` / active library once at
  startup. Tool arguments may not switch to another library in v1: a `library`
  argument is accepted only if it names the pinned library, otherwise
  `library_not_allowed`. Serving several libraries requires a server started
  with an explicit allowed-library set (M6).
- Read-only operations use `Database::open_read_only`; write tools open
  `Database::open_read_write` under the library lock only for the duration of
  the call.

### 6.2 Tools

Tools are curated, not one-per-IPC. Each accepts the optional library selector
(bound to the pinned library in v1) and returns structured JSON in a text
content block, plus `structuredContent` when supported; preview tools also
return MCP image content blocks. Errors map to the same codes as the CLI and
never leak stack traces. Tools declare MCP annotations; every file-mutating
tool defaults to `dry_run: true` and returns a plan (Section 4.6).

| Tool | Permission | Priority | Milestone |
| --- | --- | --- | --- |
| `library_info`, `library_stats` | read | P0 | M2 |
| `list_folders`, `list_tags`, `list_albums`, `list_models` | read | P0 | M2 |
| `search_files` | read | P0 | M2 |
| `get_file`, `get_files` (batch metadata) | read | P0 | M2 |
| `resolve_path` | read | P0 | M2 |
| `get_thumbnail` | preview | P0 | M2 |
| `get_contact_sheet` | preview | P0 | M2 |
| `compare_files` | read (+preview for image output) | P1 | M2 |
| `find_duplicates` | read | P1 | M2/M4 |
| `get_related_files` | read | P1 | M2 (stacks) / M7 (relations) |
| `list_jobs`, `get_job` | read | P1 | M4 |
| `cancel_job`, `resume_job` | domain of the job | P1 | M4 |
| `tag_files`, `untag_files` | organize | P0 | M3 |
| `create_album`, `rename_album`, `delete_album`, `add_files_to_album`, `remove_files_from_album` | organize | P0 | M3 |
| `set_rating`, `set_favorite`, `set_nsfw` | organize | P0 | M3 |
| `add_folder`, `scan_folder`, `import_files` | ingest | P0 | M4 |
| `move_files` | move | P0 | M4 |
| `trash_files`, `cull_files` | trash | P0 | M4 |
| `transform_files`, `export_files`, `export_manifest` | export | P0 | M4 |
| `semantic_search`, `similar_files` | read | P0 | M5 |
| `embeddings_status` | read | P1 | M5 |
| `index_embeddings`, `autotag_files` | models (+organize to write tags) | P0 | M5 |
| `download_model` | models | P1 | M5 |
| `get_asset_availability` | read | P2 | M6 |

`get_thumbnail` returns one bounded image (e.g. max edge 512 px) plus its file
metadata. `get_contact_sheet` renders up to 25 numbered thumbnails into one
bounded image (max 2048 px edge, byte cap) and returns the index → file
mapping (`file_id`, `asset_id`, brief prompt/model label). Both honor NSFW
gating: NSFW items require `include_nsfw: true` and the `preview` permission.
`get_files` accepts bounded ID batches (e.g. up to 100). `find_duplicates`
groups by `content_sha256` and reports files without a hash separately.
`get_asset_availability` checks whether files exist locally / are LFS pointers
(Section 10).

### 6.3 Resources (optional, later)

Read-only resources such as `omera://library/summary`, `omera://folders`, and
per-file metadata resources could be exposed for clients that prefer resources
over tool calls. Not required for v1.

### 6.4 Client configuration

Documented snippets for common MCP clients, e.g.:

```json
{
  "mcpServers": {
    "omera": {
      "command": "omera-cli",
      "args": ["mcp"]
    }
  }
}
```

Read-only is the default; enabling more capabilities adds
`"--allow", "organize,export"` and optionally `"--library", "<name>"`.

## 7. Safety, privacy and trust

- **Local only by default.** No network listener, no telemetry. MCP is stdio.
  A HTTP transport, if ever added, must be opt-in, loopback only, and
  pairing-token protected like the capture endpoint.
- **Read-only is real.** Read commands use `Database::open_read_only`: no
  create, no persistent PRAGMA changes, no migration. A schema that needs
  upgrading returns `schema_upgrade_required` instead of being modified.
- **Least privilege.** MCP grants only `read` unless capabilities are
  explicitly allowed; the pinned library is the access boundary.
- **Write scope.** Writes happen only through explicit commands/tools against
  registered library data. No arbitrary SQL, no deleting media, no writing
  outside registered folders. Transform/export outputs go only to an explicit
  destination directory and never overwrite source media.
- **Destructive operations use plans.** Preview freezes the exact targets;
  execution re-validates and returns `plan_stale` on any change.
- **NSFW.** Search results carry an `nsfw` flag. By default NSFW items are
  excluded from search, semantic and preview results unless the caller passes
  `--include-nsfw` / `include_nsfw: true`; counts report them separately.
  `get_file` by ID is allowed. Preview images are only returned with the
  `preview` permission.
- **File operations.** Linked folders, shared sidecars, read-only sources, name
  collisions and per-item outcomes follow the desktop implementation
  (`src-tauri`/`omera-scan` file-operations code and its regression tests).
  Trash, never permanent delete. Interrupted operations are journaled and
  reconciled; SQLite transactions never pretend to roll back filesystem
  effects.
- **Models.** Inference is local. The CLI never downloads a model or changes
  the model directory implicitly; downloads are explicit and require the
  `models` permission in MCP.
- **Secrets.** The CLI needs no pairing token for direct local access; it
  relies on OS file permissions of the user's library and app-data directory.
  It never prints credentials or config secrets.
- **MCP trust boundary.** Tool inputs are untrusted model output: validate
  everything (ID existence, rating ranges, paths under allowed roots,
  filename/path normalization, argument size/count caps, image count/size
  caps).

## 8. Delivery milestones

The full scope above is delivered in stages so M2 already provides real value
in Berry Workspace while later stages build on it.

| Milestone | Deliverables |
| --- | --- |
| **M1** | CLI crate/binary, library resolution, `open_read_only` / `open_read_write`, JSON contract and exit codes, read commands, asset identity fields reserved, migrations for asset IDs and jobs/plans/journal tables. |
| **M2** | MCP server with permission model and pinned library, search/metadata tools, thumbnails, contact sheets, compare/duplicates, read-only boundary. Usable from Claude Code/Codex. |
| **M3** | Tags, albums, ratings, favorites, NSFW flags (CLI + MCP `organize`). |
| **M4** | Folder registration, scan, import, move, trash, cull, jobs lifecycle, dry-run plans, operation journal/recovery, transform, export, manifest. |
| **M5** | Semantic search, visual similarity, embeddings indexing, WD14 auto-tagging, model list/download (`models`). |
| **M6** | Multi-library registry and MCP allowed-library sets, Git LFS awareness (pointer detection, `availability: remote_only`, on-demand fetch), cross-device asset identity/manifest, Windows/macOS/NAS path remapping. |

## 9. Acceptance criteria

1. **Read-only safety**: with `--read-only` or an MCP read tool, no command
   creates a missing database, changes `journal_mode`/`synchronous`, or runs a
   migration; an older schema returns `schema_upgrade_required`, a newer one
   `schema_too_new`. Tests assert the database file and `user_version` are
   unchanged after read commands.
2. With the desktop app closed, read commands and file operations work against
   the same library; with the desktop app open, reads work concurrently (WAL),
   metadata writes by either side are visible within the coherence window, and
   the library-scoped lock prevents file-operation races even when processes
   use different `--data-dir` values.
3. Search and filter semantics match the app for the same query on the same
   database; semantic search, similarity, auto-tag, transform and export
   results match the app's implementations for the same model/options.
4. `--json` output for every command validates against the documented shape,
   includes `schema_version`, and returns the asset identity fields; exit codes
   are covered by tests.
5. **MCP permissions**: the default server exposes only `read` tools; each
   `--allow` capability unlocks exactly its tools and no more; unpermitted
   calls return `permission_denied`; tools cannot access a library other than
   the pinned one (`library_not_allowed`); stdout contains only protocol
   messages; malformed or oversized arguments return protocol-level errors
   without panicking.
6. **Preview**: `get_thumbnail` / `get_contact_sheet` return bounded image
   content and index mappings, honor NSFW gating and the `preview` permission,
   and do not mutate the library database or media.
7. **Jobs and plans**: detached jobs survive CLI exit and MCP disconnect,
   report state/progress, cancel cooperatively and resume from checkpoints;
   executing a stale/expired/used plan returns `plan_stale` / `plan_expired` /
   `plan_used` and changes nothing.
8. **File safety**: file-mutating commands reproduce the existing
   linked-folder, shared-sidecar and per-item-outcome safety tests, support
   dry-run plans, take the library lock, journal and reconcile interrupted
   operations, and never permanently delete files.
9. **Identity**: `asset_id` is stable across rescans, moves and renames;
   `content_sha256`, `relative_path`, `availability` and `storage_backend`
   appear in file DTOs with documented nullability; duplicate detection groups
   by hash.
10. Tests run in `cargo test --workspace`, `pnpm run test:stack` is unaffected,
    and `cargo clippy --workspace --all-targets -- -D warnings` and
    `cargo fmt --all -- --check` stay clean. Docs: this RFC updated to final,
    plus a user-facing `docs/CLI.md` (or `docs/CLI_AND_MCP.md`) and release
    packaging notes.

## 10. Related Omera capabilities (additional product requirements)

The A-team also identified Omera capabilities that extend beyond the CLI/MCP
transport. They are recorded here as product requirements so the CLI/MCP
contract is designed to support them; each needs its own design before
implementation.

| Capability | What it means | CLI/MCP touchpoint | Proposed phase |
| --- | --- | --- | --- |
| **Git LFS awareness** (priority) | Detect undownloaded Git LFS pointer files (`version https://git-lfs.github.com/spec/v1`, `oid sha256:…`, `size`), report `availability: remote_only`, and fetch assets on demand. | `storage_backend: git_lfs`, `availability`, `content_sha256` from the pointer `oid`, `get_asset_availability`, an explicit fetch command/tool (e.g. `assets fetch`), scan/import must not treat pointers as images. | Contract in M1; detection and fetch in M6 |
| **Asset relations** (priority) | Link related assets: AI original, transparent cutout, pixel version, PSD, final export; also derived/edited files. | `get_related_files` / `related`; relation kinds and an explicit relation table; relations included in manifests; `compare_files` across related versions. | Contract in M1; stacks in M2; explicit relations in M7 |
| **Version management** | View historical versions of an asset, mark a final, compare changes. | Builds on asset relations + `asset_id`; version list/mark-final/compare commands and tools; manifests record the final version. | M7/M8 |
| **Project file management** | Treat a multi-file project (e.g. Live2D model: `.moc3`, textures, motions, physics) as one asset. | Project asset grouping with member files; `show`/`get_file` returns members; scan must recognize project manifests; CLI/MCP operate on the project as a unit. | M8+ |
| **IP character management** | Classify by character, costume, expression, action and art style. | Structured attributes alongside tags/smart albums; search filters and MCP tools for character taxonomy; manifests export them. | M8+ |
| **Multi-device library** | Remap Windows, macOS and NAS paths for the same library. | Existing `storage_roots` plus library registry; `relative_path` + per-device root mapping; `availability` reflects the local mapping; MCP pinned library resolves mapped paths. | M6 |
| **External generation record import** | Import generation records from external JSON for images without embedded prompts. | Explicit metadata import command/tool (e.g. `metadata import <json>`), matching by file ID/asset ID/content hash; extracted metadata then searchable like embedded metadata. | M7 |

Git LFS awareness and asset relations are the two priorities because they
connect most directly to the planned private storage architecture (Git LFS /
TrueNAS) and the visual studio workflow. The CLI/MCP contract already reserves
`asset_id`, `content_sha256`, `relative_path`, `availability` and
`storage_backend`, and `get_related_files` is part of the M2/M7 tool surface,
so these capabilities can land without breaking agent integrations.

## 11. Decisions

### Resolved in review (2026-12-21)

- **D1 Access model**: direct SQLite + core-crate access from an independent
  binary `omera-cli`; not a client of the running desktop app and not routed
  through Tauri IPC. Works headlessly for Claude Code, Codex and other agents.
- **D2 Scope and delivery**: the full first-generation scope (reads, metadata
  writes, preview, folders/scan/import/file ops, semantic search, auto-tagging,
  model management, transform/export/manifest) is delivered in milestones
  M1–M6 (Section 8), not all at once.
- **D3 Coherence and locking**: desktop app detects external commits via
  `PRAGMA data_version`; locks are bound to the canonicalized database
  identity (not app-data); one coordinator covers migrations, recovery, scans
  and file operations; interrupted file operations are journaled and
  reconciled.
- **D4 Preview (revised)**: thumbnails and numbered contact sheets are in the
  first generation (M2), disabled by default behind the `preview` permission.
  MCP returns image content blocks with bounded dimensions/bytes.
- **D5 NSFW default**: excluded from search, semantic and preview results
  unless explicitly included; counts report them separately.
- **D6 MCP mode**: stdio-only in v1; least-privilege permissions (`read` by
  default; `preview`, `organize`, `ingest`, `export`, `move`, `trash`, `models`
  are opt-in via `--allow`); the library is pinned at startup.
- **D7 Packaging**: separate crate/binary `omera-cli`, shipped alongside the
  desktop release.
- **D8 Model installation**: `omera-cli models download <id>` is in scope (M5),
  reusing the app's download logic; downloads are explicit only and require the
  `models` permission in MCP.
- **D9 Default model**: when `--model` is omitted, use the app's configured
  model, else the first installed compatible model, else return
  `model_not_installed`.
- **D10 Transform/export destination**: an explicit `--out` directory is
  required; no implicit fallback to a configured export directory.
- **D11 Multiple libraries**: every CLI command carries an optional library
  selector from v1; operations take a library handle; the MCP library is
  pinned. The multi-library registry and allowed-library sets are M6.
- **D12 Stack operations**: `stack`/`unstack`/organize-by-prompt wait until
  after the first generation; the v1 tool set is validated first.
- **D13 Read-only database access**: explicit `Database::open_read_only` /
  `open_read_write`; no create, no persistent PRAGMA changes, no migration in
  read-only; `schema_upgrade_required` / `schema_too_new` instead.
- **D14 Job lifecycle**: persisted jobs with `list/status/cancel/resume`;
  foreground default, `--detach` survives CLI exit and MCP disconnect;
  resumability declared per job type.
- **D15 Dry-run plans**: destructive operations produce a persisted,
  library-bound, single-use plan with TTL; execution re-validates and returns
  `plan_stale` on any change.
- **D16 Asset identity**: `asset_id`, `library_id`, `relative_path`,
  `content_sha256`, `availability`, `storage_backend` are part of the file DTO
  from M1; cross-device sharing arrives with the M6 manifest.
- **D17 Additional product capabilities**: Git LFS awareness and asset
  relations are priorities, followed by version management, project files, IP
  character management, multi-device remapping and external generation record
  import (Section 10).

### Deferred beyond the first generation (M1–M6)

- MCP HTTP transport (loopback + pairing token, mirroring the capture server).
- Stack operations (`stack`, `unstack`, organize-by-prompt).
- Asset relations (M7), version management (M7/M8), project files and IP
  character management (M8+), external generation record import (M7) — each
  with its own design.
- Non-SQLite storage backends from the deferred multi-database RFC; the CLI
  should go through the `omera-storage` abstraction where practical so a
  future backend can be added without changing the CLI/MCP contract.
