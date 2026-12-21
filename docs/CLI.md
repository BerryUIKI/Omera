# Omera CLI and MCP (M1 read-only + M2 MCP server)

`omera-cli` is a local command-line and stdio MCP front-end for an Omera
library. It opens `omera.db` directly through `omera-storage`; the desktop app
does not need to be running. M1 delivered the read-only CLI commands and shared
storage foundation; M2 adds the stdio MCP server with granular permissions,
library pinning and read/search tools. This implements the
[CLI/MCP RFC](CLI_MCP_RFC.md) ([#501](https://github.com/BerryUIKI/Omera/issues/501)).
Preview image tools, writes, jobs and file operations follow in later
milestones ([#506](https://github.com/BerryUIKI/Omera/issues/506),
[#507](https://github.com/BerryUIKI/Omera/issues/507) onward).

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
creates a library database: a missing path returns `library_not_found`
(exit 5).

## Read-only database access

Every command opens the database with `Database::open_read_only`:
`SQLITE_OPEN_READ_ONLY`, `PRAGMA query_only = ON`, connection-local pragmas
only, and no migration. An older schema returns `schema_upgrade_required`; a
newer schema returns `schema_too_new` (both exit 5) without modifying the
database. Opening an older schema with the desktop app or a future
write-enabled CLI command applies pending migrations.

## Commands (M1)

| Command | Description |
| --- | --- |
| `info` | Library id, database path, schema version, versions, counts, model directories and a best-effort desktop-app-running hint. |
| `search [QUERY...]` | Search with the app's structured query grammar plus `--folder`, `--album`, `--tag`, `--favorite`, `--nsfw`, `--sfw`, `--include-nsfw`, `--stack`, `--limit` (default 50, max 200), `--offset`, `--cursor <JSON>`, `--sort`, `--direction`. |
| `show <ID...> [--raw]` | Full metadata for one or more files. Raw `parameters`/`raw` metadata are omitted unless `--raw`. |
| `resolve <ID\|PATH>` | Resolve a file id, exact path, or path/name text to file records. |
| `folders` | Registered folders with `root_id` and file counts. |
| `tags` | Tags with counts. |
| `albums` | User albums with counts. |
| `models` | Checkpoint model statistics and installed inference-model directories. |
| `stats [--limit N]` | Library counts, missing-media count and prompt insights. |
| `libraries list` | Resolvable libraries (active/default until the M6 registry). |
| `mcp [--allow <LIST>]` | Run the local stdio MCP server (read-only by default; see below). |

Global options: `--json`, `--compact`, `--quiet`, `--read-only`, `--db`,
`--data-dir`, `--library`, `-h/--help`, `-V/--version`.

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
| `preview` | Thumbnails and contact sheets (image content); image-returning compare (M2 Preview, #506). |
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

Malformed or oversized tool arguments return JSON-RPC invalid-params
(`-32602`) without terminating the server. Domain errors map to the CLI error
codes inside a tool result with `isError: true`. Previews/contact sheets
(`get_thumbnail`, `get_contact_sheet`) arrive with M2 Preview
([#506](https://github.com/BerryUIKI/Omera/issues/506)); write tools arrive in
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

Exit codes: `0` success, `1` domain error, `2` usage error / payload too large,
`3` not found, `4` conflict (reserved), `5` refused (`library_not_found`,
`schema_upgrade_required`, `schema_too_new`, `nsfw_opt_in_required`,
`read_only`, `permission_denied`).

Batch calls accept at most 10,000 items (`show` in M1); `search` limits are 50
by default and 200 maximum. Over-limit requests return `payload_too_large`.

## NSFW default

Unlike the desktop gallery (which blurs NSFW items in place), the CLI excludes
NSFW matches from search results by default because scripts have no visual
blur. Search output reports `total` for the returned set and `nsfw_excluded`
for matching NSFW rows omitted (`total + nsfw_excluded` = all matches). Pass
`--include-nsfw` to include NSFW rows (`nsfw_excluded` becomes `0`). An
explicit NSFW filter (`--nsfw`, `nsfw:true`, `is:nsfw`) without
`--include-nsfw` returns `nsfw_opt_in_required` (exit 5). `show` by id is
allowed.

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

- M2 provides read/search MCP tools only; preview image content, writes, jobs,
  plans and file operations are delivered in M2 Preview and M3–M4.
- MCP serves a single pinned library per process; the allowed-library set and
  multi-library registry arrive in M6.
- The schema foundation for jobs, operation plans and the operation journal is
  migrated in v24 but not yet used by commands.
- The `app_running_hint` is a best-effort process-name check and may be `null`
  when the lookup tool is unavailable.
- No installer/PATH integration yet; invoke the built binary by path.
