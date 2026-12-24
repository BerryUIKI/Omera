# Omera CLI and MCP (M1 read-only, M2 MCP and previews, M3 metadata writes)

`omera-cli` is a local command-line and stdio MCP front-end for an Omera
library. It opens `omera.db` directly through `omera-storage`; the desktop app
does not need to be running. M1 delivered the read-only CLI commands and shared
storage foundation; M2 adds the stdio MCP server with granular permissions,
library pinning, read/search tools and preview image tools (bounded thumbnails
and numbered contact sheets). M3 adds the metadata write commands and the
`organize` MCP tools (tags, albums, ratings, favorites, NSFW flags). This
implements the [CLI/MCP RFC](CLI_MCP_RFC.md)
([#501](https://github.com/BerryUIKI/Omera/issues/501)). Jobs, dry-run plans,
file operations and inference follow in later milestones
([#508](https://github.com/BerryUIKI/Omera/issues/508) onward).

## Build and run

```bash
cargo build -p omera-cli --release
./target/release/omera-cli --help
```

## Library resolution

The CLI resolves the library the same way as the desktop app:

1. `--db <path>` — explicit `omera.db` path.
2. `--data-dir <dir>` — override the app-data directory (for example a
   portable or test profile).
3. The OS app-data directory joined with `com.berryuiki.omera`: `omera.db`, or
   the database selected in `library-location.json`.

`--library <name>` accepts `active` / `default` or the database's stored
`library_id`; the full multi-library registry arrives in M6. The CLI never
creates a library database implicitly: a missing path returns `library_not_found`
(exit 5).

## Locking and recovery

Locks are bound to the canonicalized library database identity (never to the
app-data directory), so the desktop app and CLI sharing one `omera.db` take the
same OS advisory lock even with different `--data-dir` values. Reads and search
are lock-free. File-mutating operations (scan, import, move, trash, cull,
harvest, cleanup, transform, export) take the exclusive file-operation lock;
migrations, restore and `recover` take the exclusive whole-library
schema/recovery lock, which also excludes file operations. Locks are released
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
| `search [QUERY...]` | Search with the app's structured query grammar plus `--folder`, `--album`, `--tag`, `--favorite`, `--nsfw`, `--sfw`, `--include-nsfw`, `--stack`, `--limit` (default 50, max 200), `--offset`, `--cursor <JSON>`, `--sort`, `--direction`. |
| `show <ID...> [--raw]` | Full metadata for one or more files. Raw `parameters`/`raw` metadata are omitted unless `--raw`. |
| `resolve <ID\|PATH>` | Resolve a file id, exact path, or path/name text to file records. |
| `folders` | Registered folders with `root_id` and file counts. |
| `tags [create|delete]` | List tags with counts, or `tags create <name> [--color <hex>]` / `tags delete <tag-id\|name>` (deleting a tag never deletes files). |
| `albums [create|rename|delete|add|remove]` | List albums, or manage albums and membership (`albums add <album-id> <file-ids...>`, `albums remove ...`); deleting an album never deletes files. |
| `files tag\|untag <TAG> <ID...>` | Attach or detach an existing tag (name or id) on files. |
| `rate <ID...> <1-10\|0>` | Set a ten-point rating; `0` clears it to null. |
| `favorite <ID...> on\|off` | Set or clear the favorite flag. |
| `nsfw <ID...> on\|off` | Set or clear the NSFW flag. |
| `models` | Checkpoint model statistics and installed inference-model directories. |
| `stats [--limit N]` | Library counts, missing-media count and prompt insights. |
| `libraries list` | Resolvable libraries (active/default until the M6 registry). |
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
| `read` (default) | Search, metadata, lists, stats, resolve, duplicates, compare, related files. |
| `preview` | Thumbnails and contact sheets (image content); image-returning compare (M2, #506). |
| `organize` | Tags, albums, ratings, favorites, NSFW flags (M3). |
| `ingest` | Add folder, scan, copy import; move-import also needs `move` (M4). |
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

### Library pinning

The server resolves `--library` / `--db` / `--data-dir` / active library once
at startup and pins that library for the session. Every tool accepts an
optional `library` argument, but it is accepted only when it names the pinned
library (`active`, `default` or its `library_id`); any other library returns a
tool error with code `library_not_allowed`. Serving multiple libraries is
planned for M6.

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
- `get_related_files` — stack members for a file in stack order, honoring
  `include_nsfw` and reporting `nsfw_excluded` and `truncated`.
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

Malformed argument types/unknown arguments return JSON-RPC invalid-params
(`-32602`) without terminating the server. Preview caps (more than 25 contact
sheet ids, an edge above the cap, or encoded output above its byte cap) return
tool error `payload_too_large`; other domain errors map to the CLI error codes
inside a tool result with `isError: true`. Previews never write the library
database or source media and take no output path in MCP. Write tools arrive in
their milestones with the same permission checks.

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
`invalid_rating`), `2` usage error / payload too large, `3` not found
(`file_not_found`, `tag_not_found`, `album_not_found`, `source_missing`),
`4` conflict (`already_exists`, `operation_in_progress`, plan conflicts
`plan_stale` / `plan_mismatch` / `plan_expired` / `plan_used`,
`destination_exists`), `5` refused (`library_not_found`,
`schema_upgrade_required`, `schema_too_new`, `nsfw_opt_in_required`,
`preview_output_conflict`, `read_only`, `permission_denied`,
`system_album_read_only`, `library_not_allowed`, `model_not_installed`).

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
- `availability` — `local` or `missing` (the stored missing marker).
- `storage_backend` — `local` (Git LFS awareness is planned for M6).

`(library_id, root_id, relative_path)` is the unambiguous location key when a
library has several roots.

## Known limitations

- M3 provides metadata writes; file operations, jobs, dry-run plans, transform,
  export and inference are delivered in M4–M5.
- M2's Preview release still requires field acceptance against the Huayuqi
  library in Berry Workspace (find programmer-style avatars, 25-image numbered
  contact sheet, first pixel-smile draft, version compare, duplicate
  inspection and standard-reference selection); tracked on
  [#506](https://github.com/BerryUIKI/Omera/issues/506).
- MCP serves a single pinned library per process; the allowed-library set and
  multi-library registry arrive in M6.
- The schema foundation for jobs, operation plans and the operation journal is
  migrated in v24 but not yet used by commands.
- The `app_running_hint` is a best-effort process-name check and may be `null`
  when the lookup tool is unavailable.
- No installer/PATH integration yet; invoke the built binary by path.
