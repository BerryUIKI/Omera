# CLI and MCP Access for AI Agents (RFC)

Status: **Final (v6 accepted 2026-12-25; requirements frozen, no further
feature expansion).** M1–M6 and the M7/M8+ follow-up capabilities in Section
10 are delivered; see the tracking table in Section 12 and
[M2_FIELD_ACCEPTANCE.md](M2_FIELD_ACCEPTANCE.md).
Date: 2026-12-21 (v6); accepted 2026-12-25
Scope: a local command-line interface and a Model Context Protocol (MCP) server
that let third-party AI agents (Claude Code, Codex, MCP clients, workflow
scripts) search, inspect, organize, import, preview and process an Omera
library. v6 fixes the third review: the `PRAGMA data_version` monitor must use
one long-lived monitor connection (fresh connection per check does not work),
concurrency lanes instead of one exclusive lock for long jobs, combined
permission rules, a precise dry-run/plan binding definition, `root_id` in asset
identity, and the M2 Preview field-acceptance plan. v5 incorporated the A-team
review and the second review in `docs/CLI_MCP_RFC_REVIEW.md`; v6 is the
freeze candidate.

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
which only accepts new images from the browser extension. The registered
Tauri IPC surface (see `docs/IPC_REFERENCE.md`; the count changes with every
command and is not pinned here) is explicitly not a network or external
surface (`docs/API_CONTRACTS.md`), and the capture endpoint's security model
(loopback only, pairing token in the OS credential store, opt-in) shows the
shape a safe external surface should take.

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
   do not mirror the full IPC command list one-for-one. It is least-privilege
   by default: only `read` is granted, and every other capability is an
   explicit permission.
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
  `schema_too_new`), acquires the exclusive schema/recovery lock (Section 4.4),
  and applies pending migrations inside a transaction before returning.
- Used only by commands/tools whose permission allows mutation. `--read-only`
  forces `open_read_only` and rejects write commands with `read_only`.

The desktop app keeps `connect` semantics. Read-only mode still permits
generating previews into the app's cache directory (Section 5.3), because that
does not mutate the library database or media.

### 4.4 Coherence, library-scoped locks and crash recovery

**Status: delivered (#504).** The desktop app now keeps a dedicated
long-lived read-only monitor connection (`PRAGMA data_version`, checked on
window focus and a ~3 s idle timer), acquires library-scoped advisory lock
classes before desktop mutations, reconciles the operation journal at startup,
and starts the monitor with reset/reopen on library switch, restore or replace.
`omera-cli recover [--dry-run]` and `--wait <seconds>` expose the recovery and
lock-wait surfaces. Every remaining desktop mutating path must keep holding the
matching lock before writes or files ship.

- **Writes are immediate and atomic.** CLI connections use a busy timeout and
  short transactions; the app already re-queries SQLite, so no in-memory state
  is authoritative.
- **Metadata write conflicts are last-write-wins in v1.** Tag, album, rating,
  favorite and NSFW writes from the CLI and the desktop app are atomic single
  transactions with no optimistic-concurrency check. If an agent bulk-rates
  while a user edits the same file, the later commit wins without conflict
  reporting. This is accepted for v1 and must not be treated as a bug later;
  optimistic version checks (`*_occ` storage helpers) are a later enhancement.
- **Desktop refresh without restart (new desktop code).** The app watches for
  external commits using SQLite's `PRAGMA data_version`, which changes only
  when a *different* connection commits — the app's own commits do not trigger
  it. **`data_version` values are only comparable across time on the same
  connection**: a newly opened connection reports a fresh baseline (in a
  verified WAL experiment, repeated short-lived connections all reported `2`
  while one long-lived connection reported 2, 3, 4, 5). A fresh connection per
  check is therefore wrong and must not be implemented. The monitor keeps one
  **dedicated, long-lived read-only monitor connection** (separate from the
  app's main connection), and each check runs a fresh standalone
  `PRAGMA data_version` statement on it (autocommit; never holds a long-lived
  read transaction or open snapshot, so it sees committed WAL data without
  waiting for a checkpoint). It stores the last value seen on that connection
  and compares successive values. On library switch, restore/replace, or any
  reconnect, the monitor closes the old connection, opens a new one, resets
  the baseline from it and triggers a full refresh. Checks run when the window
  gains focus and on an idle timer (initial hypothesis: about 3 s; confirmed
  by the acceptance test, not assumed). A changed value triggers the app's
  existing library refresh. No schema change and no file-content polling.
- **Locks are bound to the library, not the app-data directory.** Lock
  identity is the canonicalized database path plus platform file identity
  where available. The lock file lives in the OS temp directory keyed by a
  hash of that identity (for example `omera-op-<hash>.lock`), so two processes
  using different `--data-dir` values against the same `omera.db` still share
  one lock, while different libraries proceed independently.
- **Lock classes (new infrastructure).** One global exclusive whole-library
  lock is **not** held for the duration of long jobs. Concurrency is split by
  operation class:

  | Operation | Concurrency control |
  | --- | --- |
  | Search, view, read metadata | No lock; concurrent WAL reads |
  | Metadata writes (rating, tags, albums, favorites, NSFW) | Short SQLite transactions only; no library lock |
  | Job status/cancel/resume control | Dedicated control channel (job record/flag updated in its own short transaction), never blocked by the job's work lock |
  | AI inference / embeddings indexing / auto-tagging | Bounded concurrency per library/model, batched commits; each batch is a short transaction; never holds the whole-library lock |
  | File-mutating operations (scan, import, move, trash, cull) | Exclusive **file-operation lock** shared by desktop and CLI; prevents races between file mutations |
  | Migrations, restore/recovery | Exclusive **whole-library schema/recovery lock**, blocking all other mutating work |

  Plan/job/operation-journal bookkeeping uses short independent transactions,
  so an agent can record progress, cancel a job or edit metadata while a
  long job runs. A scan that holds the file-operation lock does not block
  search or metadata edits; a move/trash waits for the scan (and vice versa)
  with exit code `4`. An inference/indexing job does not hold the
  file-operation lock; it detects files moved or trashed between batches and
  reports/skips them.
- **Lock semantics.** Every lock is an OS advisory file lock (`flock`/
  `LockFileEx`) released automatically if a process dies; owner metadata
  (pid, process start time, operation, library) is advisory diagnostics only,
  and stale-looking metadata is ignored whenever the OS lock can be acquired.
  Acquisition is non-blocking by default and returns exit code `4`
  (`operation_in_progress`) with the current owner; `--wait <seconds>` waits
  up to that bound. Different lock classes use distinct lock files keyed by
  the same library identity. Every desktop mutating path must acquire the
  matching lock before this ships.
- **One coordinator for all mutating work.** A pending restore or migration
  marker blocks CLI writes with a clear error rather than racing recovery.
  The desktop app remains usable during long jobs: search, metadata edits,
  job status and job cancellation must keep working while an indexing,
  auto-tagging or scan job is running.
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
- **`--detach`** runs the job in a background worker process that survives CLI
  exit and MCP client disconnect. The command returns the job ID immediately.
  A job holds only the lock its work class needs (Section 4.4): file-mutating
  jobs take the file-operation lock while working; inference/indexing jobs
  never take it and commit in bounded batches.
- **Cancellation and status use a dedicated control channel.** `jobs cancel`
  and state updates write the job record/cancel flag in their own short
  transaction; they are never queued behind the job's data locks or a long
  batch. Workers check the cancel flag between items/batches and stop
  promptly; a running batch may finish before the job reports `cancelled`.
- **MCP tools** that can run long return a job handle by default; an optional
  `wait` with a bounded timeout lets a client wait inline. Disconnecting the
  MCP client does not kill a detached job.
- States: `queued`, `running`, `succeeded`, `failed`, `cancelled`,
  `interrupted`. A worker that dies leaves the job `interrupted` (detected by
  owner liveness); `jobs resume` restarts it from the last checkpoint where the
  job type is resumable.
- Resumability is declared per job type: scan (re-fingerprints, idempotent),
  embeddings index (skips already-indexed files), auto-tag (checkpointed),
  export/transform (skips verified outputs), import (duplicate detection makes
  re-run safe). Jobs that cannot checkpoint are marked restart-only and say so.
- CLI: `jobs list`, `jobs status <id>`, `jobs cancel <id>`, `jobs resume <id>`.
  MCP: `list_jobs`, `get_job`, `cancel_job`, `resume_job`.
- **Job permissions are part of the job record.** A job records the complete
  permission set and library identity it required at creation. `cancel_job`
  and `resume_job` require that full set in the calling MCP session (and the
  same pinned library); a later, lower-privilege session cannot resume or
  cancel a higher-privilege job (Section 6.1).

### 4.6 Dry-run plans for destructive operations

**Dry-run definition.** Dry-run means: no source media, no destination file
and no business metadata (files, tags, albums, ratings) is modified. Writing a
dedicated execution-plan record is allowed bookkeeping and is the one thing a
dry run persists. (Preview cache writes follow the same rule as previews,
Section 5.3.)

Previewing a destructive operation and then executing it later must not act on
a different set of files or with different parameters. Destructive commands
(`move`, `trash`, `cull`, `import`) and export/transform destinations that
would overwrite existing files therefore use a two-step plan:

```json
{
  "plan_id": "plan_01J...",
  "operation": "cull",
  "library_id": "huayuqi",
  "target_root_ids": ["berry-visual-assets"],
  "target_dir": null,
  "params": { "stack_id": "stack_01J...", "min_rating": 3 },
  "required_permissions": ["trash"],
  "matched": 10,
  "expires_in": 300,
  "affected_ids": [101, 102, 103],
  "items": [{ "file_id": 101, "size_bytes": 1234, "modified_at": 1700000000 }]
}
```

- `--dry-run` (CLI) / `dry_run: true` (MCP) is how a plan is requested for
  destructive commands. It resolves the target set once and persists a plan
  bound to the library identity, the exact operation type, the target
  directory/root IDs, the execution parameters, the required permission set,
  the exact target IDs and their expected state (size/mtime/hash where
  available). Default TTL is 300 s; plans are single-use. For an export or
  transform that would overwrite existing destination files, a plan is
  created from the conflict preview and executed with `--overwrite`.
- Execution passes `--plan <plan_id>` / `plan_id`. The executor re-validates
  every bound attribute: library identity, operation type, target directory,
  a hash of the execution parameters, the caller's permission set (must still
  cover `required_permissions`) and every target's existence/state. It never
  re-runs the original query and never accepts changed parameters. Any
  mismatch returns `plan_stale` (exit code 4); parameter/permission mismatch
  returns `plan_mismatch`; expired or already-used plans return `plan_expired`
  / `plan_used`.
- Metadata writes (tags, albums, ratings) are reversible and do not need plans.
- Export/transform destinations are never overwritten silently: an existing
  destination requires an explicit `--overwrite` / `overwrite: true` flag plus
  a plan naming the conflicting destination files (Section 6.1).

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
  "root_id": "berry-visual-assets",
  "relative_path": "Huayuqi/Avatars/GitHub/B-Square.png",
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
- `root_id` — stable identifier of the registered folder root the file belongs
  to (null for unfiled items). One library can register several roots, so
  `relative_path` alone is ambiguous when two roots contain the same relative
  path; `(library_id, root_id, relative_path)` identifies the file's location
  unambiguously and is the key that per-device path mapping (Windows, macOS,
  NAS) translates.
- `relative_path` — path relative to that registered folder root (null for
  unfiled items); combined with `root_id` and the library's root mapping it
  locates the file on any device.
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
| `search <query…>` | The app's structured query grammar (`model:`, `rating:>=4`, `tag:`, ranges, quoted text, etc.) with filters (`--folder`, `--album`, `--tag`, `--favorite`, `--nsfw`, `--stack`) and paging (`--limit`, `--cursor` / `--offset`), sort options. Returns bounded summaries (`items`, `total`, `nsfw_excluded`, `next_cursor`), query semantics matching the app except for the CLI/MCP-specific NSFW default below. |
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

**CLI/MCP-specific NSFW default (differs from the desktop app).** The desktop
app does not hide NSFW files from results: it blurs them in the gallery
(`blur_nsfw`) and applies `is:nsfw` / `is:sfw` / `nsfw:` filters only when the
user asks. An agent has no blur as a safety net, so the CLI and MCP apply a
more conservative default: matching NSFW rows are **excluded** from search and
semantic results unless the caller passes `--include-nsfw` /
`include_nsfw: true`. This is a new CLI/MCP default, not desktop parity; the
desktop behaviour is not changed.

- Default result: `items` are non-NSFW matches only; `total` is the exact
  count of that returned eligible set; `nsfw_excluded` is the count of matching
  NSFW rows omitted (`total` + `nsfw_excluded` = all matches). The same
  numbers are returned by semantic search.
- With `include_nsfw`: `items` and `total` include matching NSFW rows (each
  row carries `is_nsfw`), and `nsfw_excluded` is `0`.
- An explicit NSFW filter (`--nsfw`, `nsfw:true`, `is:nsfw`) requires
  `include_nsfw`; without it the call fails with `nsfw_opt_in_required`
  (exit 5) rather than silently returning zero rows. `is:sfw` works in the
  default mode.
- `stats` and list counts report `nsfw_total` separately.
- `show <id>` / `get_file` by ID is allowed; previews require `include_nsfw`
  and the `preview` permission.

### 5.2 Metadata write commands (M3)

| Command | Notes |
| --- | --- |
| `tags create/delete`, `files tag/untag` | Batch by IDs; idempotent results per item. |
| `albums create/rename/delete`, `albums add/remove` | `--files <ids…>` or stdin list; deleting an album never deletes files. |
| `rate <ids…> <1–10\|0>` | Ten-point scale matching the app: 1–10 set a score; values outside 0–10 are rejected. `0` is a CLI convenience meaning "clear": storage stores `None` (`set_file_rating` accepts only `Some(1..=10)` or `None`). Note `rating:0` is not a query grammar value — see below. |
| `favorite <ids…> on/off` | |
| `nsfw <ids…> on/off` | |

The query grammar (`search`) supports `rating:` only as 1–10 values/ranges
(`rating:>=4`, `rating:7..10`, `rating:8`); it has no `rating:0` and no
"unrated" predicate today. Agents must not use `rating:0` to find unrated
files (it matches nothing useful); filtering unrated files is deferred until a
dedicated storage predicate exists.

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
| `import <paths…> --folder <id> [--copy\|--move] [--transform-spec …]` | Uses the existing managed-vault ingest rules, duplicate policy and transform handling; plan required; in MCP, move-import additionally needs the `move` permission (`ingest` + `move`). |
| `move <ids…> --to <folder-id>` | Linked-folder and shared-sidecar protection; plan required. |
| `trash <ids…>` | OS trash only, never permanent delete; plan required. |
| `cull --stack <id> --min-rating <1..=10>` | Stack draft culling mirroring the app's `cull_stack_drafts`: selects draft candidates below the rating threshold via `get_stack_cull_candidate_ids` (never the hero or files at/above the threshold), applies the same trash plan and protections, and removes DB rows only after confirmed trashing. Dry-run by default; plan required. Not a gallery-wide rating cull. |
| `recover [--dry-run]` | Reconcile an interrupted operation journal. |

`cull` is specifically stack draft cleanup, not a general "trash everything
below a rating" operation. For a custom selection, use `search` to choose IDs
and then `trash --ids` with a plan. Stack *manipulation* (`stack`/`unstack`)
remains deferred (D12).

All file-mutating commands support `--dry-run` (Section 4.6: no source media,
destination file or business metadata is modified; only the plan record is
written) and return a per-item outcome list. The desktop behaviour stays the
source of truth for safety rules; the CLI calls the same `omera-scan`
functions and its tests mirror the existing linked-folder and sidecar
regression tests.

### 5.5 Semantic search, auto-tagging and models (M5)

| Command | Notes |
| --- | --- |
| `search --semantic <text> [--model <id>] [--limit]` | CLIP/SigLIP text-to-image semantic search over stored embeddings, same ranking and model selection as the app. |
| `similar <file-id> [--model <id>] [--limit] [--threshold]` | Visual similarity to an indexed file. |
| `embeddings index [--folder <id>] [--model <id>] [--detach]` | Batch image embedding indexing as a resumable job; progress and final summary. |
| `embeddings status` | Configured model, indexed/unindexed counts per model. |
| `autotag <ids…> [--model <path-or-id>] [--threshold] [--write] [--detach]` | WD14/Danbooru predictions. Without `--write` it only reports predictions; with `--write` it adds tags using the app's mapping rules. |
| `models list` | Installed inference models (CLIP/SigLIP variants, WD14 taggers) with paths and availability. |
| `models download <id>` | Explicit model download reusing the app's download logic (progress, checksums, cancel), writing into the same model directories. Downloads never start implicitly. **Named work item:** the download/verification code currently lives in `src-tauri` (`clip_download.rs`, tagger download paths); it must move into the core crates so the desktop app and CLI share one implementation, not be duplicated in the CLI. |

When `--model` is omitted, commands use the app's configured model; if none is
configured, the first installed compatible model; if none is installed, they
return `model_not_installed` with the expected directory and a hint to install
it with `models download` or the desktop app.

### 5.6 Batch transform, export and manifest (M4)

| Command | Notes |
| --- | --- |
| `transform <ids…> --format <fmt> --out <dir> [--max-edge N] [--dry-run] [--overwrite]` | Library batch transform using the existing transform validation/staging rules; never overwrites originals. An explicit `--out` is required. Existing destination files are never overwritten without `--overwrite` and a conflict plan (Section 4.6); otherwise `destination_exists`. |
| `export <ids…> --format <fmt> --out <dir> [--dry-run] [--overwrite]` | Batch export using the existing export filename/format rules; returns per-item output paths and totals. An explicit `--out` is required. Existing destination files require `--overwrite` and a conflict plan; otherwise `destination_exists`. |
| `estimate-export <id> …` | Pre-flight size/format estimate mirroring the IPC command `estimate_export_file`; the core function to call is `omera_scan::export::estimate_export_single_image`. |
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
`4` conflict/busy/locked/stale plan (`operation_in_progress`, `plan_stale`,
`plan_mismatch`, `plan_expired`, `plan_used`, `destination_exists`), `5`
refused (`read_only`, `permission_denied`,
`library_not_allowed`, `nsfw_opt_in_required`, `schema_upgrade_required`,
`schema_too_new`, `library_not_found`, `model_not_installed`, pending
recovery). `payload_too_large` is exit `2`.

**Batch and payload limits (hard caps).** Search results are bounded by
default (50 items, max 200 per page) and include `total`, `nsfw_excluded`,
`next_cursor` / `has_more`; they never dump raw parameter blobs unless asked.
Every command/tool that accepts a list of IDs or paths is capped at **10,000
items per call** (stdin counts as one call); `get_files` and manifest reads are
capped at 100 IDs per call; contact sheets at 25 images. Over-limit requests
fail with `payload_too_large` rather than being silently truncated; callers
chunk and page. Argument sizes follow the same per-call bounds in MCP.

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
| `preview` | thumbnails and contact sheets (image content); image-returning compare | off |
| `organize` | tags, albums, ratings, favorites, NSFW flags | off |
| `ingest` | add folder, scan, import (copy; move-import also needs `move`) | off |
| `export` | transform, export, export manifest to disk (overwrite also needs explicit authorization and a plan) | off |
| `move` | move files; `import_files` with `--move` (combined with `ingest`) | off |
| `trash` | trash files, cull | off |
| `models` | download models, index embeddings, run auto-tag inference (writing tags also needs `organize`) | off |

- `--allow` takes a comma-separated list; `read` is always implied. There is
  no implicit "write" switch: allowing `organize` never enables `move` or
  `trash`.
- **Combined permissions.** Operations that cross capability boundaries
  require every applicable permission; a single granted capability never
  implies another:

  | Operation | Required permissions |
  | --- | --- |
  | Search, read metadata, list, resolve | `read` |
  | `compare_files` returning an image | `read` + `preview` |
  | Copy import | `ingest` |
  | Move import (`import --move` / `import_files` with move) | `ingest` + `move` |
  | Auto-tag with `--write` / writing tags | `models` + `organize` |
  | Embeddings indexing | `models` |
  | Transform/export | `export` |
  | Export/transform overwriting an existing destination | `export` + explicit `--overwrite` / `overwrite: true` + an execution plan naming the conflicting destinations; without it `destination_exists` |
  | Move files | `move` |
  | Trash / cull | `trash` |
  | Job status/list | `read` |
  | Cancel or resume a job | the job's full recorded permission set (and the same pinned library) |

- **No permission escalation through jobs.** A job records its complete
  required permission set at creation. A new MCP session with fewer permissions
  cannot cancel or resume it (`permission_denied`), and a CLI-created job
  resumed through MCP must meet that recorded set; a job never runs with more
  authority than its record.
- `tools/list` returns only tools whose permission is granted (unpermitted
  tools are not registered, so no `readOnlyHint`/`destructiveHint` mismatch
  can arise). An agent call to a known but unpermitted tool name returns
  `permission_denied`; `library_info` reports the granted permissions and
  capabilities so agents can discover what the server allows. Tools that are
  not known at all return the protocol's unknown-tool error.
- **The library is pinned at startup and is the access boundary.** The server
  resolves `--library` / `--db` / `--data-dir` / active library once at
  startup. Tool arguments may not switch to another library in v1: a `library`
  argument is accepted only if it names the pinned library, otherwise
  `library_not_allowed`. Serving several libraries requires a server started
  with an explicit allowed-library set (M6).
- Read-only operations use `Database::open_read_only`; write tools open
  `Database::open_read_write` and use the concurrency controls for their
  operation class (Section 4.4), not one lock for every call.

### 6.2 Tools

Tools are curated, not one-per-IPC. Each accepts the optional library selector
(bound to the pinned library in v1) and returns structured JSON in a text
content block, plus `structuredContent` when supported; preview tools also
return MCP image content blocks. Errors map to the same codes as the CLI and
never leak stack traces. Tools declare MCP annotations: read/search tools set
`readOnlyHint: true`; file-mutating tools set `readOnlyHint: false` and
`destructiveHint: true` where files can be moved or trashed; `dry_run` is the
default for destructive tools, which return a plan (Section 4.6). `cull_files`
mirrors `cull_stack_drafts` (stack id + minimum rating), not a gallery-wide
rating cull.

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
| `cancel_job`, `resume_job` | job's full recorded permission set | P1 | M4 |
| `tag_files`, `untag_files` | organize | P0 | M3 |
| `create_album`, `rename_album`, `delete_album`, `add_files_to_album`, `remove_files_from_album` | organize | P0 | M3 |
| `set_rating`, `set_favorite`, `set_nsfw` | organize | P0 | M3 |
| `add_folder`, `scan_folder`, `import_files` | ingest (move-import: ingest + move) | P0 | M4 |
| `move_files` | move | P0 | M4 |
| `trash_files`, `cull_files` | trash | P0 | M4 |
| `transform_files`, `export_files`, `export_manifest` | export (overwrite: export + explicit overwrite + plan) | P0 | M4 |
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
- **NSFW (CLI/MCP-specific default, not desktop parity).** The desktop app
  blurs NSFW in the gallery and applies NSFW filters only on request; it does
  not exclude rows. The CLI/MCP default is more conservative because agents
  have no blur: matching NSFW items are excluded from search, semantic and
  preview results unless the caller passes `--include-nsfw` /
  `include_nsfw: true`. Results report `nsfw_excluded` and counts report
  `nsfw_total` separately (Section 5.1). An explicit NSFW filter requires the
  opt-in (`nsfw_opt_in_required`). `get_file` by ID is allowed; preview images
  require `include_nsfw` and the `preview` permission.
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
| **M1** ([#502](https://github.com/BerryUIKI/Omera/issues/502)) | CLI crate/binary, library resolution, `open_read_only` / `open_read_write`, JSON contract and exit codes, read commands, asset identity fields reserved (`root_id` included), migrations for asset IDs, jobs/plans/journal tables. **Desktop coherence/lock foundation (#504, delivered):** the `PRAGMA data_version` change monitor (dedicated long-lived read-only monitor connection, fresh statement per check, reconnect/reset on library switch/restore/replace), lock-class plumbing and operation-journal recovery in `omera`. |
| **M2** ([#505](https://github.com/BerryUIKI/Omera/issues/505), [#506](https://github.com/BerryUIKI/Omera/issues/506)) | MCP server with permission model, combined-permission rules and pinned library, search/metadata tools, thumbnails, contact sheets, compare/duplicates, read-only boundary. Usable from Claude Code/Codex. **M2 ends with a Preview release and field acceptance** (below). |
| **M3** ([#507](https://github.com/BerryUIKI/Omera/issues/507)) | Tags, albums, ratings, favorites, NSFW flags (CLI + MCP `organize`); external writes refresh the UI through the landed coherence monitor and desktop write paths hold the landed lock classes. |
| **M4** ([#508](https://github.com/BerryUIKI/Omera/issues/508), [#509](https://github.com/BerryUIKI/Omera/issues/509), [#510](https://github.com/BerryUIKI/Omera/issues/510)) | Folder registration, scan, import, move, trash, cull, jobs lifecycle, dry-run plans, operation journal/recovery, transform, export, manifest. |
| **M5** ([#511](https://github.com/BerryUIKI/Omera/issues/511)) | Semantic search, visual similarity, embeddings indexing, WD14 auto-tagging, model list/download (`models`). **Named work item:** move the model download/verification code out of `src-tauri` (`clip_download.rs`, tagger download paths) into core crates so desktop and CLI share one implementation. |
| **M6** ([#512](https://github.com/BerryUIKI/Omera/issues/512)) | Multi-library registry and MCP allowed-library sets, Git LFS awareness (pointer detection, `availability: remote_only`, on-demand fetch), cross-device asset identity/manifest, Windows/macOS/NAS path remapping. |

**M2 Preview release and field acceptance.** After M2, publish a Preview build
and use it in Berry Workspace against the Huayuqi library to validate real
agent workflows: find all programmer-style avatars; generate a 25-image
numbered contact sheet; locate the first draft of the pixel smile avatar;
compare different generated versions of the same character; inspect duplicate
assets; and confirm the agent can identify and select the standard reference
image. M2 is not considered done until these scenarios pass.

## 9. Acceptance criteria

1. **Read-only safety**: with `--read-only` or an MCP read tool, no command
   creates a missing database, changes `journal_mode`/`synchronous`, or runs a
   migration; an older schema returns `schema_upgrade_required`, a newer one
   `schema_too_new`. Write-enabled commands on an older schema migrate it under
   the exclusive schema/recovery lock before serving. Tests assert the
   database file and `user_version` are unchanged after read commands.
2. **Coherence (executable desktop test)**: the monitor uses a dedicated
   long-lived read-only monitor connection and runs a fresh standalone
   `PRAGMA data_version` statement on it per check (no long-lived read
   transaction; never a new connection per check). A test performs at least
   three separate external commits and observes three distinct increasing
   values on that same monitor connection. With the desktop app running in
   the foreground, a CLI metadata write becomes visible in the UI within 5
   seconds (or on the next focus check), and a desktop write becomes visible
   to the CLI immediately. After a library switch, restore or database
   replacement the monitor reconnects, resets its baseline and forces a full
   refresh. The test proves the refresh path works without restarting the app.
3. **Concurrency lanes**: with the desktop app closed, read commands and file
   operations work against the same library. With the app open, reads run
   concurrently (WAL); metadata writes are last-write-wins as documented and
   are not blocked by a running indexing/auto-tag/scan job; job status and
   cancellation work while a long job is running; file-mutating operations
   exclude each other through the file-operation lock (exit `4`) even with
   different `--data-dir` values; migrations/recovery take the exclusive
   schema lock; a killed lock owner does not leave a permanent stale lock.
4. Search and filter semantics match the app for the same query on the same
   database, except the documented CLI/MCP NSFW default: default `total` +
   `nsfw_excluded` equals all matches, `include_nsfw` includes NSFW rows with
   `nsfw_excluded = 0`, an explicit NSFW filter without opt-in returns
   `nsfw_opt_in_required`, and the desktop app's own behavior is unchanged.
   Semantic search, similarity, auto-tag, transform and export results match
   the app's implementations for the same model/options.
5. `rate 0` clears a rating to `NULL` while `rate` rejects values above 10 and
   `rating:0` is not accepted/documented as a query value; `--json` output for
   every command validates against the documented shape, includes
   `schema_version`, and returns the asset identity fields; exit codes are
   covered by tests.
6. **Caps**: over-limit batch calls (above 10,000 items, or above per-tool
   caps such as 100 for `get_files` / 25 for contact sheets) return
   `payload_too_large` without partial writes; `--json` and MCP paging respect
   the limits.
7. **MCP permissions and combinations**: the default server exposes only
   `read` tools; `library_info` reports granted capabilities; each `--allow`
   capability unlocks exactly its tools and no more; unpermitted calls return
   `permission_denied`; combined operations enforce every required permission
   (copy import `ingest`, move import `ingest`+`move`, auto-tag write
   `models`+`organize`, image-returning compare `read`+`preview`, overwrite
   `export` + explicit flag + plan); a job can only be cancelled/resumed by a
   session holding its full recorded permission set (a lower-privilege
   session cannot resume it); tools cannot access a library other than the
   pinned one (`library_not_allowed`); annotations (`readOnlyHint`,
   `destructiveHint`) match the registered tools; stdout contains only
   protocol messages; malformed or oversized arguments return protocol-level
   errors without panicking.
8. **Preview**: `get_thumbnail` / `get_contact_sheet` return bounded image
   content and index mappings, honor NSFW gating and the `preview` permission,
   and do not mutate the library database or media.
9. **Jobs and plans**: detached jobs survive CLI exit and MCP disconnect,
   report state/progress, cancel cooperatively and resume from checkpoints;
   dry-run changes no source media, destination file or business metadata
   (only the plan record is written); executing a stale/expired/used plan
   returns `plan_stale` / `plan_expired` / `plan_used`, and changing the
   operation, target directory, parameters or permissions returns
   `plan_mismatch`, all without changes.
10. **File safety**: file-mutating commands reproduce the existing
    linked-folder, shared-sidecar and per-item-outcome safety tests, support
    dry-run plans, take the file-operation lock, journal and reconcile
    interrupted operations, and never permanently delete files. `cull` selects exactly
    the `cull_stack_drafts` candidates (never the hero or files at/above the
    threshold) and is not a gallery-wide cull.
11. **Identity**: `asset_id` is stable across rescans, moves and renames;
    `library_id`, `root_id`, `relative_path`, `content_sha256`,
    `availability` and `storage_backend` appear in file DTOs with documented
    nullability; two roots with the same relative path are distinguished by
    `(library_id, root_id, relative_path)`; duplicate detection groups by
    hash.
12. **Model download** runs through the shared core implementation (the same
    code path as the desktop app), requires explicit invocation and the
    `models` permission in MCP, and is blocked in read-only mode.
13. Tests run in `cargo test --workspace`, `pnpm run test:stack` is unaffected,
    and `cargo clippy --workspace --all-targets -- -D warnings` and
    `cargo fmt --all -- --check` stay clean. Docs: this RFC updated to final,
    plus a user-facing `docs/CLI.md` (or `docs/CLI_AND_MCP.md`) and release
    packaging notes (including how `omera-cli` is made reachable on `PATH` or
    referenced by absolute path in MCP client configs).

## 10. Related Omera capabilities (additional product requirements)

The A-team also identified Omera capabilities that extend beyond the CLI/MCP
transport. They are recorded here as product requirements so the CLI/MCP
contract is designed to support them; each needs its own design before
implementation.

| Capability | What it means | CLI/MCP touchpoint | Proposed phase |
| --- | --- | --- | --- |
| **Git LFS awareness** ([#512](https://github.com/BerryUIKI/Omera/issues/512)) (priority) | Detect undownloaded Git LFS pointer files (`version https://git-lfs.github.com/spec/v1`, `oid sha256:…`, `size`), report `availability: remote_only`, and fetch assets on demand. | `storage_backend: git_lfs`, `availability`, `content_sha256` from the pointer `oid`, `get_asset_availability`, an explicit fetch command/tool (e.g. `assets fetch`), scan/import must not treat pointers as images. | Contract in M1; detection and fetch in M6 |
| **Asset relations** ([#513](https://github.com/BerryUIKI/Omera/issues/513)) (priority) | Link related assets: AI original, transparent cutout, pixel version, PSD, final export; also derived/edited files. | `get_related_files` / `related`; relation kinds and an explicit relation table; relations included in manifests; `compare_files` across related versions. | Contract in M1; stacks in M2; explicit relations in M7 |
| **Version management** ([#514](https://github.com/BerryUIKI/Omera/issues/514)) | View historical versions of an asset, mark a final, compare changes. | Builds on asset relations + `asset_id`; version list/mark-final/compare commands and tools; manifests record the final version. | M7/M8 |
| **Project file management** ([#515](https://github.com/BerryUIKI/Omera/issues/515)) | Treat a multi-file project (e.g. Live2D model: `.moc3`, textures, motions, physics) as one asset. | Project asset grouping with member files; `show`/`get_file` returns members; scan must recognize project manifests; CLI/MCP operate on the project as a unit. | M8+ |
| **IP character management** ([#516](https://github.com/BerryUIKI/Omera/issues/516)) | Classify by character, costume, expression, action and art style. | Structured attributes alongside tags/smart albums; search filters and MCP tools for character taxonomy; manifests export them. | M8+ |
| **Multi-device library** ([#512](https://github.com/BerryUIKI/Omera/issues/512)) | Remap Windows, macOS and NAS paths for the same library. | Existing `storage_roots` plus library registry; `(root_id, relative_path)` + per-device root mapping; `availability` reflects the local mapping; MCP pinned library resolves mapped paths. | M6 |
| **External generation record import** ([#517](https://github.com/BerryUIKI/Omera/issues/517)) | Import generation records from external JSON for images without embedded prompts. | Explicit metadata import command/tool (e.g. `metadata import <json>`), matching by file ID/asset ID/content hash; extracted metadata then searchable like embedded metadata. | M7 |

Git LFS awareness and asset relations are the two priorities because they
connect most directly to the planned private storage architecture (Git LFS /
TrueNAS) and the visual studio workflow. The CLI/MCP contract already reserves
`asset_id`, `root_id`, `content_sha256`, `relative_path`, `availability` and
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
- **D3 Coherence and locking (delivered in #504)**: `PRAGMA data_version`
  monitoring, lock classes and operation-journal recovery are implemented in
  the desktop app and CLI.
  `data_version` is comparable only over time on the same connection (fresh
  connections always report a new baseline), so the desktop app uses one
  dedicated **long-lived read-only monitor connection**, with a fresh
  standalone `PRAGMA data_version` statement per check (no long-lived read
  transaction), comparing successive values on that connection; on library
  switch, restore/replace or reconnect it reconnects, resets the baseline and
  forces a full refresh. Checks run on focus and on a short idle timer (~3 s,
  validated by acceptance). Concurrency is split into lanes: reads lock-free;
  metadata writes short SQLite transactions (last-write-wins, no conflict
  detection in v1); job status/cancel via an independent control channel;
  inference/indexing bounded concurrency with batched commits; file-mutating
  operations under an exclusive file-operation OS lock; migrations/restore
  under an exclusive whole-library lock. Locks are bound to the canonicalized
  database identity (not app-data), non-blocking by default (exit 4;
  `--wait <s>` optional), and released by the OS on crash. Interrupted file
  operations are journaled and reconciled.
- **D4 Preview (revised)**: thumbnails and numbered contact sheets are in the
  first generation (M2), disabled by default behind the `preview` permission.
  MCP returns image content blocks with bounded dimensions/bytes.
- **D5 NSFW default (CLI/MCP-specific, not desktop parity)**: excluded from
  search, semantic and preview results unless `include_nsfw` is passed;
  `total` covers returned rows, `nsfw_excluded`/`nsfw_total` report the rest;
  explicit NSFW filters require the opt-in. The desktop app's blur behavior is
  unchanged.
- **D6 MCP mode**: stdio-only in v1; least-privilege permissions (`read` by
  default; `preview`, `organize`, `ingest`, `export`, `move`, `trash`, `models`
  are opt-in via `--allow`); the library is pinned at startup; only permitted
  tools are registered in `tools/list`, annotations reflect read/destructive
  nature, and `library_info` reports granted capabilities.
- **D7 Packaging**: separate crate/binary `omera-cli`, shipped alongside the
  desktop release. Whether the installer adds it to `PATH` is not decided;
  docs must state either the PATH setup or the absolute-path MCP config
  (especially on Windows), and release notes track it.
- **D8 Model installation**: `omera-cli models download <id>` is in scope (M5),
  reusing the app's download logic, which is a named work item to move from
  `src-tauri` into core crates; downloads are explicit only and require the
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
  resumability declared per job type; long jobs never hold the whole-library
  lock, cancellation uses an independent control channel, and a job records
  its full required permission set — cancel/resume require that full set in
  the calling session (no escalation or de-escalation through new sessions).
- **D15 Dry-run and plans**: dry-run modifies no source media, destination
  file or business metadata; it may write only the plan record. Destructive
  operations produce a persisted, single-use, library-bound plan with TTL
  bound to operation type, target directory/root IDs, parameter hash,
  required permission set and affected items; execution re-validates all of
  them (`plan_stale` / `plan_mismatch` / `plan_expired` / `plan_used`).
  Overwriting an existing export/transform destination additionally requires
  explicit `--overwrite` / `overwrite: true` and a conflict plan.
- **D16 Asset identity**: `asset_id`, `library_id`, `root_id`, `relative_path`,
  `content_sha256`, `availability`, `storage_backend` are part of the file DTO
  from M1; `(library_id, root_id, relative_path)` is the unambiguous location
  key for cross-device mapping; cross-device sharing arrives with the M6
  manifest.
- **D17 Additional product capabilities**: Git LFS awareness and asset
  relations are priorities, followed by version management, project files, IP
  character management, multi-device remapping and external generation record
  import (Section 10).
- **D18 Rating mapping**: `rate 0` is CLI convenience for clearing to `NULL`
  (`set_file_rating` accepts `Some(1..=10)` or `None`); `rating:0` is not a
  valid query value and no "unrated" query predicate exists yet (deferred).
- **D19 `cull` semantics**: `cull` is stack draft culling mirroring
  `cull_stack_drafts(stack_id, min_rating)` (hero and files at/above the
  threshold are never selected); it is not a gallery-wide rating cull. Other
  selections use `search` + `trash` with a plan.
- **D20 Batch caps**: 10,000 items per command/tool call, 100 IDs for
  `get_files`/manifest reads, 25 images per contact sheet, search pages 50 by
  default / 200 max; over-limit requests fail with `payload_too_large`.
- **D21 Tool registration**: v1 registers only permitted tools in
  `tools/list`; known-but-unpermitted calls return `permission_denied` and
  `library_info` publishes granted capabilities so agents can discover what
  is allowed.
- **D22 Combined permissions**: operations require every applicable
  permission — move import `ingest`+`move`, auto-tag write `models`+`organize`,
  image compare `read`+`preview`, destination overwrite `export` + explicit
  overwrite flag + conflict plan, cancel/resume the job's full recorded
  permission set.
- **D23 M2 Preview release**: after M2, publish a Preview build and pass the
  Huayuqi-library field-acceptance scenarios in Berry Workspace before M2 is
  considered done (Section 8). The scenarios were run against the real Huayuqi
  asset set on 2026-12-25 with the local `omera-cli` build; results and the two
  fixes it surfaced (AppleDouble dot-file skip, `assets hash` + CLI
  `find-duplicates`) are recorded in
  [M2_FIELD_ACCEPTANCE.md](M2_FIELD_ACCEPTANCE.md). Publishing a separate
  Preview installer remains a release-manager step under the 1.0 train rules.
- **D24 Metadata write history (deferred)**: metadata writes stay short
  atomic last-write-wins transactions with no per-session undo journal in the
  first generation. The review asked whether bulk metadata writes should stamp
  each write with the job/session and keep the prior value so `recover` or
  `undo --job` can revert a 4,000-file re-tag as a unit. That is a new feature
  beyond the v6 freeze: it needs session/job identity on stateless CLI
  invocations, retention and storage policy for prior values, and a conflict
  model against concurrent desktop edits. The first generation instead
  documents the semantics (Section 4.4, Section 5.2): single-tag/rating/album
  edits are reversible with the inverse command, bulk writes are per-item
  outcomes, and agents should scope destructive metadata changes with search
  filters and review dry-run/plan outputs first. Metadata history and an
  `undo --job` command are recorded in the deferred list below for a later
  design.

### Deferred beyond the first generation (M1–M6)

- MCP HTTP transport (loopback + pairing token, mirroring the capture server).
- Stack operations (`stack`, `unstack`, organize-by-prompt).
- Asset relations (M7), version management (M7/M8), project files and IP
  character management (M8+), external generation record import (M7) — each
  with its own design (all delivered after the freeze; see Section 10 and 12).
- Metadata write history / `undo --job` (D24): stamping each metadata write
  with the job or session and retaining the prior value so a bulk metadata
  change can be reverted as a unit. Deferred beyond the first generation.
- Non-SQLite storage backends from the deferred multi-database RFC; the CLI
  should go through the `omera-storage` abstraction where practical so a
  future backend can be added without changing the CLI/MCP contract.

## 12. Tracking issues

This RFC is the parent requirement issue
[#501](https://github.com/BerryUIKI/Omera/issues/501). Implementation is split
into one issue per workstream so progress can be tracked independently. All
issues carry the highest priority label (`priority:p1`).

| Issue | Scope | RFC sections |
| --- | --- | --- |
| [#501](https://github.com/BerryUIKI/Omera/issues/501) | Parent RFC (this document) | all |
| [#502](https://github.com/BerryUIKI/Omera/issues/502) | M1: `omera-cli` crate, library resolution, JSON contract, read commands, asset identity | §4.1–4.3, §4.8, §5.1, §5.8, M1 |
| [#503](https://github.com/BerryUIKI/Omera/issues/503) | P0: explicit read-only / read-write SQLite open modes | §4.3, D13 |
| [#504](https://github.com/BerryUIKI/Omera/issues/504) | P0: desktop coherence monitor (`data_version`), lock classes, operation recovery | §4.4, D3 |
| [#505](https://github.com/BerryUIKI/Omera/issues/505) | M2: MCP server, granular/combined permissions, library pinning, read/search tools | §6, D6, D21, D22 |
| [#506](https://github.com/BerryUIKI/Omera/issues/506) | M2: thumbnails, contact sheets, M2 Preview release and Huayuqi field acceptance | §5.3, §6.2, §8, D4, D23 |
| [#507](https://github.com/BerryUIKI/Omera/issues/507) | M3: metadata writes (tags, albums, ratings, favorites, NSFW) | §5.2, M3, D18, D22 |
| [#508](https://github.com/BerryUIKI/Omera/issues/508) | M4: folder registration, scan, import, move, trash, cull | §5.4, M4, D19 |
| [#509](https://github.com/BerryUIKI/Omera/issues/509) | M4: job lifecycle and dry-run execution plans | §4.5–4.6, §5.7, D14, D15 |
| [#510](https://github.com/BerryUIKI/Omera/issues/510) | M4: batch transform, export and asset manifests | §5.6, M4, D10 |
| [#511](https://github.com/BerryUIKI/Omera/issues/511) | M5: semantic search, embeddings, auto-tagging, model management | §5.5, M5, D8, D9 |
| [#512](https://github.com/BerryUIKI/Omera/issues/512) | M6: multi-library registry, Git LFS awareness, cross-device asset identity, path remapping | §4.2, §4.8, M6, §10 |
| [#513](https://github.com/BerryUIKI/Omera/issues/513) | M7: asset relations (original, transparent, pixel, PSD, final) | §10 |
| [#514](https://github.com/BerryUIKI/Omera/issues/514) | M7+: version management (history, mark final, compare) | §10 |
| [#515](https://github.com/BerryUIKI/Omera/issues/515) | M8+: multi-file project assets (e.g. Live2D projects) | §10 |
| [#516](https://github.com/BerryUIKI/Omera/issues/516) | M8+: IP character management | §10 |
| [#517](https://github.com/BerryUIKI/Omera/issues/517) | M7: external generation record import from JSON | §10 |
