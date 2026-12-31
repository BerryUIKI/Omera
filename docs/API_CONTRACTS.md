# Omera application interface contracts

Status: current source contract plus explicitly marked proposals. The active runtime identity is Omera (`com.berryuiki.omera`), and the seven legacy migration coordination commands are implemented in `src-tauri` under lead ownership. Proposed extensions and contracts not yet implemented as invokable runtime IPC are explicitly labeled.

## Prompt insights population

`get_prompt_insights({ limit })` returns `total_analyzed` and four ranked lists of
`{ keyword, count }` objects. The population includes files with at least one
usable positive/negative prompt token, nonblank model name, or nonblank sampler.
Prompt tokens use the existing comma-separated, trimmed, minimum-two-byte rules.
Each keyword counts a file once, even when repeated within that file. Model and
sampler names are trimmed; missing/blank values contribute no category entry.
The result limit is capped at 100 per category. Aggregation streams database rows
on a blocking worker and returns a consistent snapshot. Empty libraries return
zero and empty lists; query failures reject, allowing the UI to display failure
separately from an empty result. The older `get_prompt_stats` API remains supported.

## Sources of truth and compatibility

`start_comfyui_monitor({ endpoint, onEvent, outputFolderId? })` optionally enables
completion-driven local indexing. Omission/null retains monitoring-only behavior.
The selected ID must name a registered `link` folder or an enabled copy-only
`pipeline` whose source path corresponds to the local ComfyUI output root;
only loopback endpoints are accepted with a mapping. The
mapping is session-scoped and reapplied on explicit Connect/Reconnect. Persisted
`executed` image descriptors (`type: output`) resolve under that root; temporary,
absolute, traversal and canonical escapes are rejected. At most 64 descriptors
per bounded frame are considered. Indexing runs serially on the native monitor
worker through `omera-scan`, with its own database connections and no shared app
database lock during extraction. It preserves source bytes and existing IDs.
Successful mutations emit the existing `library-files-changed` DTO; item failures
report a degraded connection event with an error while subsequent items continue.
Disconnect/replacement/exit cancel between items; an in-progress extraction may
finish. Filesystem watching remains the recovery path for missed/oversized frames,
offline events and unsupported output kinds. No remote download,
source disposition, history replay or new event DTO is introduced in this package.

Copy-only pipeline mappings use targeted `harvest_completed_paths`, with no
directory walk or cleanup scheduling. Source and destination must be existing,
separate directories; destinations cannot overlap registered linked folders.
Source, sidecar and existing destination paths must remain within their roots.
Completion events bypass the manual harvester's one-second debounce because the
server reports persisted outputs; filesystem watching still handles missed events.
Nonidentical filename collisions report an error and preserve both files. Normal
copy publication exclusively creates media and sidecars, compensating only files
owned by the failed operation. Move and paused pipelines remain unavailable.
Legacy pipeline fallback traversal remains top-level; nested outputs missed while
disconnected still require the planned history catch-up package.

| Surface | Source of truth | Consumer |
| --- | --- | --- |
| Registered IPC commands | `src-tauri/src/lib.rs` `generate_handler!` and `src-tauri/src/commands.rs` | Vue `invoke` calls |
| Domain DTOs | `crates/omera-domain/src/` Serde definitions | `src/types.ts` |
| Configuration DTO/defaults | Rust `AppConfig` in commands; config persistence service | `src/utils/config.ts` |
| Thumbnail DTOs | `crates/omera-scan/src/thumbnail.rs` | `src/utils/thumbnail.ts` |
| Update DTOs | Rust `UpdateDownloadProgress` and `update_metadata::UpdateMetadataResponse` | `src/utils/updater.ts` |
| Watcher events | `src-tauri/src/watcher.rs` | App refresh scheduling |

[IPC_REFERENCE.md](IPC_REFERENCE.md) inventories all 208 commands currently registered in `src-tauri/src/lib.rs`, their actual request keys and Rust return types. On any checkout, validate with `node scripts/generate-ipc-reference.mjs --check`. The generator fails if a registered signature is not recognized. It does not validate nested DTOs; engineers must test Serde/TypeScript compatibility explicitly. See [VALIDATION_STATUS.md](VALIDATION_STATUS.md).

Current commands are local Tauri IPC, not HTTP endpoints. Do not invent REST routes or expose these commands through a network server. Commands are restricted to the configured application WebView; IPC arguments still require backend validation.

Top-level invoke arguments use camelCase (`fileId`, `batchSize`, `isNegative`). Nested DTO properties use their Serde field names, normally snake_case (`folder_id`, `modified_at`, `config_revision`). Injected `State`/`AppHandle` arguments are not caller input. `Result<T, String>` resolves to T and rejects with a string; it is **not** `{ success, data, error }`. Some explicit DTOs have their own `success` field; do not generalize that shape to all commands.

Enums serialize according to their Serde definitions, not Rust variant spelling. Optional fields accept null and, where Serde/Tauri allows, omission; required DTO fields must be supplied. File IDs are numbers today: validate safe integers in JS; a future string-ID transition needs an explicit contract change. Timestamps must retain each DTO's documented units, especially `modified_at` seconds versus UI elapsed milliseconds.

Additive optional fields require compatible defaults in Rust and TypeScript. Renaming/removing a command, changing response shape, event names, required fields or numeric units requires synchronized callers, tests, this document and the generated reference. Do not silently change contracts while implementing a UI issue.

## Gallery and search

Core wire shapes (simplified to the stable envelope; use source DTOs for all image metadata fields):

```ts
interface PageCursor { sort_value: string; id: number }
interface FilePage { items: ImageFile[]; total: number; offset: number; has_more: boolean }
interface CursorFilePage {
  items: ImageFile[];
  total: number;
  next_cursor: PageCursor | null;
  prev_cursor: PageCursor | null;
  has_more: boolean;
}
interface SimilarFileItem { file: ImageFile; score: number }
interface SimilarityMatch { file_id: number; score: number }
```

Use paginated commands for ordinary gallery browsing. Unbounded `list_files`, `query_files`, `search_files` and `search_files_by_query` remain registered for explicit full-result callers; they are not the default scrolling path.

```ts
const page = await invoke<CursorFilePage>('search_files_by_query_cursor_page', {
  query: 'landscape',
  context: {
    folder_id: 12,
    limit: 400,
    sort: 'modified_at',
    direction: 'desc',
    cursor: null,
  },
});
```

Verify the exact `SearchCriteria` properties against the Rust definition before extending this example. Cursor pages return `{ items, total, next_cursor, prev_cursor, has_more }`; offset pages return `{ items, total, offset, has_more }`. Cursors are valid only for the same filter/sort context. Discard in-flight responses after context changes. Pagination must terminate on `has_more: false`, and an empty page must not cause an infinite retry loop.

Gallery rows omit raw workflow/parameter payloads. `get_file_details({ fileId })` returns the full `ImageFile`. Cache details by file identity and revision, and use an invalidation generation for requests already in flight. A metadata hydration result must not overwrite newer mutable flags or ratings in the UI.

`ExtractedMetadata.format` is a known generator string or `null` for technical image facts without generation metadata. Library batch transformations store the published image's width/height atomically with its path. Raw preserved generation parameters may describe the original generation size; they are not current pixel dimensions. Stripping policies retain only technical dimensions in SQLite, with generation fields and format null. Existing generator strings/defaults remain unchanged; no schema migration is required.

`ImageFile.container` serializes as the native Serde names (`Png`, `Jpeg`, `WebP`, `Avif`, `Mp4`, `Webm`, `Txt`). TypeScript also accepts historical lowercase canonical IDs used by existing callers. Folder scans can discover existing AVIF by signature and index it without changing its bytes; discovery does not supply AVIF decoding or lift the managed-publication gate. Unknown AVIF signatures fail recognition instead of using an extension-only fallback.

`list_filtered_stacks({ query, context })` and `get_filtered_stack_members({ stackId, query, context })` share gallery filters. Do not replace these with unfiltered stack APIs inside a scoped search.

## Missing media

A file whose indexed path disappears is not deleted: the row keeps its id, rating, tags, album links, stack membership, notes and embeddings, and gets `missing_at` (ISO-8601 UTC). Ordinary views and counts exclude `missing_at IS NOT NULL` rows through the shared `SearchCriteria` visibility predicate (`missing_only: true` inverts it). Re-scanning a file at the same path — or upserting it through import/capture/transform — clears `missing_at` and restores curation automatically.

`get_missing_album()` returns the reserved system album (`system_kind: "missing"`, stored name `__omera_missing_media__`; the UI localizes its label). System albums are omitted from `list_albums()` and cannot be renamed, deleted, or used as a user album target (`Album` gains optional `system_kind`). The missing album is not backed by `album_files`: `list_album_files`/`album_counts`/`count_album_files` derive from missing rows.

`remove_missing_files({ fileIds })` permanently deletes only rows already marked missing (present ids are ignored; the returned count is rows removed) and cascades their curation. `relink_missing_file({ fileId, newPath })` re-points a missing row to an existing file, clears `missing_at`, and returns the restored `ImageFile`; it rejects non-missing rows and paths already indexed by another row. Whole-folder scans do not mark rows missing when the walk had errors or when the root is empty and previously held files (unavailable mount guard).

## Semantic search and indexing

| Command | Response | Meaning |
| --- | --- | --- |
| `search_by_text_prompt({ prompt, context, limit, offset })` | `SimilarFilePage` | `{ items, total, offset, has_more }`; `items` entries are `{ file: ImageFile, score: number }`. `context` is the active `SearchCriteria` scope and is applied before ranking, so a semantic query inside a folder, album, tag or the Inbox never widens to the library. `total` counts in-scope indexed files; `offset` is capped at 2,000 (narrow the scope instead of paging deeper). |
| `find_similar_to_file({ fileId, modelId, limit })` | `SimilarFileItem[]` | Hydrated image results |
| `search_similar_files({ modelId, query, limit })` | `SimilarityMatch[]` | Low-level match DTO; do not treat it as `ImageFile[]` |
| `index_clip_images_batch({ batchSize, retryFailed })` | `ClipBatchIndexResult` | `indexed_count` is work completed in this batch; `failed_count` tracks recorded model/source-revision failures; `remaining_count` governs continued work; `total_count` is the model indexing population |
| `cancel_clip_indexing()` | null | Cooperative cancellation between images; not immediate interruption of inference |

Current batch size is clamped to 1–20. A first explicit retry batch may set `retryFailed: true`; subsequent batches must not continuously clear the failure set. Cancellation alone does not imply success, and failure counts must remain visible when remaining work reaches zero. The count semantics and loaded-model changes require regression tests before this API is considered release-stable.

## Settings and storage paths

```ts
const config = await invoke<AppConfig>('get_app_config');
const saved = await invoke<AppConfig>('save_app_config', {
  config: { ...config, theme: 'light' },
});
// Retain saved.config_revision; do not keep submitting config.config_revision.
```

`get_app_config()` resolves `AppConfig`; `save_app_config({ config })` resolves the saved configuration with an incremented `config_revision`. The caller must retain the returned revision. A stale revision rejects rather than overwriting newer changes; reload and reconcile instead of retrying the same stale whole object.

The in-progress persistence service writes atomically, rejects corrupt JSON without silently replacing it, and stores secret references in configuration while resolving credentials for authorized internal use. Do not log full configs, credential values, or imported exports. Credentials are not safe browser localStorage content.

Settings retains its loaded revision and form edits after rejection, displays an accessible error, and prevents duplicate submissions. Locale, theme, thumbnail preferences and success/close events apply only after persistence succeeds; failed saves leave the localStorage mirror unchanged. Production-handler tests cover rejection, retry state and overlapping submissions.

`legacy_migration_complete` currently refers to the old config/localStorage migration. It is **not** an Omera migration receipt, proof of database validation, or authorization to delete a directory. New Omera values take precedence over imported legacy values; false/zero/empty values are not evidence of absence.

`get_storage_paths()` returns `data_dir`, `config_file`, `database_file`, `thumbnails_dir`, `models_dir`, and `updates_dir`. UI code must use returned paths rather than reconstructing them from product names. `open_storage_dir({ target })` accepts the named categories in the reference. The active runtime uses the target Omera application identity and locations (`com.berryuiki.omera`).

`set_library_directory({ directory, completeSetup? })` accepts an existing absolute directory,
creates a validated WAL-inclusive library copy without overwriting a destination,
atomically records the selected database and restarts on change. The source
database and media remain intact. Copying runs on a blocking worker under the
migration coordinator gate and a SQLite writer transaction, without holding the
shared application database mutex. Startup has no automatic legacy import:
discovery and source/location decisions belong to the welcome flow.
`has_completed_omera_setup` defaults to false in old configuration; the older
`has_completed_onboarding` flag does not bypass first-Omera setup.

### Multiple libraries (desktop)

The desktop and `omera-cli` share the device-local files in app data:
`libraries.json` (registry) and `library-location.json` (active library).

- `list_libraries()` returns `{ libraries, active_database_path }`. The active
  library comes first, followed by registered libraries and the default
  `<app-data>/omera.db` when it is not active or registered. Each entry carries
  `name`, `library_id`, `database_path`, `active`, `exists`, `registered` and
  `is_default`.
- `create_library({ name, directory })` creates a new empty
  `<slug>.omera.db` in an existing directory with its own `library_id` and
  registers it. The slug is derived from the library name (lowercase ASCII
  letters/digits, other runs become `-`; names without ASCII alphanumerics
  fall back to `library`). Nothing is copied; a directory that already holds
  any library database (`omera.db` or `*.omera.db`) is refused and an existing
  database is never overwritten.
- `register_library({ name, path })` validates an existing library database
  (`<name>.omera.db` or legacy `omera.db`; a file, or a directory containing
  exactly one library database) read-only and registers it without modifying
  it. Integrity, supported schema version and a non-empty `meta.library_id`
  are required; duplicate names, library ids or paths are refused.
- `switch_library({ selector })` accepts `default`/`active` for the default
  library or a registered name/id. The stored `library_id` must match the
  registration; the selection is written atomically and the app restarts.
- `remove_library({ selector })` removes only the registry entry. The active
  library's registration cannot be removed, and no database or media is deleted.
- `get_app_info()` also reports `library_id` and the active library's registry
  `library_name` (empty when unregistered).

Per-library state lives under `<app-data>/libraries/<library_id>/` for
non-default libraries (thumbnails cache, `library-config.json` overlay for
`root_mappings` and `cloud_backup`, automatic backup state, cloud sync
namespace manifests). The default library keeps the historical `<app-data>`
root. Global preferences (theme, locale, thumbnail budget, updates) stay in the
shared `config.json`.

Library database file names are shared by the desktop and CLI:
`<slug>.omera.db` for new libraries, and the legacy `<app-data>/omera.db` for
the default library and existing installs. Name matching is ASCII
case-insensitive; unrelated names are refused. `library-location.json` keeps
version 1 and accepts either name.

## Civitai model lookups

`lookup_civitai_model({ hash, refresh })` contacts the public Civitai API on a
blocking worker and caches the result in SQLite (`civitai_cache`, schema v18).
It first tries the supplied hash, then the `model_cache` SHA256/hash alias, so
AutoV2 image metadata and full SHA256 both resolve. `refresh: false` returns a
cached lookup without network access; `refresh: true` revalidates. A hash that
Civitai does not know resolves `null`; transport, HTTP and rate-limit failures
reject with a diagnostic string. Lookups send only the local model hash to
Civitai. They require HTTPS, use the shared proxy transport with a 25-second
timeout, throttle requests to at least 250 ms apart, and cap response bodies at
4 MiB.

`get_civitai_cache({ hash })` and `list_civitai_cache()` read the cache without
network access. `fetch_civitai_preview({ hash })` downloads the first safe
preview image for a cached lookup into the application `civitai/` cache and
returns a local path (or `null` when the lookup has no preview). Only HTTPS URLs
on `civitai.com` or its subdomains are accepted; the WebView keeps its existing
CSP and never loads third-party images directly. `apply_civitai_to_lora`
merges cached trained words, description, preview URL and a missing hash into a
local LoRA entry; it never deletes existing trigger words.

## Update metadata transport

`fetch_update_metadata({ fallback })` runs native HTTP on a blocking worker, with
no shared database locks. `fallback: false` requests the fixed official Omera
GitHub latest-release API; `true` follows the official latest-release page redirect.
There is no caller-provided URL. It resolves `{ status: number, url: string,
body: string }`, matching Rust `UpdateMetadataResponse`. HTTP errors retain their
status for the existing 404/rate-limit behavior; transport errors reject with a
diagnostic string. API bodies are capped at 2 MiB; fallback returns an empty body
and the final URL. The frontend accepts only official Omera tag redirects.
Requests enforce HTTPS, a 15-second connection timeout and a 25-second total
timeout, sharing proxy selection with signed update downloads as documented in
[SIGNED_UPDATES.md](SIGNED_UPDATES.md). No WebView fetch or CSP expansion is needed.

## File operations, backup and restore

`estimate_export_file({ fileId, options })` copies one full image record under a
short application database lock, releases that lock, then runs image decoding
and encoding on a blocking worker. Missing IDs reject before processing; codec
errors reject independently of gallery reads. Its response DTO is unchanged.

`plan_file_operation({ filePaths, targetFolderId, operation })` is a read-only preview for `copy`/`move`/`trash`. It returns `FileOperationPlan { operation, target_folder_id, items, allowed_count, blocked_count }`. Each item carries `path`, `allowed`, `reason`, `affected_files` (primary first, then owned sidecars that move, copy, or trash with it), `included_sidecars`, and `excluded_sidecars` (`{ path, reason }`). Block reasons are `linked_source_read_only`, `destination_exists`, and `source_not_indexed`. Read-only linked sources are blocked for both `move` and `trash`; `copy` remains allowed. Same-stem `.txt`/`.json` files travel with an item only when no other media sibling with the same stem remains outside the selection (`ambiguous_sibling_media` otherwise) and the file looks like generation metadata (`not_metadata_sidecar` otherwise); ambiguous or unrelated files are always left in place. `execute` shares this planner, skips blocked items, and applies one sidecar owner per batch.

`copy_files`/`move_files` take `{ filePaths, targetFolderId }`; `trash_files` takes `{ filePaths }`. All three return `FileOperationReport { operation, target_folder_id, items, succeeded_count, failed_count, recovery_journal }` with one `FileOperationItemOutcome { path, status: "succeeded" | "failed", reason, error }` per requested file. A partial file failure is reported per item (and a recovery journal path is included) while successful items stay applied; callers refresh affected state after any success and retry only paths whose status is `failed`. Validation errors that prevent planning (missing destination, linked destination) still reject with a diagnostic string. UI dismissal is blocked while an operation is running so progress and errors stay accessible.

`cull_stack_drafts({ stackId, minRating })` trashes lower-rated draft images and owned sidecars (`.txt`, `.json`) in a stack while preserving the hero image (`stack_order == 0`). Trash operations must succeed on the filesystem before database records are deleted; failed trash operations preserve database rows and are excluded from the returned success count.


Source deletion, collision policies and filesystem rollback remain backend responsibilities. Copy/move sidecars and trash behavior share the planner outcome and never diverge from the primary-file result.

`backup_database({ destinationPath })` exports a database snapshot via a staging file and an atomic publish. It refuses to overwrite an existing Omera library database (`omera.db`, `<slug>.omera.db`, `berry.db`, or any file carrying `meta.library_id`) with `LibraryOverwriteRefused`; other existing destinations keep the replace behaviour, without removing the old file before the new snapshot succeeds. `restore_database({ sourcePath, allowUnverified })` stages a validated database and restarts the app on success; do not assume code after a successful invoke will run before process exit. Cloud restore has the same restart boundary. No component may replace `berry.db`/`omera.db` itself or delete WAL/SHM files.

Restore identity check (#561). Both `restore_database` and `cloud_backup_restore_snapshot` compare the source's `meta.library_id` with the active library before staging. A backup from another library is refused with an error containing `[LIBRARY_MISMATCH]` and both library ids; a legacy backup without an identity (or restoring into a legacy active library without one) is refused with `[RESTORE_UNVERIFIED]` unless the caller passes `allowUnverified: true`. Cloud snapshot manifests record `library_id` in `CloudSnapshotMeta`; the manifest id and the archived database id must both agree with the active library, and manifests without the field are treated as unverified. Every refusal leaves every database file and its WAL/SHM untouched and creates no `pending-restore.db`.

The storage-only Rust function `recovery::migrate_copy(source, destination)` is **not an IPC command**. It snapshots committed SQLite/WAL content, validates the source, upgrades a staged copy, rejects existing destinations, and preserves the source. It does not migrate config/credentials, discover sources, track receipts, or authorize cleanup. Integrators must implement those steps under the migration contract.

`import_files_to_managed_vault` and the reusable `execute_managed_import_transform` ingest external files into managed vault folders with optional transcoding and album association. Both delegate directly to the unified publication service in `crates/omera-scan::transform`:
- AVIF is explicitly export-only with the shipped codecs. Managed import (including byte-copy requests) and library conversion reject AVIF sources/targets before publication. Source magic is checked so changing an AVIF extension cannot bypass this restriction. PNG, JPEG and WebP staged derivatives are fully decoded before publication. Standalone `export_files_batch` retains AVIF encoding; application thumbnail/preview decoding of AVIF remains unsupported.
- Destination folders are validated to exist and be managed vaults (`folder_type == "managed"`). Linked (external read-only) and pipeline folders are strictly rejected before any file creation, with zero destination or database side effects.
- Missing or stale destination IDs reject cleanly with descriptive errors.
- Verified content identity deduplication: when an existing asset in the destination matches the basename, file size is only used as an initial filter. Full byte-for-byte content identity is verified before reusing an existing asset. Truly identical files avoid redundant file copying while reusing the existing library record identity; distinct files with equal byte size are treated as collisions and resolved per `TransformCollisionPolicy` (`rename` or `skip`), never falsely deduplicated or silently dropped (#268).
- Collision handling supports configurable `TransformCollisionPolicy` (`rename` or `skip`).
- Sibling metadata sidecars (`.txt`, `.json`) are copied only under `KeepSupported`; `StripAi` and `StripAll` suppress unknown sidecar schemas. Publication reserves sibling stems, refuses sidecar overwrite, and reports/compensates sidecar write failures without deleting pre-existing files.
- Metadata policy (`KeepSupported`, `StripAi`, `StripAll`) is applied consistently.
- Import processing uses the shared `TransformSpec::requires_processing` decision: format, quality, max edge, percentage scale, alignment, target size, and stripping policies all require processing. Metadata-only stripping re-encodes `Original` image requests. Default `Original`/`KeepSupported` remains byte-exact; video requests requiring processing fail before publication because video transformation/stripping is unsupported.
- In-flight failure compensation: if file publication succeeds but database record upserting fails, the published file and any copied sidecars are compensated (cleaned up) from the managed vault directory, leaving source files completely intact.
- Library batch transform (`execute_library_batch_transform`): updates and commits the SQLite file record prior to original file disposition (`Archive` or `Trash`). If the database update fails, the indexed source file remains completely intact and un-disposed, unpublished derivatives are compensated from the filesystem, and collisions in `.omera_archive` are renamed automatically.
- The batch path update atomically replaces indexed generation metadata: `KeepSupported` re-extracts from the published derivative, while `StripAi`/`StripAll` clear generation fields. No stale source-record fallback is used. User curation and relationships remain attached to the original file ID; orphan sidecar stems are excluded from derivative naming.


`harvest_pipeline_folder({ folderId })` and `process_pipeline_cleanups()` manage local AI generator outputs (ComfyUI, SD WebUI, Fooocus) and delayed trash disposal. They delegate directly to reusable Rust services in `crates/omera-scan::pipeline`:
- `harvest_pipeline_folder`:
  - Validates folder existence, type (`folder_type == "pipeline"`), and configured source directory existence.
  - Debounces newly modified files to prevent ingesting partially written images during local generation.
  - Enforces collision policies (`SkipIdentical`, `Rename`, `SkipAlways`, `Overwrite`). Under `SkipIdentical`, basename and file size serve as initial candidate filters only; byte-for-byte content identity is verified before deduplication. Truly identical content is safely deduplicated without copying or mutating existing assets (`SkippedIdentical`), while distinct content with equal length is emitted as `SkippedCollision` and never clobbered or falsely deduplicated (#232, #268). If the pipeline folder specifies `ingest_action == "move"`, deduplicated identical content enqueues delayed cleanup (or immediate trash if grace <= 0) referencing the existing destination record ID so duplicate generator outputs do not linger indefinitely.
  - Under `Rename`, generated non-colliding candidate names coordinate across both media files and any accompanying sidecars (`.txt`, `.json`) so neither media nor sidecars collide with existing files.
  - Preserves sibling metadata sidecars (`.txt`, `.json`) alongside harvested images. Pre-existing destination sidecars are protected against accidental overwriting unless the collision policy is explicitly `Overwrite`.
  - Extracts metadata and indexes files into SQLite with transactional failure rollback / filesystem compensation. Compensation removes only newly created destination files and sidecars, never pre-existing assets.
  - Ingest action support: when `ingest_action == "move"`, files are scheduled for delayed cleanup (`grace_period_hours > 0`) or trashed immediately (`grace_period_hours <= 0`).
- `process_pipeline_cleanups`:
  - Enforces strict destination and source revalidation before any file is trashed.
  - Destination revalidation: verifies that the target library image record still exists in SQLite and that the harvested file on disk exists and has non-zero size. If the target was removed from the library or is missing on disk, source deletion is rejected and recorded as failed to prevent data loss.
  - Source revalidation: rejects directory roots, external library roots, and self-referential paths (where source equals destination).
  - Moves source files and any sidecars (`.txt`, `.json`) to system trash, updating cleanup queue records to `deleted` on success or `failed` on error.
  - Never falls back to permanent deletion if system trash fails.


## Updates and long-running operations

Cloud media sync uses persistent per-folder UUID namespaces. Call
`cloud_sync_preview_namespace({ options })` first: it resolves
`CloudSyncNamespacePreview { manifest_id, manifest_path, manifest }`, saves a
compatibility mapping in application data, and does not transfer media. The
manifest contains version, normalized remote prefix, and sorted root mappings
(`folder_id`, `source_path`, `root_uuid`, `legacy_prefix`, `new_prefix`,
`legacy_ambiguous`). Display the mapping and obtain explicit confirmation before
calling `cloud_sync_start({ config, options: { ...options,
namespace_manifest_id: preview.manifest_id } })`. Canceling must not call start.

Start revalidates the current mapping, preflights every selected file, and saves
the manifest before launching transfers. Missing/stale acknowledgement, unsafe
paths, colliding keys, or damaged/unwritable manifests reject before transfer.
Preview and preflight run in blocking workers; database guards are released
before manifest I/O or network work. Concurrent starts are rejected by the
runner's atomic busy check. Optional request fields retain Serde defaults;
legacy requests without acknowledgement deserialize but cannot start syncing.
Prefixes are relative to the provider base (including any configured S3 prefix).
Old basename objects are preserved and require manual reconciliation; ambiguous
legacy mappings never authorize remote deletion or automatic adoption.

`download_update({ url, filename })` resolves a staged installer path after signature verification in the working code. `install_update({ installerPath, silent })` revalidates the local installer and launches installation. Missing embedded trust configuration is an error; engineers must not add a bypass. Platform/architecture asset selection and renamed-repository trust remain lead-owned work.

On Windows, verified NSIS EXE packages launch with `/P /UPDATE /R` (or
`/S /UPDATE /R` when silent). Tauri's update mode skips the previous NSIS
uninstaller, preserves shortcuts and restarts the application after success.
See the [Tauri NSIS template](https://github.com/tauri-apps/tauri/blob/tauri-cli-v2.11.4/crates/tauri-bundler/src/bundle/windows/nsis/installer.nsi).
Verified MSI packages use the system Windows Installer with `/i`, `/norestart`,
`/passive` (or `/quiet` when silent) and `AUTOLAUNCHAPP=True`, following
[Microsoft's installer options](https://learn.microsoft.com/en-us/windows-server/administration/windows-commands/msiexec).
Keep paths as individual process arguments, including spaces and Unicode. Reject
unsupported Windows package extensions before launching or exiting the app.
Launch the canonical path whose signature was checked. The
IPC request/response shape and both signature-verification points are unchanged.
Command-plan tests do not establish successful installed-version upgrades.

The update dialog always requests the default progress-only installation mode;
the optional `silent: true` IPC input remains compatible for older callers.
Release metadata keeps the existing string `body` field. Localized Markdown
blocks and the version-exact fallback catalog are interpreted in the frontend;
see [RELEASE_NOTES.md](RELEASE_NOTES.md). No DTO or IPC signature changes apply.

Subscribe to progress before starting an operation and always dispose listeners in `finally` and component teardown. Existing events are global and mostly lack operation IDs; concurrent unrelated jobs may interleave. Do not infer ownership by listening to every event. Adding operation IDs is an explicit cross-layer contract change, not a frontend-only patch.

| Event | Current payload/source | Lifecycle rule |
| --- | --- | --- |
| `scan-progress` | `ScanProgress`, scan crate | Coalesced progress; final command result supplies outcome |
| `library-files-changed` | `{ folder_id, stats: ScanStats }` | Invalidate affected query contexts; debounce/coalesce updates |
| `library-external-changed` | `{ source, current, previous, reconciled? }` (monitor emits `source`, `current`, `previous`, `reconnected`) | External commit observed by the desktop coherence monitor (CLI/MCP write or replaced/restored library): refresh counts, folders, filters and the active gallery without restart |
| `thumbnail-progress` | `{ current, total, done }` | Completion is not proof that every thumbnail succeeded; inspect batch results |
| `folder-access-restored` | `{ folder_id, path }` | Emitted after an existing root is reauthorized; the gallery retries failed visible thumbnails automatically |
| `berry://export-progress` | `ExportProgressEvent` | Legacy name still active; rename producer and consumer together during activation |
| `update-download-progress` | `UpdateDownloadProgress` | Progress does not authorize execution; verified command result is required |
| `cloud-sync://progress` | `CloudSyncProgress` | Dispose on teardown and query final summary separately |

### Folder access, sandbox bookmarks and thumbnail failures

On macOS the desktop app is sandboxed. Selecting a folder through the native
picker grants temporary access; Omera persists a security-scoped bookmark per
registered root in `<app-data>/folder-access-bookmarks.json` (base64 NSData)
and restores it at startup (`folder_access.rs`). Bookmarks are removed when a
folder is removed and recreated when an existing root is reauthorized.

- `list_folder_access()` returns one `FolderAccessStatus { folder_id, path,
  state, detail? }` per registered root. `state` is `authorized`,
  `not_required`, `needs_reauthorization`, or `unavailable`.
- `reauthorize_folder({ folderId })` opens the native folder picker, requires
  the user to choose the same existing root, persists a fresh security-scoped
  bookmark, allows the asset-protocol scope and emits `folder-access-restored`.
  It never registers a duplicate folder or modifies database rows; choosing a
  different folder or cancelling is rejected/reported without side effects.
- Thumbnail generation failures carry `thumbnail_error:<kind>: <message>` where
  `kind` is `permission_denied`, `unavailable`, `decode`, `io`, or `canceled`
  (`thumbnail request canceled` remains the exact cancellation message). The
  frontend classifies these kinds, shows distinct permission/unavailable
  placeholders, and distinguishes them from decode failures and cancellations.
- `batch_generate_thumbnails` keeps `generated`/`canceled` and adds `failed`,
  `permission_denied`, `unavailable`, and `decode_failed` counters.

### Coherence monitor, library locks and operation recovery

- `library-external-changed` is emitted by the desktop `CoherenceMonitor` when its dedicated long-lived read-only SQLite monitor connection observes a different `PRAGMA data_version` on a fresh standalone check (window focus and ~3 s idle timer). It reconnects, resets its baseline and reports `reconnected: true` after a library switch, restore or database replacement. The frontend refreshes counts, folders, filter metadata and the active view without restarting.
- `get_coherence_status`, `check_library_coherence` and `reconnect_library_coherence` expose monitor diagnostics; `check_library_coherence` performs one check and returns whether a refresh is needed.
- File-mutating desktop and CLI operations acquire the library-scoped OS advisory file-operation lock (canonicalized database identity, OS temp-dir lock file, non-blocking by default, optional `--wait <seconds>`) and reconcile the operation journal before mutating. Migrations, restore and recovery take the exclusive schema/recovery lock, which also excludes file operations. Reads/search remain lock-free. A lock conflict maps to exit code `4` (`operation_in_progress`); a pending restore or migration marker returns `recovery_pending` (exit `5`).
- The per-item `operation_journal` records `planned` → `applied` → `verified` (or `failed`/`unresolved`); desktop startup and `omera-cli recover [--dry-run]` reconcile it against the filesystem.

An `async fn` declaration alone does not ensure work is off the runtime thread. Blocking filesystem/decode/inference/network work belongs in bounded workers, and shared database locks must be released before that work. See L8/#102 for command-by-command ownership changes.

## Database restore and recovery lifecycle — IMPLEMENTED

Owner: lead. Database restores (both local `restore_database` and remote `cloud_backup_restore_snapshot`) route through the safe staged recovery lifecycle in `omera_storage::recovery`.

- Restores validate archive integrity, SQLite `PRAGMA integrity_check`, user schema version, and foreign key relationships (`PRAGMA foreign_key_check`) on a staged temporary copy.
- Restores verify the source's library identity (`meta.library_id`) against the active library before staging (see the restore identity check above).
- The validated database is written to `active.pending-restore.db` without mutating the live SQLite file or conflicting with active WAL/mmap readers or writers.
- Live database connections and workers remain open and unmodified during staging; no in-place overwrite occurs while locks or mmap sections are active.
- Activation occurs during startup/restart in `omera_storage::recovery::apply_pending_restore` before application connections or workers start.
- Prior to applying the restore, a timestamped rollback copy (`pre-restore-<uuid>.db`) is transactionally preserved.

## Image transformation contract — IMPLEMENTED

`transform_library_files_batch({ request: LibraryTransformRequest })` resolves
`TransformJobReceipt` and is registered in `generate_handler!`. Managed import
can apply a `TransformSpec` through `import_files_to_managed_vault`, and
`export_files_batch` remains the existing export path. The shared publication
service stages, decodes and verifies each derivative before registering it,
retains external originals by default, and supports keep/archive/system-Trash
dispositions only after verified publication. AVIF remains export-only per
#240. DTO, progress, privacy and collision semantics must stay synchronized with
[IPC_REFERENCE.md](IPC_REFERENCE.md) and the delivered T0–T4 plan in
[IMAGE_TRANSFORM_PLAN.md](IMAGE_TRANSFORM_PLAN.md).

## Legacy migration IPC — IMPLEMENTED

Owner: lead. These 7 commands are registered in `src-tauri` and coordinate WAL-safe SQLite snapshots, configuration and credential migration, durable receipts, and user-confirmed cleanup.

| Command | Request | Response and side effects |
| --- | --- | --- |
| `get_legacy_migration_status` | none | Versioned status, discovered source summaries, current receipt and available actions; no deletion |
| `preview_legacy_migration` | `{ sourceId, destinationDirectory? }` | Backend-issued plan ID, source/destination summaries, conflicts, space estimate, exclusions and required user action; sourceId is an opaque discovered token, not a caller-selected arbitrary directory |
| `start_legacy_migration` | `{ planId }` | Job ID after revalidating plan and acquiring migration lock; preserve source |
| `get_legacy_migration_job` | `{ jobId }` | Process-local job progress/error; activation is resumed after restart using the durable receipt |
| `preview_legacy_cleanup` | `{ receiptId }` | Expiring preview ID, exact eligible paths/categories/sizes, exclusions, source revision and destination verification state |
| `confirm_legacy_cleanup` | `{ previewId, confirmed: true }` | Per-artifact outcomes after revalidation; reject stale preview, concurrent writer, missing destination, changed source or absent confirmation |
| `defer_legacy_cleanup` | `{ receiptId }` | Persisted decision to retain old data; prevent repetitive startup prompts |

The 7 migration coordination commands above are implemented and registered in `src-tauri` with domain DTOs defined in `crates/omera-domain/src/migration.rs`. The runtime implementation returns `Result<T, String>` where T corresponds to the respective domain struct (`LegacyMigrationStatus`, `LegacyMigrationPreview`, `LegacyMigrationJob`, `LegacyCleanupPreview`, `LegacyCleanupResult`, or `()`).

`LegacyMigrationPreview.available_space_bytes` is a byte count or `null` when
measurement fails. Unknown space must not be represented by `u64::MAX` or shown
as an enormous capacity. Windows measures caller-available bytes with
`GetDiskFreeSpaceExW`; UI sizes scale through GB/TB and larger units.

Discovered `database_size_bytes` includes SQLite sidecars; `total_size_bytes`
is the legacy application directory inventory and includes disposable caches.
It is not the import payload. Migration copies database/configuration only,
clears the copied `thumbnail_cache_entries`, and preserves source thumbnails,
models, external media, vaults and backups in place.

Receipts add compatible defaults for `source_revision`, `activated_at` and
`activation_requires_empty`. Old receipts remain readable but do not prove
activation. The storage activation journal records `preparing` before publishing
a validated snapshot, then `activation_pending`; an empty active database stays
open and unchanged until startup applies the snapshot with a recovery point.
Catalog fingerprints include committed WAL data and omit disposable cache
manifests/journals. Only a matching, reopened catalog advances to cleanup-ready
`pending`. If data was added before restart, both libraries are retained and the
receipt becomes `activation_blocked`.

The following migration lifecycle states and structured error envelope represent proposed extensions for future UI/backend coordination:

- Migration states: `discovered -> awaiting_source_choice -> planned -> copying -> validating -> activating -> migrated -> cleanup_available`. Failure records the failed stage and preserves retry/recovery evidence. Cleanup states: `retained`, `cleaning`, `partially_cleaned`, `cleaned`. Restarting must not promote a partially activated migration to success.
- Proposed structured errors (not yet returned by runtime commands; existing commands reject with `Result::Err(String)`): `{ code, message_key, retryable, context }`. Proposed initial codes: `SOURCE_CHANGED`, `SOURCE_BUSY`, `MULTIPLE_SOURCES`, `DESTINATION_EXISTS`, `UNSUPPORTED_SCHEMA`, `INTEGRITY_FAILED`, `INSUFFICIENT_SPACE`, `CREDENTIAL_STORE_UNAVAILABLE`, `LEGACY_ORIGIN_UNAVAILABLE`, `PLAN_EXPIRED`, `CONFIRMATION_REQUIRED`, `CLEANUP_PARTIAL`. Context must be bounded and secret-free. Existing commands still reject strings; do not retrofit this envelope without a coordinated migration.

Confirmation must refer to the exact backend preview the user saw. A boolean alone is insufficient to authorize new paths. Backend cleanup is restricted to receipt-owned legacy artifacts, excludes media/vaults, rechecks destination health and source revision, and never falls back from trash to permanent deletion. See [OMERA_MIGRATION.md](OMERA_MIGRATION.md).

## Required contract tests

- Correct camelCase invocation and snake_case nested DTOs, including `get_prompt_stats({ isNegative, limit })` (#119).
- Rust DTO round trips and matching TypeScript fixtures for semantic results, pages, config revisions, progress and batch failure counts.
- Empty/null/invalid inputs, missing records, corrupt/future schema, rejected stale saves, concurrent operations and cancellation.
- Source preservation, interrupted migration/retry, stale cleanup previews, declined cleanup and partially successful trash.
- Event listener teardown and stale-response suppression after navigation/unmount.
- Regenerated command inventory and no undocumented command removal. A registered command does not certify its feature as supported.

## Interface review checklist for every PR

1. List the changed command/event/DTO and all producers and consumers, including tests and dormant settings panels.
2. State whether the change is additive, compatible through defaults, or breaking; specify old-data behavior and caller rollout order.
3. Document validation limits, side effects, lock/worker ownership, cancellation boundaries and partial outcomes. Reads that perform migration or cache writes must say so.
4. Supply request/success/error fixtures using actual serialized property names. Never include secrets or personal file paths in fixtures.
5. Update the command inventory and contract tests. Lead approval is required for identity, persistence, cleanup, signing and security boundaries.


## Table column preferences

`AppConfig.table_columns` is an optional-on-read list of `{ id, visible, width }`
preferences. Older configuration receives an empty list on both sides, meaning
the compact default (selection, preview, filename, prompt and model). UI normalization
ignores unknown/duplicate column IDs, clamps widths to 44–640 pixels (filename,
prompt and model minimum 80), and always retains filename and selection.
Visibility and widths are saved together through revision-checked configuration;
failed saves retain the draft, show an error and leave active columns unchanged.
Keyboard-accessible checkboxes and numeric width controls provide customization,
with reset to the compact default. Horizontal scrolling stays inside the Table.


## Automatic backup scheduling (#246) — IMPLEMENTED

Automatic backup remains off by default, with the same seven-day interval in
Rust default construction, Serde legacy reads and frontend defaults. Scheduling
is driven by the saved opt-in configuration (`auto_backup_enabled`,
`auto_backup_interval_days`) and clamps the interval to 1–365 days.
`cloud_backup_get_schedule_status` exposes the worker status, including the last
attempt/success, next due time, last error and snapshot.

Manual and future scheduled snapshots use independent SQLite backup connections,
spool database/archive files in private temporary application directories, and
clean those staging files on ordinary success/failure. Counts come from the
completed SQLite snapshot. Archive names include a unique suffix; local targets
are published atomically without overwrite. Uploads stream the archive from disk.
Backups contain the database and manifest, never media or credential/config files.
Restore retains its existing staged-recovery contract.


## Automatic backup schedule policy (#246)

The domain schedule is I/O-free and uses explicit Unix seconds. Saved opt-in
settings enable the first snapshot on the next worker poll; successful snapshots
become due after 1–365 days (clamped). Only one automatic job may run. A failed
attempt retries after one hour, retaining the last success; restart recovers a
persisted running attempt as interrupted with the same backoff. Disabling stops
future jobs; an already started snapshot may finish. Destination identity changes
reset the destination's success history; credential rotation does not. Clock
rollback postpones a due date rather than causing repeated snapshots.

Persisted schedule state contains no credentials and uses a destination digest.
Public status reports enabled, interval_days, running, last_attempt_at,
last_success_at, next_due_at, last_error and last_snapshot (archive filename).
Corrupt state must be preserved and scheduling paused with a visible error.
Runtime worker/status IPC and UI follow separately; this policy adds no command.


## Automatic backup worker — implementation contract

One background worker starts after the SQLite-backed application state is ready,
without blocking the WebView or walking media directories. It checks saved
configuration every 30 seconds; closed applications do not run backups. The
private `automatic-backup-state.json` file is atomically synced before starting
and after completing a job. Invalid persisted state is preserved and pauses
scheduling until repaired and the application restarted. Invalid configuration
pauses scheduling until corrected. Credentials are resolved only when due;
failures are reported without treating keyring references as real credentials.

Snapshots use independent database connections. Status reads take only a short
in-memory lock; no filesystem or network work holds the shared application DB
lock. Exit stops new jobs; interruption is recovered with one-hour backoff on
restart. No automatic retention/deletion is introduced. A status-only command
will expose the eight domain fields; settings still use revision-checked
`save_app_config`. Destination hashes exclude credentials and inactive providers.


### Automatic backup status — implemented backend

`cloud_backup_get_schedule_status` accepts no arguments and returns the eight
`AutomaticBackupStatus` snake_case fields above. It reads only worker memory;
configuration/credentials, database snapshotting and provider I/O stay on the
background worker. The worker is registered at startup and stopped on app exit.
The status command cannot enable backups; only saved configuration does that.
The settings controls are a separate frontend follow-up.


Backup provider wire values are `local_path`, `webdav`, and `s3`, matching
TypeScript and settings. Rust also accepts the historical `web_dav` spelling on
read; new serialization uses `webdav`. This preserves earlier saved provider
settings while allowing the existing GUI to submit WebDAV configurations.


### Automatic backup settings contract

The Cloud & Backup settings tab exposes an opt-in checkbox and 1–365 day
interval. Edits remain drafts until the existing revision-checked Save succeeds;
Cancel and failed saves do not change the worker. Status describes saved worker
state independently of those drafts. The first attempt starts within the next
30-second poll while the app is open; disabling stops future attempts and lets
an in-flight snapshot finish. Backup scope is database/manifest only.

The status read is polled every 30 seconds only while this settings tab is open.
Polling is deduplicated, cleaned up on close/unmount, and discards responses from
previous tab lifetimes. The UI shows running/disabled/waiting-to-retry states,
last success/attempt, next due date, archive filename and errors in all seven
locales. Status failures remain visible; they never enable backups or hide a
failed settings save. No schedule mutation command is added.

### First Omera setup and optional cleanup

`has_completed_omera_setup` defaults to false independently of inherited Berry
onboarding flags. `completeSetup: true` saves both completion flags after the
selected library copy has been verified; failure to save settings restores the
previous selection. Choosing the existing directory does not restart the app.

A successful import returns `awaiting_restart`, never immediate `completed`.
Startup finalizes `activated_at` only after opening and reading the selected
library. The UI resumes the cleanup question from the receipt. Heavy migration,
capacity, fingerprint and cleanup work runs on blocking workers; the application
SQLite mutex is not held during that work. Job polling is optional and process
local; the receipt is the restart authority.

Cleanup requires verified activation, unchanged source and destination catalog
fingerprints, a known legacy root, no open legacy database on Windows, and an
unchanged expiring artifact review. The eligible whitelist is the verified
legacy database and thumbnail directories whose entire contents are recorded
in the old cache manifest. Media and indexed directories always take priority
and remain protected. Unknown caches, settings/credentials, models, backup
archives, WAL/SHM sidecars and other files are retained. A refusal is persisted;
manual Settings entry can review it later. Only the exact reviewed eligible
paths go to system Trash, with partial failures reported and no permanent-delete
fallback. Older unverified receipts remain readable but never authorize cleanup.

Update download progress emits `percent: 100`, `done: false` after byte transfer
and before signature retrieval/verification, including small or fast downloads.
The UI displays verification at this boundary. `done: true` and the resolved
command path still require successful verification; no DTO or command changed.

## ComfyUI live monitor

`start_comfyui_monitor({ endpoint, onEvent: Channel<MonitorEvent> })` returns
`{ session_id, client_id, endpoint }`. `stop_comfyui_monitor({ sessionId })`
resolves null; a stale ID cannot stop a newer session. Native startup/stop run
on blocking workers, with no library/config/database locks held over network I/O.
The idle service does no I/O. Explicit connection persists across dialog closure;
Disconnect or application-state teardown cancels it. Replacing a connection retires
the prior worker; concurrent lifecycle transitions reject rather than queue threads.

The endpoint permits HTTP(S) with an optional reverse-proxy path, without embedded
credentials, query or fragment. HTTP redirects are not followed, TLS remains
verified, and WebView CSP is unchanged. HTTP responses and WebSocket frames are
capped at 8 MiB. Binary previews are discarded; only documented JSON messages up
to 256 KiB are normalized and forwarded, with progress throttled to 10 Hz. Queue
snapshots reconcile every three seconds (debounced earlier on status changes),
retaining at most 100 running and 100 pending jobs, 20 history entries and 8 devices.
Graphs are capped at 500 nodes/2 MiB. Unknown fields and queue extra_data are not
forwarded; history/statistics failures are explicit optional errors. DNS resolution
uses the OS resolver; connect/read timeouts do not promise a hard bound on DNS.

MonitorEvent is a tagged union: `connection { status, error }`,
`snapshot { snapshot }`, or `execution { message }` with a `type` discriminator.
Nested fields retain snake_case; absent execution IDs/nodes/progress use null,
not inferred values. Rust DTOs in `omera-comfy::protocol` and TypeScript interfaces
in `comfy-monitor.ts` round-trip `tests/fixtures/comfy-monitor.json` separately
from command inventory validation. Existing generation submission gains the active
monitor client_id only for the same normalized endpoint, preserving any explicit
client_id already supplied. Server-scoped progress for another client's jobs may
be unavailable; queue snapshots still report those jobs without invented progress.

## Capture ingest and the loopback endpoint (#461, #462) — IMPLEMENTED

Capture is one publication routine reached three ways: the gallery's paste and
drop handlers, the loopback `/v1/capture` endpoint, and (later) the browser
extension. All three share the same guarantees.

**Ingest IPC.**

| Command | Purpose |
|---|---|
| `capture_clipboard_image` | Publish pasted image bytes (base64) into a managed vault or the Inbox. |
| `capture_drop_files` | Import OS-dropped paths, one outcome per file. |
| `find_dropped_duplicates` | Report which dropped paths already match stored content. |
| `cancel_capture_ingest` | Set the cooperative cancellation flag for the batch in flight. |
| `backfill_content_hashes` | Hash a bounded page of pre-1.0 rows so duplicates can be found among them. |
| `get_capture_status` | Endpoint state, address, minimum extension version and pairings. |
| `apply_capture_settings` | Start or stop the listener to match the saved toggle. |
| `create_capture_pairing` | Mint a token; the plaintext is returned exactly once. |
| `revoke_capture_pairing` | Revoke a pairing; its token stops working immediately. |

**Publication order.** Bytes are written into `<vault>/.omera_staging`, moved
into their final name without overwriting, and only then is the row written. A
cancellation is checked before the move and leaves neither a record nor a file.
A failed row insert removes the published file, so an aborted capture cannot
orphan media. Drops stream from disk (`ingest_path`) and hash while copying, so
a large video never has to fit in memory.

**Inbox.** A capture with no destination is recorded with `folder_id = NULL`
and its bytes live in `<vault>/.omera_inbox`, a dot-directory the scanner
prunes. Scanning the vault therefore never silently files an Inbox item. Filing
changes only `folder_id`; the path on disk never changes.

**Destinations.** Only a managed vault is writable. A linked or pipeline folder
is refused before anything is staged, and no capture ever writes into a linked
folder.

**Duplicates.** `files.content_hash` is a SHA-256 written on ingest and
backfilled lazily in bounded pages, never at startup. `reuse_existing` (the
default for the extension) reports the existing row and does not store a second
file; `keep` stores another copy under a free name. The gallery asks before a
drop chooses either.

**Endpoint.** `/v1/capture` (multipart) and `/v1/capture/url` (JSON `{url}`)
are served by an `axum` listener bound to `127.0.0.1` only, started only when
`capture_enabled` is on. `/v1/health` answers without authentication.
`/v1/folders` also answers without a token and returns `{ folders: [{id, name}] }`
for **managed vaults only** — capture refuses a linked folder, so offering one
would be a destination the next request rejects. It carries names and ids, no
paths and no counts.

- **Auth.** `Authorization: Bearer <token>`. Tokens are 32 random bytes, stored
  in the OS credential store; SQLite holds only a `keyring:<uuid>` reference,
  so `config.json`, a configuration export and a cloud snapshot all lack it.
  Comparison is constant-time. Revocation removes the in-memory secret first, so
  an old token fails immediately while its `last_used_at` stays visible.
- **Version handshake.** `X-Omera-Version` is required. Older than
  `0.9.0` answers `426` with `{ code: "outdated_extension", min_extension_version }`;
  `/v1/health` also reports the minimum.
- **Size.** A `Content-Length` above 64 MiB is rejected before reading, and the
  body extractor is capped at the same value; URL fetches use a hard `take`.
- **Type.** A declared `image/*`, `video/*` or `application/octet-stream` is
  required, and the magic bytes must agree with it. Anything else answers `415`.
- **URL path.** http/https only, no credentials; the host is resolved and every
  address checked against loopback, private, link-local, CGNAT, multicast,
  documentation, IPv4-mapped and unique-local ranges. Redirects are followed
  manually and re-validated at each hop, up to three.
- **CORS.** `Access-Control-Allow-Origin` echoes only `chrome-extension://`
  origins, with `Access-Control-Allow-Private-Network: true` and a preflight on
  every route including `/v1/health` and `/v1/folders`, which the extension
  popup reads from its own origin.
- **Extension.** The client is `extension/capture/`; its one network
  destination is `127.0.0.1` and it ships as `omera-capture.zip` plus a
  versioned archive and SHA-256 sums, outside the installer signing path. See
  `extension/capture/README.md`.
- **macOS.** The listener requires `com.apple.security.network.server` in
  `src-tauri/Entitlements.plist`; without it the App Sandbox refuses to bind
  even on loopback. See [SIGNED_UPDATES.md](SIGNED_UPDATES.md).

## Sending an image to ComfyUI as a workflow input (#464) — IMPLEMENTED

`comfyui_image_nodes({ workflowJson })` lists the nodes in the workflow that can
receive an uploaded image: `LoadImage` and image-loader variants in the `load`
role, ControlNet apply/loader variants in the `reference` role. Each entry is
`{ id, class_type, input_key, role, current? }`. A graph with none of them is an
error whose message names the missing node type; the UI shows it instead of an
empty picker. The node is never guessed — the user picks it.

`send_image_to_comfyui_input({ endpoint, fileId, workflowJson, nodeId })` reads
the library row's path, uploads the bytes to `{endpoint}/upload/image` (multipart
field `image`, plus `type=input`), writes the returned name into the chosen
node's `image` input on a copy of the graph, and submits the result to
`{endpoint}/prompt`. The answer carries ComfyUI's own body plus
`omera_input` (the stored name) and `omera_node`.

Contract details:

- **The reference is read-only.** The file and its row are never written, moved
  or copied; `tests/reference-input.rs` asserts unchanged bytes and mtime.
- **The image never enters the workflow JSON.** ComfyUI's stored name is the only
  value that crosses into the graph, so submission size is unaffected by image
  size. The upload cap is 64 MiB.
- **The upload name is unique per send** (`omera-<fileId>-<uuid>.<ext>`), so two
  sends cannot overwrite each other in ComfyUI's `input/` folder.
- **The chosen node is validated before the upload**, so a workflow that cannot
  take an image leaves no stray file behind on the ComfyUI side.
- **The upload answer is constrained**: the name must be a plain file name (no
  separators, no `..`, no leading dot, no control characters) and any subfolder
  must stay inside `input/`. A hostile or confused server cannot point the
  workflow outside its input directory.
- **Failures name the cause and the endpoint**: unreachable, a rejected upload,
  a rejected workflow (ComfyUI's 4xx JSON body is read, not discarded as a
  transport error), or a node that vanished or cannot take an image.
- No schema change, and no new stored setting: the endpoint is the existing
  `comfyui_url`.
