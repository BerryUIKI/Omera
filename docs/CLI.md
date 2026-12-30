# Omera CLI and MCP (M1 read-only, M2 MCP and previews, M3 metadata writes, M4 file operations, jobs, transform/export, M5 local inference, M6 multi-library, Git LFS and cross-device manifests, M7 asset relations, versions, compare and external metadata import, M8+ project assets and IP character taxonomy)

`omera-cli` is a local command-line and stdio MCP front-end for an Omera
library. It opens `omera.db` directly through `omera-storage`; the desktop app
does not need to be running. M1 delivered the read-only CLI commands and shared
storage foundation; M2 adds the stdio MCP server with granular permissions,
library pinning, read/search tools and preview image tools (bounded thumbnails
and numbered contact sheets). M3 adds the metadata write commands and the
`organize` MCP tools (tags, albums, ratings, favorites, NSFW flags). M4 adds
folder registration/scan, managed import, move, trash, stack-draft cull,
persisted background jobs, dry-run execution plans, batch transform/export
(resumable jobs), export size estimates and asset manifests. M5 adds local
semantic search, visual similarity, resumable embedding indexing, WD14
auto-tagging and explicit model listing/download; the model download and
verification code is shared with the desktop app in `omera-clip` and
`omera-tagger`. M6 adds the multi-library registry, Git LFS pointer awareness
with explicit fetch, cross-device asset manifests and per-device root path
remapping. M7 adds explicit asset relations (original, transparent, pixel, PSD,
final, derived/edit/version), a merged `related` view, version history with
final markers, a shared `compare` command and external generation record
import from JSON. M8+ adds multi-file project assets (Live2D and generic
project directories) and the structured IP character taxonomy (character,
costume, expression, action, art style). This implements the
[CLI/MCP RFC](CLI_MCP_RFC.md)
([#501](https://github.com/BerryUIKI/Omera/issues/501)).

## Build and run

```bash
cargo build -p omera-cli --release
./target/release/omera-cli --help
```

### Release archives

Every release publishes `omera-cli` as a signed ZIP beside the desktop
installers, one per supported desktop target:

| Target | Archive | Binary inside |
| --- | --- | --- |
| Windows x64 (`x86_64-pc-windows-msvc`) | `omera-cli-<version>-windows-x64.zip` | `omera-cli.exe` |
| macOS Apple Silicon (`aarch64-apple-darwin`) | `omera-cli-<version>-macos-aarch64.zip` | `omera-cli` |
| Linux x64 (`x86_64-unknown-linux-gnu`) | `omera-cli-<version>-linux-x64.zip` | `omera-cli` |

Each archive holds the binary and `LICENSE` at its root, with the executable bit
set on Unix, and has an adjacent `.minisig` signature made with the same pinned
update key as the installers (`src-tauri/update-public-key.txt`). `omera-cli
--version` (and `--json --version`) reports the workspace version; release
packaging refuses a binary whose version differs from the release. Verify a
download with `verify-update <public-key-file> <archive>` before unzipping.

The desktop installer does not bundle `omera-cli`; it is not added to `PATH`.
Unzip it anywhere and reference the absolute path in MCP client configurations:

- Windows: `"command": "C:\\Tools\\omera-cli\\omera-cli.exe", "args": ["mcp"]`
- macOS/Linux: `"command": "/opt/omera-cli/omera-cli", "args": ["mcp"]`

When the binary is on `PATH`, `"command": "omera-cli"` works as well. The
release workflow builds the archive on each platform with the workspace CLI
tests, signs it, and verifies the downloaded archives before publishing the
draft.

## Library resolution

The CLI resolves the library the same way as the desktop app:

1. `--db <path>` — explicit library database path (`omera.db` or `<name>.omera.db`).
   This always wins and never auto-switches the app-data directory.
2. `--data-dir <dir>` — override the app-data directory (for example a
   portable or test profile). This always wins and suppresses default-path
   detection and warnings.
3. The default app-data directory joined with `com.berryuiki.omera`: `omera.db`,
   or the database selected in `library-location.json`.

On macOS the sandboxed desktop stores its app-data directory inside the app
container:

- Desktop: `~/Library/Containers/com.berryuiki.omera/Data/Library/Application Support/com.berryuiki.omera`
- Unsandboxed standard location: `~/Library/Application Support/com.berryuiki.omera`

When neither `--db` nor `--data-dir` is given, the CLI inspects both locations
without modifying either database:

- Container library only: the container directory is used so the CLI reaches
  the desktop library.
- Standard library only: the standard directory is used.
- Both present: the container (desktop) library is used, and a
  `warning[library_resolution]` is written to stderr naming both paths and
  explaining how to choose explicitly. The JSON `info` and `libraries list`
  outputs include `data_dir`, `data_dir_source`, and `warnings`. Neither
  database is merged, migrated, or overwritten.
- Container present but inaccessible: if a standard library exists, the CLI
  uses it and emits a warning that the desktop library may be different;
  otherwise the command fails with `library_access_unavailable` (exit 5) and
  asks the caller to grant access or pass `--data-dir`/`--db`.

`--library <name>` accepts `active` / `default`, a registered library name, its
stored `library_id`, or the active database's `library_id`. Named libraries are
resolved through the device-local registry (`libraries.json` in the app-data
directory) maintained by `libraries add/remove/switch`; they never move or copy
library databases or media. The CLI never creates a library database
implicitly: a missing path or selector returns `library_not_found` (exit 5).

## Locking and recovery

Locks are bound to the canonicalized library database identity (never to the
app-data directory), so the desktop app and CLI sharing one `omera.db` take the
same OS advisory lock even with different `--data-dir` values. Reads and search
are lock-free. File-mutating operations on library media (scan, import, move,
trash, cull, harvest, cleanup) take the exclusive file-operation lock;
migrations, restore and `recover` take the exclusive whole-library
schema/recovery lock, which also excludes file operations. Transform and export
jobs only read source media and write to their explicit `--out` directory, so
they do not take the library file-operation lock. Locks are released
automatically if the owning process dies; owner metadata in the lock file is
diagnostics only. A conflict returns exit code `4` (`operation_in_progress`);
`--wait <seconds>` (0–300) waits up to that bound before reporting it. Desktop
mutating commands and startup reconciliation hold the matching lock before
writes or files ship.

`recover [--dry-run]` reconciles the operation journal (`operation_journal`
table): verified items are finalized, interrupted items are rolled forward or
finalized as failed where the existing operation supports it, and anything
else is reported per item as `unresolved`. `--dry-run` changes no file or row.
A pending restore or migration-activation marker makes `recover` refuse with
`recovery_pending` (exit 5) instead of racing recovery. Mutating commands also
reconcile the journal before they start.

## Read-only database access

Every read command opens the database with `Database::open_read_only`:
`SQLITE_OPEN_READ_ONLY`, `PRAGMA query_only = ON`, connection-local pragmas
only, and no migration. An older schema returns `schema_upgrade_required`; a
newer schema returns `schema_too_new` (both exit 5) without modifying the
database. `recover` (except `--dry-run`) opens the database read-write to
reconcile the journal; a write-enabled command on an older schema applies
pending migrations under the exclusive schema/recovery lock.

## Commands (M1)

| Command | Description |
| --- | --- |
| `info` | Library id, database path, schema version, versions, counts, model directories and a best-effort desktop-app-running hint. |
| `search [QUERY...]` | Search with the app's structured query grammar (including `character:`, `costume:`, `expression:`, `action:`, `style:` taxonomy tokens) plus `--folder`, `--album`, `--tag`, `--favorite`, `--nsfw`, `--sfw`, `--include-nsfw`, `--stack`, `--limit` (default 50, max 200), `--offset`, `--cursor <JSON>`, `--sort`, `--direction`. |
| `show <ID...> [--raw]` | Full metadata for one or more files. Raw `parameters`/`raw` metadata are omitted unless `--raw`. |
| `resolve <ID\|PATH>` | Resolve a file id, exact path, or path/name text to file records. |
| `folders` | Registered folders with `root_id` and file counts. |
| `tags [create|delete]` | List tags with counts, or `tags create <name> [--color <hex>]` / `tags delete <tag-id\|name>` (deleting a tag never deletes files). |
| `albums [create|rename|delete|add|remove]` | List albums, or manage albums and membership (`albums add <album-id> <file-ids...>`, `albums remove ...`); deleting an album never deletes files. |
| `files tag\|untag <TAG> <ID...>` | Attach or detach an existing tag (name or id) on files. |
| `rate <ID...> <1-10\|0>` | Set a ten-point rating; `0` clears it to null. |
| `favorite <ID...> on\|off` | Set or clear the favorite flag. |
| `nsfw <ID...> on\|off` | Set or clear the NSFW flag. |
| `models [list\|download]` | Checkpoint model statistics, installed embedding/WD14 models, downloadable manifests, or an explicit model download. |
| `stats [--limit N]` | Library counts, missing-media count and prompt insights. |
| `libraries list` | Active library plus every registered library (`name`, `library_id`, `database_path`, `active`, `exists`, `registered`). |
| `libraries create <NAME> <DIRECTORY>` | Create a new empty library `<slug>.omera.db` in an existing directory and register it; refuses a directory that already holds a library database. |
| `libraries add <NAME> <PATH>` | Additively register an existing library database (`<name>.omera.db` or legacy `omera.db`; file, or directory containing exactly one); validates integrity, schema and `meta.library_id`, refuses duplicates and reserved names. |
| `libraries remove <NAME\|ID>` | Unregister a library; the database and media stay untouched (`data_deleted: false`). |
| `libraries switch <NAME\|ID>` | Select the active library by updating `library-location.json` after identity validation. |
| `libraries export-manifest --out <FILE> [--overwrite]` | Export a portable cross-device manifest of all roots, asset identity fields, and curation (tags, albums, ratings, favorites, notes, NSFW, stacks, folder tags). |
| `libraries import-manifest <FILE> [--map <ROOT_ID>=<PATH>]... [--dry-run] [--adopt-library-id]` | Resolve a portable manifest against local roots: link asset ids, register mapped roots, index local files and restore curation keyed by `asset_id`. |
| `assets availability <ID...>` | Live availability (`local`, `missing`, `remote_only`), storage backend and Git LFS pointer state. |
| `assets fetch <ID...>` | Explicitly materialize Git LFS pointer assets after verifying the pointer's SHA-256 object id and size. |
| `assets hash <ID...> [--limit N] [--detach]` | Hash unhashed assets (or the explicit ids) into `content_sha256` through a resumable `hash` job (default 200 per call, max 10,000). |
| `find-duplicates [--include-nsfw] [--limit N]` | Exact duplicate groups by `content_sha256` with unhashed ids reported separately (NSFW excluded by default). |
| `folders remap <ROOT_ID> <NEW_PATH>` | Rebind a registered root to a new local directory and rewrite its indexed file paths under the same relative paths. |
| `related <ID> [--include-nsfw]` | Stack members plus explicit asset relations touching the file's asset (outgoing/incoming, kind, note, other file id). |
| `relations add <FROM-ID> <TO-ID> --kind <kind> [--note <text>]` | Create an explicit relation between two assets (`original`, `transparent`, `pixel`, `psd`, `final`, `derived`, `edit`, `version`). |
| `relations remove <RELATION-ID>` / `relations remove <FROM-ID> <TO-ID> --kind <kind>` | Remove an explicit relation (never deletes files). |
| `relations list [--file <ID>]` | List all explicit relations or those touching one file's asset. |
| `compare <ID...> [--include-raw]` | Metadata/parameter diff across 2–10 files (including related versions): `differences`, `equal_fields`, `all_equal`. |
| `versions list <ID> [--include-nsfw]` | List an asset's version group history (`versions`, `group_id`, `final_asset_id`, labels, `is_final`, `is_current`). |
| `versions add <ANCHOR-ID> <ID> [--label <text>]` | Add a file to the anchor's version group (or relabel an existing member). |
| `versions final <ID>` / `versions unmark <ID>` | Mark an asset as its group's final version (clears the previous final), or clear the marker. |
| `versions remove <ID>` | Remove an asset from its version group (never deletes files). |
| `versions compare <ID> \| <ID...> [--include-raw]` | Compare a version with its group's final/other member, or compare explicit ids with shared comparison semantics. |
| `metadata import <FILE\|-> [--overwrite] [--dry-run]` | Import external generation records from JSON, matched by `file_id`, `asset_id` or `content_sha256`; skips existing embedded metadata unless `--overwrite`. |
| `projects [list]` | List multi-file project assets (Live2D `.model3.json`/`.model.json`, generic `.omera-project.json`) with member and linked-media counts. |
| `projects show <PROJECT-ID\|ASSET-ID\|MANIFEST-PATH>` | Show one project asset with its member files, roles, linked media rows and on-disk state. |
| `taxonomy list <ID>` | Show an asset's character/costume/expression/action/style attributes. |
| `taxonomy values [--dimension <dim>]` | List distinct taxonomy values with file counts. |
| `taxonomy set <ID...> [--character <v>] [--costume <v>] [--expression <v>] [--action <v>] [--style <v>]` | Set structured taxonomy attributes (blank clears a dimension); per-item outcomes. |
| `taxonomy clear <ID...> [--dimension <dim>]` | Clear all taxonomy attributes or one dimension. |
| `thumbnail <ID> --out <PATH> [--max-edge N] [--include-nsfw]` | Render one bounded thumbnail (default/max edge 512 px) and write it to an explicit path. |
| `contact-sheet <ID...> --out <PATH> [--columns N] [--max-edge N] [--include-nsfw]` | Render up to 25 numbered thumbnails into one bounded grid (default 4 columns, max edge 2048 px) and return the index → file mapping. |
| `mcp [--allow <LIST>]` | Run the local stdio MCP server (read-only by default; see below). |
| `recover [--dry-run]` | Reconcile an interrupted operation journal (`--dry-run` reports only). |

Global options: `--json`, `--compact`, `--quiet`, `--read-only`, `--db`,
`--data-dir`, `--library`, `--wait <SECONDS>`, `-h/--help`, `-V/--version`.

## Preview commands (M2)

```bash
omera-cli thumbnail 42 --out thumb.png
omera-cli thumbnail 42 --out thumb.jpg --max-edge 256 --include-nsfw
omera-cli contact-sheet 42 43 44 --out sheet.png --columns 3 --max-edge 1024
```

- `thumbnail` accepts one file id; `--out` is required and the format is chosen
  from its extension (`.png`, `.jpg`/`.jpeg`, `.webp`). `--max-edge` defaults to
  and is capped at 512 px (`16–512`; larger values return `payload_too_large`).
- `contact-sheet` accepts 1–25 file ids (more returns `payload_too_large`),
  `--columns` 1–8 (default 4) and `--max-edge` 128–2048 (default 2048). The
  sheet is a dark grid of numbered tiles with the 1-based index drawn in each
  tile. JSON output includes `items`: `index`, `file_id`, `asset_id`,
  `library_id`, `root_id`, `relative_path`, `is_nsfw`, `model`, `prompt`,
  `label` (brief model/prompt label) and the tile rectangle (`x`, `y`,
  `width`, `height`).
- NSFW files require `--include-nsfw`; otherwise the command returns
  `nsfw_opt_in_required` (exit 5) without writing output.
- Previews are read-only with respect to the library database and source
  media: the database is opened read-only, source images are only decoded, and
  the only write is the explicit `--out` path. Existing desktop thumbnail-cache
  files are reused read-only when present; the CLI does not create cache
  entries. The command refuses to overwrite an input source file or the active
  database (`preview_output_conflict`, exit 5).
- Encoded output is byte-capped (thumbnail 2 MiB, contact sheet 6 MiB); an
  over-cap image returns `payload_too_large` before any output is written.

## Metadata write commands (M3)

```bash
omera-cli tags create hero --color "#abc"
omera-cli files tag hero 42 43 44
omera-cli files untag hero 44
omera-cli tags delete hero
omera-cli albums create "Episode 1" --description "selected shots"
omera-cli albums add 7 42 43
omera-cli rate 42 43 8        # 1-10 sets; 0 clears
omera-cli favorite 42 on
omera-cli nsfw 42 off
```

- Write commands open the database with `Database::open_read_write` (existing
  library only; never creates one) and refuse `--read-only` with `read_only`
  (exit 5). Writes are short SQLite transactions with last-write-wins
  semantics: they take no file-operation lock and are not blocked by long scan
  or inference jobs. The desktop app picks up external commits through its
  coherence monitor.
- Every batch command accepts at most 10,000 ids per call and returns per-item
  outcomes: `matched`, `succeeded`, `failed`, `changed` and `items` (each
  `{ file_id, ok, error? }`). A missing file fails only its own item
  (`file_not_found`, `file_missing` for adding a missing-flagged file to an
  album); other items still apply. Operations are idempotent where the app's
  storage is (re-tagging or re-adding an existing membership is a successful
  no-op).
- `rate` accepts 1–10, or `0` to clear the rating to null; values outside
  0–10 return `invalid_rating` (exit 1). `rating:0` is not a query grammar
  value and there is no unrated predicate yet.
- Duplicate tag/album names return `already_exists` (exit 4); reserved system
  albums cannot be renamed or deleted (`system_album_read_only`, exit 5).
  Deleting an album or tag removes only membership rows, never files or media.
- JSON output includes the created/renamed object (`tag`/`album`), and for
  deletes `deleted: true` with `files_deleted: 0`.

## Folder, scan and file-operation commands (M4)

```bash
omera-cli folders add <path> [--mode link|managed|pipeline] [--source <path>]
             [--ingest-action copy|move] [--grace-hours N] [--auto-harvest on|off]
omera-cli scan [--folder <id>] [--wait] [--detach]
omera-cli import <paths...> --folder <id> [--copy|--move] [--transform-spec <json>]
             [--dry-run | --plan <id>]
omera-cli move <ids...> --to <folder-id> [--dry-run | --plan <id>]
omera-cli trash <ids...> [--dry-run | --plan <id>]
omera-cli cull --stack <id> --min-rating <1..=10> [--dry-run | --plan <id>]
omera-cli transform <ids...> --format <original|jpeg|webp|png> --out <dir>
             [--quality N] [--max-edge N] [--scale-percent N] [--align-multiple N]
             [--target-size-kb N] [--metadata-policy keep_supported|strip_ai|strip_all]
             [--overwrite] [--dry-run] [--plan <id>] [--detach]
omera-cli export <ids...> --format <original|jpeg|png|webp|avif> --out <dir>
             [--quality N] [--privacy keep_all|strip_prompt_only|strip_all_ai_metadata|strip_all]
             [--sidecar none|text_prompt|json_metadata]
             [--filename-template TEMPLATE] [--max-edge N]
             [--overwrite] [--dry-run] [--plan <id>] [--detach]
omera-cli estimate-export <ids...> [--format <original|jpeg|png|webp|avif>] [--quality N]
             [--max-edge N] [--privacy ...] [--sidecar ...] [--filename-template ...]
omera-cli export-manifest <ids...> --out <file> [--format json|csv] [--overwrite]
```

- `folders add` mirrors the desktop validation and takes the shared
  file-operation lock: managed mode creates the directory, the path must exist
  and be a directory (otherwise `invalid_path`, exit 1), and the canonicalized
  path is stored. Duplicate paths return `already_exists` (exit 4). Modes are
  `link` (default, read-only), `managed` (vault) and `pipeline`.
- `scan` creates a `scan` job (required permission `ingest`). Foreground is the
  default; `--detach` returns a job handle and runs a detached worker; `--wait`
  is accepted as the foreground spelling and cannot be combined with
  `--detach`. Each folder scan takes the file-operation lock internally, and
  scan jobs resume from their completed-folder checkpoint.
- `import` publishes external files into a managed vault folder using the
  existing managed-import rules (duplicate/collision handling, owned sidecar
  copy, optional `TransformSpec` and metadata policy). `--copy` is the default;
  `--move` publishes the managed copy, verifies it exists, then moves the source
  file to the OS trash (never a permanent delete); move-import requires the
  combined `ingest`+`move` permissions in MCP. The source is preserved if the
  import fails.
- `move` and `trash` reuse `omera-scan::file_operations` rules: linked sources
  are read-only (`linked_source_read_only`), destination collisions are never
  overwritten (`destination_exists`), owned sidecars travel with their media
  while shared/ambiguous or non-metadata sidecars stay behind, and trash uses
  the OS trash only. Per-item outcomes are returned; failed items preserve
  their source.
- `cull` is stack-draft cleanup mirroring the desktop `cull_stack_drafts`
  through one shared core: it selects candidates below `--min-rating` that are
  not the hero (`stack_order > 0`) and are not already missing, never selects
  files at or above the threshold, and is not a gallery-wide rating cull.
  Blocked/linked candidates are reported per item and never trashed.
- Destructive commands are dry-run by default: without `--plan` they resolve
  the target set once and return a persisted plan (`dry_run: true`, `plan_id`,
  preview `items` with allowed/blocked reasons) without touching media,
  metadata or the database rows. Execution passes the same selection and
  parameters with `--plan <id>`; the plan is claimed only after all bound
  attributes (library identity, operation, target directory, root ids,
  parameters, required permissions) and target states match, then the
  file-operation lock is held across the mutation and journal reconciliation.
  `--dry-run` and `--plan` cannot be combined. `recover [--dry-run]` reconciles
  an interrupted operation journal.
- All list-accepting commands are capped at 10,000 items per call; over-limit
  requests fail with `payload_too_large` (exit 2). `--read-only` refuses these
  commands with `read_only` (exit 5). Lock conflicts map to
  `operation_in_progress` (exit 4), and pending recovery blocks mutation with
  `recovery_pending` (exit 5).

## Batch transform, export and manifests (M4)

```bash
omera-cli transform 42 43 --format webp --out ./transformed --max-edge 2048 --dry-run
omera-cli transform 42 43 --format webp --out ./transformed --max-edge 2048 --plan plan_xxx
omera-cli export 42 43 --format jpeg --out ./export --quality 90 --filename-template "{name}"
omera-cli export 42 --format png --out ./export --privacy keep-all --sidecar text-prompt
omera-cli estimate-export 42 43 --format webp --quality 85
omera-cli export-manifest 42 43 --out manifest.json
omera-cli export-manifest 42 43 --out manifest.csv --format csv --overwrite
```

- `transform` re-encodes or converts to `jpeg`/`webp`/`png`/`original`
  (AVIF is export-only: `avif_export_only`, exit 1) using the shared staged
  transform pipeline (resize, scale, alignment, target-size budget, metadata
  policy). `export` writes the chosen format (`jpeg`, `png`, `webp`, `avif`)
  with privacy stripping, optional prompt/metadata sidecars and filename
  templates (`{name}`, `{id}`, …). Both require an explicit `--out` directory
  and 1–10,000 file ids; `--out` never defaults to the library. Source
  originals are read-only: a destination (or sidecar) that resolves to a
  source original is refused with `destination_overwrites_source` (exit 4),
  even with `--overwrite`.
- Existing destinations are never replaced silently. Without `--overwrite` a
  conflict returns `destination_exists` (exit 4). With `--overwrite` and no
  plan, the command returns a conflict plan (`dry_run: true`,
  `plan_required: true`, `conflicts` listing every existing destination path)
  without writing; executing that plan requires the same `--overwrite` and
  `--plan <id>`. Dry runs (`--dry-run`) persist a plan bound to the library,
  operation, output directory, parameters (including format and options),
  required permission `export` and the source item states. Changed options
  return `plan_mismatch`; changed/missing source state returns `plan_stale`;
  expired or reused plans return `plan_expired` / `plan_used`.
- Executions are persisted `transform`/`export` jobs (inline by default,
  `--detach` for a worker). Each item reports its source and output path,
  `status`, `error_code`/`error`, output size, SHA-256 and dimensions; the
  summary adds `total`, `succeeded`, `failed`, `skipped` and `canceled`.
  Cancellation is cooperative between items. Jobs checkpoint each verified
  output (`output_path`, `sha256`, sidecars); `jobs resume` skips outputs that
  still verify and regenerates owned outputs that are missing or no longer
  match, so an interrupted batch can be resumed safely.
- `estimate-export` is read-only and reports per-file `original_bytes`,
  `estimated_bytes`, format and totals plus `savings_percent` without writing
  media. `export-manifest` writes a versioned (`manifest_version: 1`) JSON or
  CSV identity manifest with `file_id`, `asset_id`, `library_id`, `root_id`,
  `relative_path`, `content_sha256`, `availability`, `storage_backend` and
  `path`. It is read-only with respect to the library and caps each call at
  100 ids (`payload_too_large`, exit 2). An existing manifest file requires
  `--overwrite` (`destination_exists`, exit 4); JSON is the default format
  unless `--format csv` or a `.csv` output path is used. `--read-only` refuses
  transform/export/manifest writes but permits `estimate-export`.

## Background jobs and plans (M4)

```bash
omera-cli jobs list [--limit N] [--type T] [--state S]
omera-cli jobs status <job-id>
omera-cli jobs cancel <job-id>
omera-cli jobs resume <job-id> [--detach]
```

- Progress-rich work runs as a persisted job row (schema v25 extends the v24
  `jobs` table with run parameters, result, library identity and a
  cooperative cancel flag). A job records its type, state (`queued`,
  `running`, `succeeded`, `failed`, `cancelled`, `interrupted`), progress,
  checkpoint, owner process, timestamps, error, result and complete required
  permission set.
- Foreground commands run their job inline by default. `--detach` spawns a
  worker process (`__job-worker <id>`, hidden) that keeps running after the
  CLI exits or the MCP client disconnects; worker stderr is appended to
  `<data-dir>/omera-jobs.log` when a data directory is known.
- Cancellation is cooperative and uses its own short transaction: cancelling
  a queued job marks it `cancelled` immediately, while a running job takes
  the flag and stops between folders/items. Status, list, cancel and metadata
  writes do not wait behind the running work.
- A queued/running job whose owner process is gone is reported as
  `interrupted` without writing (even on read-only connections). `jobs resume`
  re-queues interrupted/failed/cancelled resumable jobs (scan resumes from its
  completed-folder checkpoint) and clears the cancel flag; `--detach` starts a
  worker in the background. Non-resumable states/types return
  `job_not_resumable` (exit 4). `--read-only` refuses cancel/resume with
  `read_only`.
- Dry-run plans are persisted rows bound to the library identity, operation,
  target directory/root ids, parameter hash, required permission set and the
  exact affected ids with their expected size/mtime/hash. They expire after
  300 seconds and are single-use. Execution re-validates everything before
  mutating: bound-attribute differences return `plan_mismatch`, changed or
  missing targets return `plan_stale`, and expired/used plans return
  `plan_expired` / `plan_used` (all exit 4). Only the plan record is written
  by a dry run. A `queued` job has not been claimed by a worker yet, so its
  owner process exiting between creation and worker startup does not mark it
  interrupted; an orphaned `running` job is reported as `interrupted`.


## Semantic search, embeddings and auto-tagging (M5)

```bash
omera-cli search --semantic "red fox in snow" [--model <id>] [--limit N] [--offset N]
             [--folder <id>] [--album <id>] [--tag <id|name>] [--favorite]
             [--stack <id>] [--nsfw|--sfw] [--include-nsfw]
omera-cli similar <file-id> [--model <id>] [--limit N] [--threshold -1..1] [--include-nsfw]
omera-cli embeddings status [--model <id>]
omera-cli embeddings index [--folder <id>] [--model <id>] [--detach]
omera-cli autotag <ids...> [--model <path-or-id>] [--threshold 0..1]
             [--character-threshold 0..1] [--write] [--detach]
omera-cli models list
omera-cli models download <id> [--mirror auto|modelscope|hf-mirror|huggingface]
```

- Models live in the same app-data directories the desktop app uses:
  `<data-dir>/models/clip/<model-id>` and `<data-dir>/models/wd14/<model-id>`
  (with loose WD14 files directly under `models/wd14` reported as the
  `default` model). `models list` (or bare `models`) reports checkpoint models
  plus `default_clip_model`, `default_tagger_model`, installed `clip_models`
  and `tagger_models` (with paths/dimensions), and the downloadable manifests
  with `installed` flags.
- Model selection follows the app's fallback order: an explicit `--model` id
  (or directory for clip / directory, `model.onnx` or id for WD14), else the
  manifest default embedding model (SigLIP 2 Base int8) when installed, else
  the first installed compatible model. A missing model returns
  `model_not_installed` (exit 5) with the expected directory and a hint to run
  `omera-cli models download <id>` or use the desktop app, before creating a
  job or writing embeddings/tags. WD14 `--model` also accepts a local model
  path.
- `search --semantic` encodes the text with the resolved CLIP/SigLIP model and
  ranks stored embeddings with the app's cosine ordering, scoped by the same
  folder/album/tag/favorite/stack filters as structured search. It supports
  offset paging up to the 2000-result semantic cap and follows the CLI NSFW
  default (`nsfw_excluded`; `--include-nsfw` to opt in; explicit `--nsfw` needs
  the opt-in). `--cursor`, `--sort`, `--direction` and positional query terms
  cannot be combined with `--semantic`.
- `similar` ranks other files by cosine similarity to the source file's stored
  embedding for the resolved model (excluding the source), applies
  `--threshold` and excludes NSFW items unless `--include-nsfw`; results
  include `score`, `total`, `nsfw_excluded` and `has_more`. A file without an
  embedding for the model returns `embedding_not_found` (exit 3) with the
  `embeddings index` hint.
- `embeddings status` is read-only and reports the configured/installed model,
  expected directory/hint when missing, and indexed/unindexed/failed counts for
  the configured model plus every model id with stored embeddings (`models`).
- `embeddings index` is a persisted `embeddings_index` job (required permission
  `models`; inline by default, `--detach` for a worker; `--read-only` refuses
  with `read_only`). It validates the model and optional folder before creating
  the job, processes unindexed embeddable files in bounded batches
  (20 per transaction via `upsert_file_embeddings_batch`), checkpoints progress
  after each batch, retries prior failures on resume, records per-file failures
  without aborting the batch and stops cooperatively on cancel.
- `autotag` runs WD14 predictions as a persisted `autotag` job (inline by
  default, `--detach` for a worker), checkpointed per file so resume skips
  completed items. `--threshold` is the general threshold (default 0.35);
  `--character-threshold` defaults to 0.85. Without `--write` it only reports
  predictions per item; with `--write` it creates/attaches tags using the
  desktop auto-tag mapping rules (`get_or_create_tag` + `tag_file`, rating tags
  skipped), requires the `organize` permission in MCP and is refused with
  `--read-only`. Read-only inline predictions (no `--write`, no `--detach`)
  are allowed and open the database read-only; `--detach` and `--write` are
  refused with `read_only`.
- `models download <id>` is explicit only: clip ids from the vetted manifest
  (`siglip2-base-patch16-224-int8`) or valid `wd-*` tagger ids
  (`wd-v1-4-convnext-tagger-v2` by default) are fetched into the shared model
  directories by the same core functions the desktop app calls. Clip downloads
  verify size/checksums and publish atomically; WD14 downloads use the ordered
  mirror fallback (`auto` → ModelScope → hf-mirror → Hugging Face), stage
  files, verify non-empty output and publish atomically. `--read-only` refuses
  downloads (`read_only`, exit 5); unknown ids return `model_not_found` (exit
  3). Downloads never start implicitly.

## Multi-library, Git LFS and cross-device manifests (M6)

### Library registry

```bash
omera-cli libraries create Studio /mnt/nas/studio
omera-cli libraries add Studio /mnt/nas/studio
omera-cli libraries list
omera-cli libraries switch Studio
omera-cli --library Studio info
omera-cli libraries remove Studio
```

- The registry is additive and lives beside `library-location.json` in the
  app-data directory. `create` makes a new `<slug>.omera.db` (for example
  `studio.omera.db`) with a fresh `library_id`; it refuses a directory that
  already contains any `omera.db` or `*.omera.db` and never overwrites files.
  `add` validates that the path is an existing `<name>.omera.db` or legacy
  `omera.db` (a file, or a directory containing exactly one) with a supported
  schema and a stored `meta.library_id`; `remove` edits only the registry
  entry (`data_deleted: false`) and never deletes data.
- Duplicate names, ids or database paths return `library_exists` (exit 4);
  reserved selectors (`active`, `default`) and malformed input return
  `invalid_library` (exit 1); unrelated database file names return
  `invalid_path` (exit 1). Switching validates the database identity and
  updates the active selection (`library_identity_mismatch` on drift).
- Commands accept `--library <name|id>` and resolve the selected database
  handle before opening it; read-only commands remain read-only.

### Git LFS awareness

Git LFS pointer files (`version https://git-lfs.github.com/spec/v1`,
`oid sha256:...`, `size ...`) are detected during scan before magic-byte or
extension container detection:

- A pointer is indexed with container `git_lfs`, `availability: remote_only`,
  `storage_backend: git_lfs`, `content_sha256` set to the pointer's `oid`, and
  `remote_size_bytes` set to the expected object size. It is never parsed as an
  image or passed to metadata extraction.
- `assets availability <ID...>` probes the filesystem live and reports
  `availability`, `storage_backend`, `exists_on_disk`, `is_lfs_pointer`,
  `pointer_oid`, `pointer_size_bytes`, `content_sha256` and `remote_size_bytes`.
- `assets fetch <ID...>` is the explicit on-demand fetch. It looks up the
  verified object in the repository's `.git/lfs/objects/<aa>/<bb>/<oid>` store
  and publishes it atomically, or falls back to `git lfs pull --include <path>`
  with prompts disabled. The object must match the pointer's SHA-256 oid and
  size before the row is updated. A fetched file becomes `availability: local`,
  `storage_backend: local`, and its container/metadata/size are refreshed.
  Missing local objects, absent repositories, checksum mismatches and failed
  git pulls are reported per item (`failed`, with an error code/message) while
  the pointer remains untouched. Fetch is refused with `--read-only`.
- Managed import and drag/drop ingest refuse undownloaded pointers with a
  message naming the oid and size instead of copying or indexing pointer text
  as media.
- `assets hash [IDs...] [--limit N] [--detach]` fills `content_sha256` for
  unhashed assets (or explicit ids) through a persisted, resumable `hash` job
  (permission `ingest` in MCP terms; refused with `--read-only`). It is the
  backfill companion to `find-duplicates` / MCP `find_duplicates`, which group
  present files by `content_sha256` and list unhashed ids separately
  (`unhashed_file_ids`, `unhashed_count`). Scans do not hash by default, so
  duplicate inspection over a freshly scanned library starts with `assets
  hash` (or the desktop's lazy `backfill_content_hashes`).

### Cross-device manifests and path remapping

```bash
omera-cli libraries export-manifest --out library-manifest.json
omera-cli libraries import-manifest library-manifest.json \
  --map <root_id-a>=/Volumes/Assets/one --map <root_id-b>=/Volumes/Assets/two \
  --dry-run
```

- Portable manifests (`manifest_version: 1`, `kind: omera.library.manifest`)
  contain `library_id`, roots (`root_id`, name) and assets keyed by
  `(library_id, root_id, relative_path)` with `asset_id`, `content_sha256`,
  `container`, `availability`, `storage_backend` and `remote_size_bytes`.
  Two roots with the same `relative_path` are disambiguated by `root_id`; no
  device-local `file_id` or absolute path is written.
- Curation is carried in four top-level arrays, all omitted when empty and
  optional on import so manifests written before curation still load:
  - `tags`: `{ name, color }` for every tag definition, including unused ones.
  - `albums`: `{ name, description }` for every user album (system albums are
    not exported).
  - `curation`: one row per asset with any curation, keyed by `asset_id`:
    `tags` (names), `albums` (names), `rating` (1–10 or null), `favorite`,
    `nsfw`, `notes`, `stack_id` and `stack_order`.
  - `folder_tags`: `{ root_id, tags, inherit_tags }` for folders that carry
    folder tags or tag inheritance.
  The export result reports `tag_count`, `album_count`, `curation_count` and
  `folder_tag_count`.
- `libraries import-manifest` restores curation after resolving assets and
  roots: missing tags and albums are created (an existing tag's empty color or
  album's empty description is filled; existing values are kept), tag and
  album membership is added idempotently, and rating, favorite, NSFW flag,
  notes and stack membership are set on the local row. Rows whose `asset_id`
  does not resolve locally are skipped. The result reports `tags_created`,
  `tags_existing`, `albums_created`, `albums_existing`, `curation_imported`,
  `curation_skipped`, `folder_tags_imported`, `folder_tags_skipped`,
  `stacks_imported` and `stacks_skipped`; `--dry-run` reports the same counts
  without writing. Re-importing the same manifest never duplicates tags,
  albums, memberships or stacks.
- `libraries import-manifest` checks the manifest `library_id` against the
  opened library (`manifest_library_mismatch`, exit 4) unless
  `--adopt-library-id` is passed. Explicit `--map <root_id>=<path>` bindings
  register a missing root with the same `root_id`, rebind an existing root to
  the mapped local directory, or report `root_path_conflict` when another
  folder already owns that path. Unmapped roots report assets as
  `unmatched` (`root_unmapped`).
- For each manifest asset the importer resolves the local file from
  `(root_id, relative_path)`: an existing row at that location is `matched`
  (same `asset_id`) or `linked` to the manifest asset id (refusing collisions
  with `asset_id_conflict`); a local file without a row is `indexed` at the
  mapped path with the manifest asset id; missing files report `unmatched`
  (`file_missing`). `--dry-run` reports `would_register`, `would_remap`,
  `would_link`, `would_index` and unmatched/conflict counts without writing.
  Relative paths are validated and cannot escape the mapped root.
- `folders remap <ROOT_ID> <NEW_PATH>` updates one device's root mapping,
  folder path, indexed file absolute paths, and present/missing state (files
  absent at the new path become `missing`; present files stay `local`). Media
  is not moved; the operation only repairs local path mapping. A conflicting
  destination path returns `path_conflict` (exit 4).

## Asset relations and compare (M7)

```bash
omera-cli relations add 10 11 --kind transparent --note "cutout"
omera-cli relations add 10 12 --kind pixel
omera-cli related 10
omera-cli relations list --file 11
omera-cli relations remove 11 10 --kind original
omera-cli compare 10 12 --include-raw
```

- Relations are directed edges stored in `file_relations` (schema v27) keyed
  by the stable `asset_id` of both sides, so they survive rescans, renames and
  moves. Supported kinds: `original`, `transparent`, `pixel`, `psd`, `final`,
  `derived`, `edit`, `version` (aliases such as `transparent_cutout`,
  `final_export` and `edited` are accepted).
- `relations add` rejects self-relations (`self_relation`, exit 1), duplicate
  edges (`relation_exists`, exit 4) and unknown file ids (`file_not_found`,
  exit 3). A reverse edge is distinct from the forward edge. `relations
  remove` deletes only the relation row (`files_deleted: 0`) and returns
  `relation_not_found` (exit 3) when nothing matched. Mutations are refused
  with `--read-only` and use the `organize` permission in MCP.
- `related <ID>` keeps the M2 stack-member list (`members`, `total`,
  `nsfw_excluded`, `truncated`) and adds `relations` (with `id`, `kind`,
  `direction` `outgoing`/`incoming`, `note`, `from_asset_id`/`to_asset_id`,
  `file_id`, `file_exists`, `is_nsfw`), `relations_total`,
  `relations_nsfw_excluded` and `relations_truncated`. NSFW-related files are
  hidden unless `--include-nsfw` is passed, matching the NSFW default.
- `compare` and MCP `compare_files` share one implementation: per-file
  attributes plus flattened `metadata.*` values, `differences` keyed by field,
  `equal_fields` and `all_equal`. Comparing related versions works exactly like
  comparing any other pair and supports `--include-raw` / `include_raw`.
- Manifest inclusion: `export-manifest` JSON documents and results include a
  `relations` array for the selected assets; portable `libraries
  export-manifest` manifests include a top-level `relations` array
  (`from_asset_id`, `to_asset_id`, `kind`, `note`) and `libraries
  import-manifest` restores edges whose two assets resolve locally
  (`relations_imported`, `relations_skipped`; duplicates are skipped
  idempotently). CSV export manifests keep their stable column layout.

## Curation in portable manifests

```bash
omera-cli libraries export-manifest --out library-manifest.json
omera-cli libraries import-manifest library-manifest.json --dry-run
omera-cli libraries import-manifest library-manifest.json
```

- Tags (`name`, `color`), user albums (`name`, `description`), per-asset
  curation (`tags`, `albums`, `rating`, `favorite`, `nsfw`, `notes`,
  `stack_id`, `stack_order`) and folder tags (`root_id`, `tags`,
  `inherit_tags`) travel in the portable manifest keyed by `asset_id` (and
  `root_id` for folders). The single-library `export-manifest` JSON adds a
  per-asset `curation` array for the selected ids; CSV keeps its columns.
- `libraries import-manifest` restores curation for every asset that resolves
  locally, creates missing tags and albums, and never duplicates tags, album
  memberships or stacks on a re-run. Existing tag colors and album descriptions
  are kept; only empty ones are filled. `--dry-run` writes nothing and reports
  the same counts as the real run. Manifests written before curation fields
  existed (no `tags`, `albums`, `curation` or `folder_tags` keys) still import.
- The result adds `tags_created`, `tags_existing`, `albums_created`,
  `albums_existing`, `curation_imported`, `curation_skipped`,
  `folder_tags_imported`, `folder_tags_skipped`, `stacks_imported` and
  `stacks_skipped`; `libraries export-manifest` adds `tag_count`,
  `album_count`, `curation_count` and `folder_tag_count`.

## Version management (M7+)

```bash
omera-cli versions add 10 11 --label "v2 sketch"
omera-cli versions add 10 12 --label "v3 final"
omera-cli versions final 12
omera-cli versions list 10
omera-cli versions compare 10
omera-cli versions remove 11
```

- Version groups live in `asset_versions` (schema v28) keyed by stable
  `asset_id`; the group id is the anchor asset id. Adding a file to a group
  makes the anchor a member too. At most one member per group can be final
  (partial unique index); marking another final clears the previous marker.
- `versions add` rejects self-adds (`self_version`, exit 1), missing files
  (`file_not_found`, exit 3) and members of another group (`version_exists`,
  exit 4); a failed add leaves no stray anchor membership. Re-adding an
  existing member updates its label.
- `versions list <ID>` works from any group member and reports
  `in_group`, `group_id`, `is_final`, `label`, `final_asset_id`, `versions`
  (each with `asset_id`, `group_id`, `label`, `is_final`, `is_current`,
  `file_id`, `path`, `is_nsfw`, `container`, `size_bytes`, `content_sha256`)
  and `nsfw_excluded` (NSFW members are hidden unless `--include-nsfw`).
- `versions final` on an asset outside any group creates a single-member
  group; `versions unmark` clears only the marker; `versions remove` drops the
  membership row (`files_deleted: 0`) and returns `version_not_found` (exit 3)
  when the file is not in a group. Mutations are refused with `--read-only`.
- `versions compare <ID>` compares the file with its group's final member (or
  the first other member when none is final) using the same engine as
  `compare`/`compare_files`; `versions compare <ID> <ID>` compares explicit
  files. A lone asset returns `version_not_found`.
- File DTOs (`search`, `show`, `resolve`, `get_file`) include an optional
  `version` object (`group_id`, `label`, `is_final`) when the asset belongs to
  a group. `export-manifest` JSON and results add `versions` (keyed by asset
  id) and `final_asset_ids`; portable `libraries export-manifest` manifests
  include a `versions` array and `libraries import-manifest` restores version
  rows and final markers for assets that resolve locally
  (`versions_imported`, `versions_skipped`).

## External generation record import (M7)

```bash
omera-cli metadata import records.json --dry-run
omera-cli metadata import records.json
omera-cli metadata import records.json --overwrite
cat records.json | omera-cli metadata import -
```

- Input is a JSON array of records (or `{ "records": [...] }` / `{ "items":
  [...] }` / a single record object; `-` reads stdin). Each record matches one
  existing file by `file_id`, then `asset_id`, then `content_sha256`:
  - `unmatched`: no file matches the id/hash, or no target key is present;
  - `ambiguous`: more than one file shares the `content_sha256`;
  - `invalid`: the record is not an object, has no target key, or carries no
    generation fields.
- Metadata fields mirror the `ExtractedMetadata` DTO (flat, or nested under
  `metadata`): `format` (`a1111`, `invokeai`, `novelai`, `sd`, `fooocus`,
  `comfyui`, `easydiffusion`, `stableswarm`), `prompt`, `negative_prompt`
  (or `negativePrompt`), `parameters`, `raw`, `model_name` (or `model`),
  `model_hash`, `sampler`, `seed` (string or number), `steps`, `cfg_scale`
  (or `cfg`), `guidance_scale`, `distilled_cfg_scale`, `shift`,
  `schedule_type`, `clip_l_prompt`, `t5xxl_prompt`, `width`, `height`,
  `duration_seconds`, `fps`, `video_codec`.
- Existing embedded metadata is **never overwritten** unless `--overwrite` /
  `overwrite: true` is passed: a file with generation metadata is reported as
  `skipped_existing`. With `--overwrite`, imported fields merge over the
  existing metadata and unset fields are preserved. The NSFW flag is
  recomputed from the merged metadata.
- Imported records become searchable like embedded metadata (`model:`,
  `sampler:`, prompt text, etc.). `--dry-run` opens the library read-only,
  reports `would_import`, and writes nothing; `--read-only` refuses real
  imports while allowing `--dry-run`. The result reports `records`,
  `matched`, `imported`, `skipped_existing`, `unmatched`, `ambiguous`,
  `invalid`, `changed` and per-item `items` with `status`, `file_id` and the
  imported `fields`.

## Multi-file project assets (M8+)

```bash
omera-cli projects
omera-cli projects show <project-id|asset-id|manifest-path>
```

- Scan recognizes project directories by their manifest: Live2D
  `.model3.json` / `.model.json` (`kind: "live2d"`) and generic
  `.omera-project.json` (`kind: "generic"`). Each directory is indexed as one
  project asset with a stable `project_id` and `asset_id`, keyed by
  `(root_id, relative_dir)` so rescans keep identity.
- Every file under the project directory becomes a member with a role:
  `manifest`, `model` (`.moc3`/`.moc`), `physics` (`physics3.json`),
  `motion` (`.motion3.json`), `expression` (`.exp3.json`), `pose`
  (`.pose3.json`), `display_info` (`.cdi3.json`), `userdata`
  (`.userdata3.json`), `texture` (textures or `textures/` images), `image`,
  `audio`, or `other`. Hidden directories are skipped.
- Media members that are also indexed file rows (textures, covers) link to
  their `file_id`; a member move keeps that link and updates the member path on
  rescan, so the project stays intact. Removing a member file removes it from
  the project on rescan; removing the manifest prunes the project. Scan job
  results report the synced `projects` count.
- File DTOs (`search`, `show`, `resolve`, `get_file`) include a `project`
  object (`project_id`, `asset_id`, `kind`, `name`, `manifest_path`,
  `relative_dir`, `member_count`) for linked media members.
- `projects list` returns `projects` and `total`; `projects show` returns the
  project identity plus `members` (relative path, path, role, size, linked
  `file_id`, `linked`, `exists_on_disk`, `media_file` summary) and `roles`
  counts. Unknown selectors return `project_not_found` (exit 3).
- `export-manifest` JSON and results include `projects` with members for
  selected member assets; portable `libraries export-manifest` manifests
  include `projects` (with member `asset_id` links where available) and
  `project_count`.

## IP character taxonomy (M8+)

```bash
omera-cli taxonomy set 10 11 --character Miku --costume "school uniform" --style anime
omera-cli taxonomy set 10 --expression smile --action running
omera-cli taxonomy list 10
omera-cli taxonomy values --dimension character
omera-cli search "character:miku style:anime"
omera-cli taxonomy clear 10 --dimension action
omera-cli taxonomy clear 10
```

- Structured attributes live in `file_taxonomy` (schema v30) keyed by stable
  `asset_id`, so they survive rescans, moves and cross-device manifest import.
  Dimensions: `character`, `costume`, `expression`, `action`, `style`
  (`art_style` is an accepted alias). Existing tags and smart albums remain
  unchanged and compatible.
- `taxonomy set` updates only the dimensions passed; a blank value clears that
  dimension. Values are trimmed and stored as entered; empty attributes remove
  the row. The result reports `matched`, `succeeded`, `failed`, `changed` and
  per-item `items` with the resulting `taxonomy`; unknown file ids fail per
  item (`file_not_found`). `taxonomy clear` clears one `--dimension` or all
  dimensions (`dimension: null` in the result). Both refuse `--read-only`.
- `taxonomy list <ID>` returns the file's attributes (null when unset), plus
  `file_id`, `asset_id` and `path`. File DTOs (`search`, `show`, `resolve`,
  `get_file`) include a `taxonomy` object when any dimension is set.
- `taxonomy values [--dimension <dim>]` returns distinct values with file
  counts (case-insensitive merge, stored spelling reported) from
  `character_taxonomy` and any values present only on files.
- Search tokens `character:`, `costume:`, `expression:`, `action:` and
  `style:` (alias `art_style:`) match the corresponding dimension
  case-insensitively and combine with every other query token/filter. The
  frontend parser (`src/utils/search.ts`) mirrors these tokens; the shared
  `SearchCriteria` carries them as optional fields.
- Manifests: `export-manifest` JSON and results include `taxonomy` rows for the
  selected assets; portable `libraries export-manifest` manifests include a
  top-level `taxonomy` array (`asset_id`, dimensions) and `libraries
  import-manifest` restores attributes for assets that resolve locally
  (`taxonomy_imported`, `taxonomy_skipped`), preserving existing local values
  for dimensions absent from the manifest.

## MCP server (M2)

```bash
omera-cli mcp
omera-cli --library active mcp
omera-cli mcp --allow preview,organize --library Huayuqi
```

`omera-cli mcp` speaks newline-delimited JSON-RPC 2.0 / MCP over stdio. It
opens no network listener. stdout carries only protocol messages; diagnostics
and startup failures go to stderr with the CLI exit codes. It supports
`initialize` (protocol versions `2025-06-18`, `2025-03-26`, `2024-11-05`),
`ping`, `tools/list`, `tools/call`, notifications and structured tool errors.

Example client configuration (MCP clients that launch stdio servers):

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

Enable additional capabilities by extending `args`, e.g.
`["mcp", "--allow", "organize,export", "--library", "Huayuqi"]`.

### Permissions

MCP is least-privilege by default: only `read` is granted. `--allow` takes a
comma-separated list, may be repeated, and `read` is always implied. There is
no blanket write switch; capabilities are independent:

| Permission | Capabilities in the RFC |
| --- | --- |
| `read` (default) | Search, metadata, lists, stats, resolve, duplicates, compare, related files, `list_relations`, `list_versions`, `compare_versions`, `get_taxonomy`, `list_taxonomy_values`, `list_projects`, `get_project`, `get_asset_availability`. |
| `preview` | Thumbnails and contact sheets (image content); image-returning compare (M2, #506). |
| `organize` | Tags, albums, ratings, favorites, NSFW flags (M3), asset relations (`add_relation`, `remove_relation`; M7), versions (`add_version`, `mark_final_version`, `unmark_final_version`, `remove_version`; M7+), external metadata (`import_metadata`; M7), taxonomy (`set_taxonomy`, `clear_taxonomy`; M8+). |
| `ingest` | Add folder, scan, copy import, `fetch_assets` (Git LFS fetch); move-import also needs `move` (M4/M6). |
| `export` | Transform, export, export manifest; overwrite also needs explicit opt-in and a plan (M4). |
| `move` | Move files; `import --move` also needs `ingest` (M4). |
| `trash` | Trash files and cull (M4). |
| `models` | Model downloads, embedding indexing, auto-tag inference; writing tags also needs `organize` (M5). |

Combined operations require every applicable permission (`ingest` + `move`
for move-import, `models` + `organize` for auto-tag writes, `read` +
`preview` for image compare); a single permission never implies another.
`--read-only` restricts the MCP session to `read` even if `--allow` also
lists other permissions. `tools/list` exposes only permitted, implemented
tools; calling a known tool without its permission returns a tool error with
code `permission_denied`; unknown tool names return JSON-RPC invalid-params
(`-32602`).

### Library pinning and allowed-library sets

The server resolves `--library` / `--db` / `--data-dir` / active library once
at startup and pins that library as its primary scope. Every tool accepts an
optional `library` argument, but it is accepted only when it names the primary
library (`active`, `default`, its `library_id`, or a registered name with that
id) or a library explicitly allowed with `--allow-libraries <name|id,...>`; any
other selector returns a tool error with code `library_not_allowed`.

- With no `--allow-libraries`, only the pinned library is servable (single
  library behavior). Each allowed selector is resolved through the registry at
  startup and must exist (`library_not_found`, exit 5, fails closed); unknown
  or conflicting selectors stop the server before serving.
- When a tool call selects an allowed library, the command, database read/write
  handle, job worker, previews and inference all use that library's database and
  data directory; `library_info` reports the scoped `library_id` plus
  `allowed_libraries` and `library_scope: "pinned" | "allowed_set"`.
- The allowed set remains a security boundary: the selected library is
  validated on every call; jobs live in their library's database and job
  authority checks the scoped `library_id`, so a session cannot act on another
  library's files, plans, or jobs through an allowed selector.

### M2 tools

All M2 tools are read-only (`readOnlyHint: true`, `destructiveHint: false`).
Each takes the optional `library` selector and returns structured JSON both as
a text content block and as `structuredContent`.

- `library_info` — library path/schema/counts plus `granted_permissions`,
  `allowed_tools` and `library_pinned`.
- `library_stats` — counts, missing count and prompt insights (`limit` 1–100).
- `list_folders`, `list_tags`, `list_albums`, `list_models`.
- `search_files` — structured query plus `folder_id`, `album_id`, `tag`,
  `favorite`, `nsfw`, `include_nsfw`, `stack_id`, `limit` (default 50, max
  200), `offset`, `cursor`, `sort`, `direction`. NSFW items are excluded by
  default (`nsfw_excluded` reports omitted matches); an explicit `nsfw: true`
  without `include_nsfw: true` returns `nsfw_opt_in_required`.
- `get_file` — one file with identity fields (`raw: true` includes raw
  parameters/workflow).
- `get_files` — bounded batch of 1–100 file ids.
- `resolve_path` — resolve a file id, exact path, or path/name query.
- `find_duplicates` — groups present files by `content_sha256`, reports files
  without a hash separately (`unhashed_file_ids`, `unhashed_count`), and
  honors `include_nsfw`. Groups are bounded (`limit` default 50, max 200;
  max 100 files listed per group; max 100 unhashed ids).
- `compare_files` — compare 2–10 files, returning `differences`,
  `equal_fields` and `all_equal` over attributes and flattened metadata
  (`content_sha256`, `container`, `size_bytes`, `rating`, `is_favorite`,
  `is_nsfw` and `metadata.*`). Parameters are compared by default; `raw`
  metadata is included with `include_raw: true`.
- `get_related_files` — stack members for a file in stack order plus explicit
  asset relations (`relations`, `relations_total`, `relations_nsfw_excluded`,
  `relations_truncated`), honoring `include_nsfw` for both.
- `get_thumbnail` (permission `preview`) — render one bounded PNG thumbnail
  (`file_id`, optional `max_edge` 16–512 default 512, optional `include_nsfw`)
  and return an MCP `image/png` content block plus metadata in the text block
  and `structuredContent` (`file_id`, `asset_id`, identity fields, `file` DTO
  and `image` dimensions/bytes). NSFW media require `include_nsfw: true`.
- `get_contact_sheet` (permission `preview`) — render up to 25 numbered
  thumbnails (`file_ids`, optional `columns` 1–8 default 4, optional `max_edge`
  128–2048 default 2048, optional `include_nsfw`) into one bounded JPEG
  (`image/jpeg` content block, max 6 MiB) and return the index → file/asset
  mapping in `items` (`index`, `file_id`, `asset_id`, `library_id`, `root_id`,
  `relative_path`, `model`, `prompt`, `label`, tile rectangle). More than 25
  ids or an over-cap edge returns a `payload_too_large` tool error.

### M3 organize tools (permission `organize`)

Listed and callable only when `--allow organize` is granted (or the server is
not started with `--read-only`). They share the CLI write path and return the
same per-item outcome shape; annotations are `readOnlyHint: false`, with
`destructiveHint: true` only for `delete_album`.

- `tag_files` (`tag`, `file_ids`) / `untag_files` (`tag`, `file_ids`) — `tag`
  is a tag name or integer id; 1–10,000 file ids per call.
- `create_album` (`name`, optional `description`), `rename_album` (`album_id`,
  `name`), `delete_album` (`album_id`; never deletes files).
- `add_files_to_album`, `remove_files_from_album` (`album_id`, `file_ids`).
- `set_rating` (`file_ids`, `rating` 0–10; 0 clears).
- `set_favorite` (`file_ids`, `favorite`), `set_nsfw` (`file_ids`, `nsfw`).

Over 10,000 ids returns the tool error `payload_too_large`; an invalid rating
returns `invalid_rating`; an empty id array is a protocol invalid-params error.

### M4 export tools (permission `export`)

Listed and callable only with `--allow export` (and not `--read-only`). All
three are annotated `readOnlyHint: false`, `destructiveHint: true` because
they write files outside the library (never source originals without the
source-overlap guard).

- `transform_files` (`file_ids`, `format`, `out`, optional `max_edge`,
  `quality`, `metadata_policy`, `overwrite`, `dry_run`, `plan_id`,
  `wait_seconds`) runs the shared transform pipeline.
- `export_files` (`file_ids`, `format`, `out`, optional `quality` default 85,
  `privacy` default `strip_all_ai_metadata`, `sidecar` default `none`,
  `filename_template` default `{name}`, `max_edge`, `overwrite`, `dry_run`,
  `plan_id`, `wait_seconds`) runs the shared export pipeline.
- `export_manifest` (`file_ids`, `out`, optional `format` `json|csv`,
  `overwrite`) writes the identity manifest with per-asset `curation`
  (tags, albums, rating, favorite, nsfw, notes, stack) for the selected
  assets; 1–100 ids, over the cap returns `payload_too_large`. Full library
  curation export and import (tag/album definitions, folder tags, stacks) is
  the `omera-cli libraries export-manifest|import-manifest` pair; no MCP tool
  wraps the portable library manifest yet.

`dry_run` defaults to `false` for transform/export (unlike the destructive
library file tools) and `wait_seconds` (1–300) opts into an inline bounded
wait; without it the tool returns a detached job handle. Conflicting
destinations still require `--overwrite` semantics: a call with
`overwrite: true` and no `plan_id` returns the conflict plan
(`dry_run: true`, `plan_required: true`) and the caller executes it by passing
the same arguments plus `plan_id`. `dry_run: true` with `plan_id` and
`dry_run: false` without a plan for destructive tools are usage errors; for
transform/export `dry_run: true` + `plan_id` is likewise a usage error. Over
10,000 ids returns `payload_too_large`; an empty or non-integer id array is an
invalid-params protocol error.

### M4 job tools

- `list_jobs` (`limit` 1–200 default 50, optional `type` and `state`) and
  `get_job` (`job_id`) require only `read` and report owner-dead jobs as
  `interrupted`.
- `cancel_job` (`job_id`) and `resume_job` (`job_id`, optional
  `wait_seconds` 1–300) require the job's **complete recorded permission set**
  (and the pinned library); a session without it gets `permission_denied`.
  `resume_job` starts a detached worker and returns its handle by default; a
  `wait_seconds` bound waits inline and reports `timed_out` when the job is
  still running. A job that is not resumable returns `job_not_resumable`.

### M4 file-operation tools

- `add_folder` (`path`, optional `mode`, `source_path`, `ingest_action`,
  `grace_period_hours`, `auto_harvest`) requires `ingest`.
- `scan_folder` (optional `folder_id`, `wait_seconds` 1–300) requires `ingest`
  and returns a detached job handle by default; `wait_seconds` waits inline.
- `import_files` (`paths`, `folder_id`, optional `move`, `transform_spec`,
  `dry_run`, `plan_id`) requires `ingest`; setting `move: true` additionally
  requires `move` (`permission_denied` without it).
- `move_files` (`file_ids`, `destination_folder_id`, optional `dry_run`,
  `plan_id`) requires `move`; `trash_files` (`file_ids`, optional `dry_run`,
  `plan_id`) and `cull_files` (`stack_id`, `min_rating` 1–10, optional
  `dry_run`, `plan_id`) require `trash`.
- The four destructive tools (`import_files`, `move_files`, `trash_files`,
  `cull_files`) are annotated `destructiveHint: true` and `dry_run: true` is
  the default: with no `plan_id` they return the plan. Execution passes
  `dry_run: false` and `plan_id`; `dry_run: false` without a plan and
  `dry_run: true` with a plan are usage errors. A `min_rating` outside 1–10
  returns `invalid_rating`; over 10,000 ids/paths returns `payload_too_large`;
  an empty array is an invalid-params protocol error.

### M5 inference tools

- `semantic_search` (permission `read`) — `query` plus the same
  `folder_id`, `album_id`, `tag`, `favorite`, `nsfw`, `include_nsfw`,
  `stack_id`, `model`, `limit` and `offset` arguments as `search --semantic`.
- `similar_files` (permission `read`) — `file_id`, optional `model`, `limit`,
  `threshold` (-1..1), `include_nsfw`.
- `embeddings_status` (permission `read`) — optional `model`; returns the same
  status document as `embeddings status`.
- `index_embeddings` (permission `models`) — optional `folder_id`, `model`,
  `wait_seconds`; starts an `embeddings_index` job and returns a detached job
  handle by default or waits inline up to 300 seconds.
- `autotag_files` (permission `models`; `write: true` additionally requires
  `organize`) — `file_ids` (1–10,000), optional `model`, `threshold`,
  `character_threshold`, `write`, `wait_seconds`. Empty ids are an
  invalid-params protocol error; over 10,000 ids returns `payload_too_large`.
- `download_model` (permission `models`, refused in read-only sessions) —
  `model_id` and optional `mirror` (`auto`, `modelscope`, `hf-mirror`,
  `huggingface`). Errors map to `model_not_found` / `model_not_installed` /
  `download_failed`.
- `list_models` (existing read tool) now also reports `clip_models`,
  `tagger_models`, `downloadable_clip_models`, `downloadable_tagger_models`,
  `default_clip_model` and `default_tagger_model` alongside the legacy
  `checkpoint_models` and `inference_models` fields.
- `index_embeddings`, `autotag_files` and `download_model` are annotated
  `readOnlyHint: false`, `destructiveHint: false`; the read inference tools keep
  `readOnlyHint: true`. Model management errors never leak model file contents
  or stack traces.

Malformed argument types/unknown arguments return JSON-RPC invalid-params
(`-32602`) without terminating the server. Preview caps (more than 25 contact
sheet ids, an edge above the cap, or encoded output above its byte cap) return
tool error `payload_too_large`; other domain errors map to the CLI error codes
inside a tool result with `isError: true`. Previews never write the library
database or source media and take no output path in MCP. Write tools arrive in
their milestones with the same permission checks.

### M6 availability and Git LFS tools

- `get_asset_availability` — permission `read`, read-only. Accepts
  `file_ids` (1–10,000) and returns live `availability`, `storage_backend`,
  `exists_on_disk`, `is_lfs_pointer`, `pointer_oid`, `pointer_size_bytes`,
  `content_sha256` and `remote_size_bytes` per asset.
- `fetch_assets` — permission `ingest`, non-destructive write. Accepts
  `file_ids` (1–10,000), materializes Git LFS pointers after SHA-256/size
  verification, refreshes availability, and returns per-item `fetched` /
  `already_local` / `failed` outcomes. Refused in `--read-only` sessions.

### M7 relation tools

- `list_relations` — permission `read`, read-only. Optional `file_id` restricts
  to relations touching that file's asset; returns `relations` and `total`.
- `add_relation` — permission `organize`, non-destructive write. Accepts
  `from_file_id`, `to_file_id`, `kind`, optional `note`; creates an
  asset-id-keyed relation and returns the relation plus both endpoints.
- `remove_relation` — permission `organize`, destructive write (relation only).
  Accepts either `relation_id` or all of `from_file_id`, `to_file_id`, `kind`.
- `compare_files` — permission `read`; works across related versions and
  returns `files`, `differences`, `equal_fields` and `all_equal`.

### M7+ version tools

- `list_versions` — permission `read`, read-only. Accepts `file_id` and
  optional `include_nsfw`; returns the group history and final marker.
- `compare_versions` — permission `read`, read-only. Accepts `file_id` (compare
  with the group's final/other member) or explicit `file_ids` (2–10), plus
  optional `include_raw`; shares `compare_files` semantics.
- `add_version` — permission `organize`, non-destructive write. Accepts
  `anchor_file_id`, `file_id`, optional `label`.
- `mark_final_version`, `unmark_final_version` — permission `organize`,
  non-destructive writes; accept `file_id`.
- `remove_version` — permission `organize`, destructive write (membership
  only; never deletes files). Accepts `file_id`.

### M7 external metadata tool

- `import_metadata` — permission `organize`, non-destructive write. Accepts
  `records` (1–10,000 record objects), optional `overwrite` (default false)
  and `dry_run` (default false); returns the same per-item summary as the CLI
  command (`imported`, `skipped_existing`, `unmatched`, `ambiguous`,
  `invalid`, `items`). Over-limit batches return `payload_too_large`.

### M8+ project tools

- `list_projects` — permission `read`, read-only. Lists project assets with
  member and linked-media counts.
- `get_project` — permission `read`, read-only. Accepts `project_id` (project
  id, project asset id or manifest path) and returns the project with members.

### M8+ taxonomy tools

- `get_taxonomy` — permission `read`, read-only. Accepts `file_id`; returns the
  asset's taxonomy attributes.
- `list_taxonomy_values` — permission `read`, read-only. Optional `dimension`
  (`character`, `costume`, `expression`, `action`, `style`); invalid
  dimensions are protocol errors.
- `set_taxonomy` — permission `organize`, non-destructive write. Accepts
  `file_ids` (1–10,000) and any of `character`, `costume`, `expression`,
  `action`, `style` (empty string clears); requires at least one dimension.
- `clear_taxonomy` — permission `organize`, non-destructive write. Accepts
  `file_ids` and optional `dimension` (omit to clear all).

## JSON output contract

With `--json` every command returns one versioned envelope on stdout:

```json
{ "schema_version": 1, "ok": true, "data": { } }
```

Errors:

```json
{ "schema_version": 1, "ok": false, "error": { "code": "library_not_found", "message": "…" } }
```

Exit codes: `0` success, `1` domain error (`preview_failed`,
`invalid_rating`, `invalid_metadata_import`, `self_relation`, `self_version`),
`2` usage error / payload too large, `3` not found
(`file_not_found`, `tag_not_found`, `album_not_found`, `source_missing`,
`project_not_found`, `relation_not_found`, `version_not_found`),
`4` conflict (`already_exists`, `library_exists`, `manifest_library_mismatch`,
`relation_exists`, `version_exists`, `path_conflict`, `operation_in_progress`, plan conflicts
`plan_stale` / `plan_mismatch` / `plan_expired` / `plan_used`,
`destination_exists`), `5` refused (`library_not_found`,
`schema_upgrade_required`, `schema_too_new`, `nsfw_opt_in_required`,
`preview_output_conflict`, `read_only`, `permission_denied`,
`system_album_read_only`, `library_not_allowed`, `library_access_unavailable`,
`model_not_installed`).

Batch calls accept at most 10,000 items (`show` in M1); `search` limits are 50
by default and 200 maximum. Over-limit requests return `payload_too_large`.

## NSFW default

Unlike the desktop gallery (which blurs NSFW items in place), the CLI excludes
NSFW matches from search results by default because scripts have no visual
blur. Search output reports `total` for the returned set and `nsfw_excluded`
for matching NSFW rows omitted (`total + nsfw_excluded` = all matches). Pass
`--include-nsfw` to include NSFW rows (`nsfw_excluded` becomes `0`). An
explicit NSFW filter (`--nsfw`, `nsfw:true`, `is:nsfw`) without
`--include-nsfw` returns `nsfw_opt_in_required` (exit 5). `show` and `get_file`
by id are allowed; previews (`thumbnail`, `contact-sheet`, `get_thumbnail`,
`get_contact_sheet`) require the explicit opt-in for NSFW items.

## Asset identity fields

File objects returned by `search`, `show` and `resolve` include:

- `asset_id` — persistent UUID stored on the file row, assigned once and kept
  across rescans, renames and moves (schema v24).
- `library_id` — stable library identity stored in `meta` (`library_id`).
- `root_id` — stable identity of the registered folder root (null for unfiled
  items).
- `relative_path` — path relative to the registered root, using `/` (null for
  unfiled items).
- `content_sha256` — the stored SHA-256 content hash, or null until hashed.
- `availability` — `local`, `missing` (the stored missing marker), or
  `remote_only` (an undownloaded Git LFS pointer; `assets availability` /
  `get_asset_availability` checks the local filesystem live).
- `storage_backend` — `local` or `git_lfs` for undownloaded Git LFS pointer
  assets. For pointers `content_sha256` is the pointer's `oid sha256:` value
  and `remote_size_bytes` is the expected object size.
- `remote_size_bytes` — expected remote object size for Git LFS pointer rows,
  otherwise null.

Explicit asset relations are keyed by `asset_id`, so they survive rescans,
renames, moves and cross-device manifest import.
`(library_id, root_id, relative_path)` is the unambiguous location key when a
library has several roots and is the cross-device manifest matching key.
`libraries export-manifest` / `libraries import-manifest` exchange portable
asset identity with stable `asset_id` and per-device `root_id` mappings, plus
tags, albums, ratings, favorites, notes, NSFW flags, stacks and folder tags;
`folders remap` updates local path bindings without moving media.

## Known limitations

- M5 covers semantic search, visual similarity, embedding status/indexing,
  WD14 auto-tagging and explicit model downloads. Inference models are not
  bundled; installation is explicit via `models download <id>` or the desktop
  app. Indexing/auto-tag jobs process images sequentially per model with
  bounded storage batches (no background-thread model pool yet). WD14 mirror
  artifacts have no pinned checksums upstream, so verification checks non-empty
  staged files and publishes atomically; clip manifest entries verify pinned
  SHA-256 checksums when present. Transform/export jobs do not take the
  library file-operation lock because they only write to their explicit
  `--out` directory.
- M6 adds the multi-library registry, `--allow-libraries` MCP scopes, Git LFS
  pointer awareness with explicit verified fetch, portable cross-device
  manifests and `folders remap`; M7 adds asset relations, version management,
  compare and external metadata import; M8+ adds multi-file project assets and
  the IP character taxonomy.
- M2 field acceptance against the real Huayuqi asset set in Berry Workspace
  is recorded in [M2_FIELD_ACCEPTANCE.md](M2_FIELD_ACCEPTANCE.md) (programmer
  avatars, 25-image numbered contact sheet, pixel-smile draft finding, version
  compare, duplicate inspection after `assets hash`, standard reference
  selection). Publishing a separate Preview installer remains a release step;
  the acceptance ran with the local `omera-cli` build.
- Scans do not compute `content_sha256`; duplicate inspection over a freshly
  scanned library starts with `assets hash` (or the desktop's lazy
  `backfill_content_hashes`), and `find-duplicates` / MCP `find_duplicates`
  report unhashed rows separately until then.
- Git LFS fetch is explicit and offline-verifiable: it reads the repository's
  local `.git/lfs/objects` store or runs `git lfs pull` without terminal
  credential prompts. It does not implement its own LFS HTTP batch client;
  missing objects or repository credentials surface as per-item `failed`
  outcomes. WD14/LFS network authentication remains git's responsibility.
- Portable manifest import matches by `(root_id, relative_path)`; it links or
  indexes files that exist under mapped local roots and reports unmatched
  entries instead of creating phantom remote rows. `--adopt-library-id` adopts
  the manifest's library id when bootstrapping a fresh device library.
- Scan ignores dot-prefixed files and hidden directories, including macOS
  `._*` AppleDouble resource-fork files that carry a media extension but are
  not images.
- Move-import moves only the source media file to the OS trash after the
  managed copy is verified; source sidecars that were copied into the vault
  are left in the source directory rather than trashed.
- Scan jobs are created by `scan`/`scan_folder`; a detached worker survives CLI
  or MCP exit, and interrupted workers are reported as `interrupted` until
  `jobs resume`.
- The `app_running_hint` is a best-effort process-name check and may be `null`
  when the lookup tool is unavailable.
- Packaging: `omera-cli` ships as a signed archive beside the desktop
  installers (see [Release archives](#release-archives)); the desktop installer
  does not bundle it and does not add it to `PATH`. Unzip the archive for your
  platform and reference the absolute path in MCP client configurations
  (`"command": "/path/to/omera-cli", "args": ["mcp"]`), or put it on `PATH`
  yourself.
