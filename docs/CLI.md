# Omera CLI (M1 read-only foundation)

`omera-cli` is a local command-line front-end for an Omera library. It opens
`omera.db` directly through `omera-storage`; the desktop app does not need to
be running. This is the M1 delivery of the
[CLI/MCP RFC](CLI_MCP_RFC.md) ([#501](https://github.com/BerryUIKI/Omera/issues/501)):
read-only commands and the shared storage foundation. MCP tools, previews,
writes, jobs and file operations follow in later milestones
([#505](https://github.com/BerryUIKI/Omera/issues/505) onward).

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

Global options: `--json`, `--compact`, `--quiet`, `--read-only`, `--db`,
`--data-dir`, `--library`, `-h/--help`, `-V/--version`.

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

## Known M1 limitations

- Only read commands; writes, jobs, plans, MCP (stdio), previews and file
  operations are delivered in M2–M4.
- The schema foundation for jobs, operation plans and the operation journal is
  migrated in v24 but not yet used by commands.
- The `app_running_hint` is a best-effort process-name check and may be `null`
  when the lookup tool is unavailable.
- No installer/PATH integration yet; invoke the built binary by path.
