# CLI and MCP Access for AI Agents (RFC)

Status: **Final draft for review (v3)** — not implemented yet.
Date: 2026-12-21
Scope: a local command-line interface and a Model Context Protocol (MCP) server
that let third-party AI agents (Claude Code, Codex, MCP clients, workflow
scripts) search, inspect, organize, import and process an Omera library.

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
- run semantic search, auto-tagging, batch transforms or exports.

Today the only external automation surface is the loopback capture endpoint,
which only accepts new images from the browser extension. The 205 Tauri IPC
commands are explicitly not network or external surfaces
(`docs/API_CONTRACTS.md`), and the capture endpoint's security model (loopback
only, pairing token in the OS credential store, opt-in) shows the shape a safe
external surface should take.

## 2. Goals

1. An agent can **discover** assets: search with the app's real query grammar
   and filters, page results, inspect metadata, resolve paths.
2. An agent can **organize** assets with the same rules and stored data as the
   app: tags, albums, ratings, favorites, NSFW flag, stacks/collections as far
   as the app exposes them.
3. An agent can **bring assets in and act on files** in v1: add folders, scan,
   import, move, trash, cull — always through the same safety rules as the
   desktop app (linked-folder protection, sidecar preservation, per-item
   outcomes, dry-run, OS trash only).
4. An agent can **enrich and export** assets in v1: semantic search and visual
   similarity, WD14 auto-tagging, batch transforms and batch exports.
5. It works **locally and headlessly**: no network listener by default and no
   dependency on the desktop window being open. Scripts get predictable output
   (`--json`, stable exit codes, versioned schema); agents can use it either as
   a CLI (shell tool) or through the MCP server.
6. The MCP server is a curated facade over the same code path as the CLI; we
   do not mirror all 205 IPC commands one-for-one.
7. It is **ready for multiple libraries**: every command and MCP tool names the
   target library (implicitly the active one in v1), so adding more libraries
   later is additive and does not change existing CLI/MCP contracts (Section
   4.2).

## 3. Non-goals (v1)

- Remote/network access to a library, multi-user auth, or cloud hosting.
- Arbitrary SQL or raw database access.
- Permanent deletion of files (trash only, matching the desktop app).
- Image generation, ComfyUI/WebUI orchestration, model training.
- Replacing or deprecating Tauri IPC for the desktop UI.
- Changing the app's existing safety semantics or file-operation rules.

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

**Multiple libraries (forward compatibility).** Omera will later support
registering and switching between multiple libraries. The CLI/MCP contract is
designed for that from day one:

- Every CLI command and every MCP tool accepts an optional library selector
  (`--library <name|id>` / `library` argument); when omitted, the active
  library is used.
- A named library resolves through the library registry managed by the app
  (a future app-owned registry; until it exists, the CLI accepts the active
  library plus `--db` paths, and `omera-cli libraries list` reports what is
  resolvable).
- Core CLI operations take a library handle rather than reading a global
  singleton, so the same code serves several libraries in one process or in
  one MCP server session.
- `--data-dir` / model directories are treated per library where they differ,
  with the app-data directory as the shared default.
- Adding a `libraries add/remove/switch` surface is a later additive change;
  v1 must not bake in a single-database assumption.

`omera-cli info` prints the resolved library (name/ID when known), database
path, schema version, CLI/app version, model directories and whether the
desktop app appears to be running.

### 4.3 Access model: direct library access (decided)

The CLI is **not** a client of the running desktop app. It opens the same
`omera.db` directly through `omera_storage::Database` and calls the same core
crates for file operations and inference. The desktop app does not need to be
running; nothing in the CLI goes through Tauri IPC or a GUI IPC bridge.

This is what lets Claude Code, Codex and similar agents use Omera from a shell
or through MCP in any working directory, including headless sessions. The
desktop app and the CLI are two front-ends over one library.

### 4.4 Coherence between the CLI and a running desktop app (decided)

- **Writes are immediate and atomic.** CLI connections use a busy timeout and
  short transactions; the app already re-queries SQLite, so no in-memory state
  is authoritative.
- **Desktop refresh without restart.** The app's database connection checks
  SQLite's `PRAGMA data_version`, which changes only when a *different*
  connection commits. On window focus and on a short idle interval (about 3 s)
  the app compares the value and triggers its existing library refresh when it
  changed. No schema change and no polling of file content. CLI writes become
  visible in the UI within a few seconds or on focus.
- **Heavy operations share one lock.** Scan, import, move, trash, cull,
  transform and export take an advisory library-operation lock file in the
  app-data directory. The desktop app acquires the same lock for those
  operations when the change is introduced, so a CLI scan cannot race a
  desktop scan or a restore. A busy lock yields exit code `4`
  (`operation_in_progress`) and a JSON error instead of blocking forever.
- **Recovery interplay.** If Omera has a pending restore or migration marker,
  the CLI refuses to write and says why, rather than racing recovery.

### 4.5 Versioning and compatibility

- Each CLI release matches an app release. The CLI opens the database through
  the same migration ladder; if the database is newer than the CLI knows, it
  fails with an explicit `schema_too_new` error instead of mutating.
- `--json` output carries `schema_version` so agents can detect changes.
- Any new persisted state follows the append-only migration rule; existing
  migrations are never edited.

## 5. CLI surface (v1)

Every command accepts `--json`, `--db`, `--data-dir`, `--read-only`, and
`--help`; `--quiet` is global. Human output is concise plain text; JSON output
is the contract. Commands that can take many items accept IDs or file paths on
the command line or from stdin.

### 5.1 Read commands

| Command | Purpose |
| --- | --- |
| `info` | Library path, schema version, versions, counts, model dirs, app-running hint. |
| `search <query…>` | The app's structured query grammar (`model:`, `rating:>=4`, `tag:`, ranges, quoted text, etc.) with filters (`--folder`, `--album`, `--tag`, `--favorite`, `--nsfw`, `--stack`) and paging (`--limit`, `--cursor` / `--offset`), sort options. Returns bounded summaries and an exact total, matching desktop results. |
| `show <file-id…>` | Full metadata: paths, prompt, negative prompt, model/sampler/steps/CFG/seed/size, LoRA list, format, tags, album membership, rating/favorite/NSFW, stack info. `--raw` includes parameters/workflow. |
| `resolve <id-or-path>` | Stable lookup both ways: ID → absolute path(s), path/name → file ID(s). |
| `folders` / `tags` / `albums` / `models` | List with counts. `models` covers checkpoint models and installed inference models. |
| `stats` | Library counts and prompt insights (`--limit`), mirroring `get_library_counts` / `get_prompt_insights`. |

### 5.2 Metadata write commands

| Command | Notes |
| --- | --- |
| `tags create/delete`, `files tag/untag` | Batch by IDs; idempotent results per item. |
| `albums create/rename/delete`, `albums add/remove` | `--files <ids…>` or stdin list; deleting an album never deletes files. |
| `rate <ids…> <0–10>` | Ten-point scale matching the app: 1–10 set a score, 0 clears it; values outside the range are rejected. |
| `favorite <ids…> on/off` | |
| `nsfw <ids…> on/off` | |

### 5.3 Folder, scan, import and file-operation commands (v1)

| Command | Notes |
| --- | --- |
| `folders add <path> --mode link\|managed\|pipeline …` | Same validation as the app. |
| `scan [--folder <id>] [--wait]` | Reconciliation scan; streams bounded progress; final counts. |
| `import <paths…> --folder <id> [--copy\|--move] [--transform-spec …]` | Uses the existing managed-vault ingest rules, duplicate policy and transform handling. |
| `move <ids…> --to <folder-id>` | Linked-folder and shared-sidecar protection from the existing file-operation implementation. |
| `trash <ids…>` | OS trash only, never permanent delete. |
| `cull [scope]` | Same rules as the app's draft culling; dry-run by default. |

All file-mutating commands support `--dry-run` (preview per-item actions and
outcomes without touching disk) and return a per-item outcome list. The desktop
behaviour stays the source of truth for safety rules; the CLI calls the same
`omera-scan` functions and its tests mirror the existing linked-folder and
sidecar regression tests.

### 5.4 Semantic search and auto-tagging (v1)

| Command | Notes |
| --- | --- |
| `search --semantic <text> [--model <id>] [--limit]` | CLIP/SigLIP text-to-image semantic search over stored embeddings, same ranking and model selection as the app. |
| `similar <file-id> [--model <id>] [--limit] [--threshold]` | Visual similarity to an indexed file. |
| `embeddings index [--folder <id>] [--model <id>]` | Batch image embedding indexing with progress and a final summary; resumable/cancellable. |
| `embeddings status` | Configured model, indexed/unindexed counts per model. |
| `autotag <ids…> [--model <path-or-id>] [--threshold] [--write]` | WD14/Danbooru predictions. Without `--write` it only reports predictions; with `--write` it adds tags using the app's mapping rules. |
| `models list` | Installed inference models (CLIP/SigLIP variants, WD14 taggers) with paths and availability. |
| `models download <id>` | Explicit model download reusing the app's existing download logic (progress, checksums, cancel), writing into the same model directories. Downloads never start implicitly during search/auto-tag. |

Inference uses the same local model directories as the desktop app. When
`--model` is omitted, commands use the app's configured model; if none is
configured, the first installed compatible model; if none is installed, they
return a structured `model_not_installed` error with the expected directory and
a hint to install it with `models download` or the desktop app.

### 5.5 Batch transform and export (v1)

| Command | Notes |
| --- | --- |
| `transform <ids…> --format <fmt> --out <dir> [--max-edge N] [--dry-run]` | Library batch transform using the existing transform validation/staging rules; never overwrites originals. An explicit `--out` is required. |
| `export <ids…> --format <fmt> --out <dir> [--dry-run]` | Batch export using the existing export filename/format rules; returns per-item output paths and totals. An explicit `--out` is required. |
| `estimate-export <id> …` | Pre-flight size/format estimate mirroring `estimate_export_file`. |

### 5.6 Output contract

JSON (one object, pretty or `--compact`):

```json
{ "schema_version": 1, "ok": true, "data": { } }
```

Errors:

```json
{ "schema_version": 1, "ok": false, "error": { "code": "not_found", "message": "…" } }
```

Exit codes: `0` success, `1` domain error, `2` usage error, `3` not found,
`4` conflict/busy/locked, `5` refused (read-only, unsafe operation, pending
recovery, model missing). Agents branch on `ok`/`code`/exit status without
parsing prose.

Search output is bounded by default (e.g. 50 items, max 200) and includes
`total`, `next_cursor` / `has_more`; it never dumps raw parameter blobs unless
asked.

## 6. MCP server surface

`omera-cli mcp` speaks MCP over stdio. No TCP listener is opened in v1. The
server reads its configuration from flags/environment. It accepts file paths
only for the operations that are intentionally path-based (`resolve`,
`import`, `folders add`), and those are validated against existing rules.

**Read-only by default:** the MCP server starts in read-only mode. Enabling
writes requires an explicit `--allow-write` flag; file-mutating tools are only
registered when it is present. The documented client configuration (Claude
Code, Codex, Claude Desktop) uses the read-only default.

### 6.1 Tools (curated, not one-per-IPC)

Proposed v1 tool set (names indicative, final naming at implementation):

- Discovery: `library_info`, `library_stats`, `list_folders`, `list_tags`,
  `list_albums`, `list_models`
- Search and read: `search_files` (query, filters, cursor paging),
  `semantic_search`, `similar_files`, `get_file` (`include_raw` optional),
  `resolve_path`
- Metadata writes (`--allow-write`): `tag_files`, `untag_files`,
  `create_album`, `rename_album`, `delete_album`, `add_files_to_album`,
  `remove_files_from_album`, `set_rating`, `set_favorite`, `set_nsfw`
- Folders and files (`--allow-write`): `add_folder`, `scan_folder`,
  `import_files`, `move_files`, `trash_files`, `cull_files`, `transform_files`,
  `export_files`
- Inference (`--allow-write`, or read-only where it only reports):
  `embeddings_status`, `index_embeddings`, `autotag_files`, `list_models`,
  `download_model` (explicit only; downloads are blocked in read-only mode)

Every tool accepts the optional `library` selector (Section 4.2). Each tool
returns structured JSON in a text content block (plus `structuredContent` when
supported). Errors map to the same codes as the CLI and never leak stack
traces. Tools declare MCP annotations; every file-mutating tool defaults to
`dry_run: true` and requires an explicit `dry_run: false` to act, and returns a
per-item outcome list.

### 6.2 Resources (optional, later)

Read-only resources such as `omera://library/summary`, `omera://folders`, and
per-file metadata resources could be exposed for clients that prefer resources
over tool calls. Not required for v1.

### 6.3 Client configuration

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

## 7. Safety, privacy and trust

- **Local only by default.** No network listener, no telemetry. MCP is stdio.
  A HTTP transport, if ever added, must be opt-in, loopback only, and
  pairing-token protected like the capture endpoint.
- **Write scope.** Writes happen only through explicit commands/tools against
  registered library data. No arbitrary SQL, no deleting media, no writing
  outside registered folders. Transform/export outputs go only to an explicit
  destination directory and never overwrite source media.
- **Read-only mode.** `--read-only` (CLI) makes all write commands fail with
  `read_only`. MCP is read-only unless started with `--allow-write`.
- **NSFW.** Search results carry an `nsfw` flag. By default NSFW items are
  excluded from search and semantic results unless the caller passes
  `--include-nsfw` / `include_nsfw: true`; counts still report them separately.
  `get_file` by ID is allowed. No image bytes are returned (decision D4).
- **File operations.** Linked folders, shared sidecars, read-only sources, name
  collisions and per-item outcomes follow the desktop implementation
  (`src-tauri`/`omera-scan` file-operations code and its regression tests).
  Trash, never permanent delete. Destructive tools default to dry-run.
- **Models.** Inference is local. The CLI never downloads a model or changes
  the model directory implicitly; any download must be an explicit command.
- **Secrets.** The CLI needs no pairing token for direct local access; it
  relies on OS file permissions of the user's library and app-data directory.
  It never prints credentials or config secrets.
- **MCP trust boundary.** Tool inputs are untrusted model output: validate
  everything (ID existence, rating ranges, paths under allowed roots,
  filename/path normalization, argument size/count caps).

## 8. Acceptance criteria

1. With the desktop app closed, `omera-cli search`, `show`, `resolve`, list
   commands and file operations work against the same library; with the
   desktop app open, reads work concurrently (WAL), metadata writes by either
   side are visible to the other within the coherence window, and the shared
   operation lock prevents file-operation races.
2. Search and filter semantics match the app for the same query on the same
   database; semantic search, similarity, auto-tag, transform and export
   results match the app's implementations for the same model/options.
3. `--json` output for every command validates against the documented shape
   and includes `schema_version`; exit codes are covered by tests.
4. An MCP client can `initialize`, `tools/list`, call each v1 tool and receive
   structured results; stdout contains only protocol messages. Malformed or
   oversized arguments return protocol-level errors without panicking. The
   default MCP server refuses writes until `--allow-write` is passed.
5. A database created by a newer schema version produces `schema_too_new` and
   is not modified.
6. File-mutating commands reproduce the existing linked-folder, shared-sidecar
   and per-item-outcome safety tests, support `--dry-run`, take the shared
   operation lock, and never permanently delete files.
7. Scan/import/transform/export reject paths outside registered roots or
   unmanaged destinations per the existing rules; transform/export without
   `--out` fail validation; `models download` writes only into the model
   directory and is blocked in read-only mode; a missing inference model
   yields `model_not_installed` without partial writes.
8. Every CLI command and MCP tool accepts an explicit library selector; with
   none it resolves the active library. The service layer takes a library
   handle (no global singleton), so a later multi-library registry and
   parallel libraries are additive. `libraries list` reports resolvable
   libraries.
9. Tests run in `cargo test --workspace`, `pnpm run test:stack` is unaffected,
   and `cargo clippy --workspace --all-targets -- -D warnings` and
   `cargo fmt --all -- --check` stay clean. Docs: this RFC updated to final,
   plus a user-facing `docs/CLI.md` (or `docs/CLI_AND_MCP.md`) and release
   packaging notes.

## 9. Decisions

### Resolved in review (2026-12-21)

- **D1 Access model**: direct SQLite + core-crate access from an independent
  binary `omera-cli`; not a client of the running desktop app and not routed
  through Tauri IPC. Works headlessly for Claude Code, Codex and other agents.
- **D2 v1 scope**: reads, metadata writes, folder registration, scan, import,
  move, trash, cull, semantic search/similarity, auto-tagging, model list and
  download, batch transform and export are all in the first version.
- **D3 Coherence**: desktop app detects external commits via
  `PRAGMA data_version` (focus + short idle check) and refreshes; heavy
  operations share an advisory lock file; pending recovery blocks CLI writes.
- **D4 Images in MCP**: v1 returns metadata and absolute paths only, no
  thumbnails or image bytes. A `get_thumbnail` tool can be added later if
  agents need it.
- **D5 NSFW default**: excluded from search/semantic results unless explicitly
  included; counts report them separately.
- **D6 MCP default mode**: read-only unless started with `--allow-write`; v1
  is stdio-only.
- **D7 Packaging**: separate crate/binary `omera-cli`, shipped alongside the
  desktop release.
- **D8 Model installation**: `omera-cli models download <id>` is in v1, reusing
  the app's download logic; downloads are explicit only.
- **D9 Default model**: when `--model` is omitted, use the app's configured
  model, else the first installed compatible model, else return
  `model_not_installed`.
- **D10 Transform/export destination**: an explicit `--out` directory is
  required; no implicit fallback to a configured export directory.
- **D11 Multiple libraries (future)**: every CLI command and MCP tool carries
  an optional library selector from v1; operations take a library handle, not a
  global singleton. A multi-library registry and `libraries add/remove/switch`
  are later additive work.
- **D12 Stack operations**: `stack`/`unstack`/organize-by-prompt wait until
  after v1; the v1 tool set is validated first.

### Deferred beyond v1

- MCP HTTP transport (loopback + pairing token, mirroring the capture server).
- `get_thumbnail` / image content for MCP clients.
- Multi-library registry and switching (`libraries add/remove/switch`).
- Stack operations (`stack`, `unstack`, organize-by-prompt).
- Non-SQLite storage backends from the deferred multi-database RFC; the CLI
  should go through the `omera-storage` abstraction where practical so a
  future backend can be added without changing the CLI/MCP contract.
