# 🏗️ Omera Architecture

## Identity transition

The active identity is Omera (`com.berryuiki.omera`), repository `BerryUIKI/Omera`, database `omera.db`, and settings prefix `omera_`. Follow [OMERA_MIGRATION.md](OMERA_MIGRATION.md) before switching identity. Storage changes follow [STORAGE_EVOLUTION.md](STORAGE_EVOLUTION.md), preserving applied migrations.

**Omera** is a high-performance desktop application built on **Tauri 2**, **Rust**, **Vue 3**, and **SQLite**. It uses a multi-crate Rust backend to handle heavy I/O, file system operations, and metadata extraction, while providing a modern Eagle-style 3-Pane Studio UI in the frontend webview.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="screenshots/architecture_dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="screenshots/architecture_light.svg">
  <img alt="Omera architecture: Vue 3 frontend over Tauri IPC, the omera app shell, six omera-* Rust crates, and external SQLite, asset, watcher, Civitai, update and cloud services" src="screenshots/architecture_dark.svg" width="100%">
</picture>

---

## 📦 Multi-Crate Workspace Layout

The Rust backend is structured as a modular Cargo workspace rooted at `/Cargo.toml`:

| Crate Path | Role & Responsibility | Key Dependencies |
| :--- | :--- | :--- |
| **`src-tauri/`** | Thin application shell. Manages window state and platform window chrome (`tauri.conf.json` + `tauri.macos.conf.json`), app lifecycle, updater, watcher, cloud backup/sync orchestration and legacy migration coordination, and exposes IPC endpoints to the frontend. | `tauri`, `tauri-plugin-dialog`, `tauri-plugin-opener`, `notify`, `keyring`, internal crates |
| **`crates/omera-domain/`** | Pure domain models, value objects, metadata formats (`MetadataFormat`), sort criteria, search parsing, stacking plans, transform and collaboration types. Zero I/O dependencies. | `serde`, `serde_json` |
| **`crates/omera-metadata/`** | Container sniffers (`detect_container`), Git LFS pointer detection (`lfs`), and metadata extractors for WebUI (A1111/SD.Next), ComfyUI, NovelAI, Fooocus, InvokeAI, EasyDiffusion, LoRA, EXIF, MP4/WebM video, and `.txt`/`.json` sidecars. | `omera-domain`, `kamadak-exif`, `serde_json` |
| **`crates/omera-scan/`** | Recursive recovery scanner plus path-targeted reconciliation, thumbnail generation and manifests, AIGC pipeline, file operations, batch transform/export, and standalone HTML showcase. Uses incremental fingerprinting `(size_bytes, modified_at)`, batches database upserts, and emits progress events. | `omera-domain`, `omera-metadata`, `omera-storage`, `walkdir`, `image`, `rayon`, `trash`, `zip` |
| **`crates/omera-storage/`** | SQLite persistence layer. Owns schema migrations (`MIGRATIONS`), structured metadata indexing, multi-term query builder, model hash and Civitai caches, storage roots, the device-local library registry (`libraries.json`), per-device root mappings, Git LFS storage state, explicit asset relations (`file_relations`), version groups and final markers (`asset_versions`), project assets (`project_assets`), character taxonomy (`file_taxonomy`), `StorageEngine` abstraction, recovery/restore, and live database backup. | `omera-domain`, `rusqlite` |
| **`crates/omera-tagger/`** | Local WD14 / Danbooru ONNX inference and auto-tagging with confidence filtering, plus shared model discovery/download/verification. | `omera-domain`, `ort`, `csv`, `image`, `ureq`, `sha2` |
| **`crates/omera-clip/`** | Local CLIP / SigLIP image and text embeddings for semantic search and visual similarity, plus the shared embedding-model manifest and download/checksum verification. | `omera-domain`, `ort`, `tokenizers`, `image`, `ureq`, `sha2` |

The `omera-cli` binary (in `crates/omera-cli/`) opens `omera.db` directly
through `omera-storage` and shares the core crates for scanning, transform/
export, inference models and file operations. M6 adds the multi-library
registry (`libraries add/remove/switch`), `--allow-libraries` MCP scopes, Git
LFS pointer indexing as `remote_only` with explicit verified fetch, portable
cross-device manifests and per-device `root_id` path remapping. M7 adds
explicit asset relations keyed by stable `asset_id` (`file_relations`, schema
v27) with `relations`/`related`/`compare` CLI commands, MCP relation tools,
manifest relation export/import and a shared comparison implementation. M7+
adds version groups and final markers (`asset_versions`, schema v28) with
`versions` CLI commands, MCP version tools, manifest version export/import and
version markers on file DTOs and manifests. M7 also adds external generation
record import (`metadata import` / MCP `import_metadata`) matching records by
`file_id`, `asset_id` or `content_sha256` without overwriting embedded
metadata unless explicitly requested. M8+ adds multi-file project assets
(`project_assets` / `project_members`, schema v29): scan recognizes Live2D
and generic project manifests, indexes each project as one asset with member
files/roles, links media members to file rows, and exposes `projects`
CLI/MCP commands plus manifest project export. Duplicate inspection is backed
by a persisted `hash` job (`assets hash`) that fills `content_sha256` for
unhashed rows, shared by CLI `find-duplicates` and MCP `find_duplicates`; scan
skips dot-prefixed files (including macOS `._*` AppleDouble files). IP character management adds
structured taxonomy attributes (`file_taxonomy` / `character_taxonomy`, schema
v30) with `taxonomy` CLI commands, MCP tools, `character:`/`costume:`/
`expression:`/`action:`/`style:` search tokens mirrored in the frontend parser
and manifest export/import.

---

## 🗄️ Database & Schema Management

All user metadata, albums, tags, and cached checkpoint models are persisted in a local SQLite database (`omera.db`) located in the OS standard application data directory.

- **Schema Evolution**: Handled via `PRAGMA user_version` migrations. All schema transitions are strictly incremental, atomic, and defined in `crates/omera-storage/src/migrations.rs`.
- **Concurrency & WAL**: SQLite operates in `WAL` (Write-Ahead Logging) mode, enabling non-blocking reads during background filesystem scanning.
- **Maintenance & Safety**: Supports live runtime `VACUUM` compaction and non-locking snapshot export via `VACUUM INTO`.

---

## 🎨 Frontend Architecture

The frontend is built with **Vue 3 Composition API** + **TypeScript** + **Vite**:

### 1. Studio Layout Architecture
- **Window chrome (`TitleBar.vue`)**: Windows and Linux use a frameless window (`tauri.conf.json` `decorations: false`) with custom minimize/maximize/close controls. macOS merges `tauri.macos.conf.json` at build time: it keeps native decorations for rounded corners and native traffic lights, sets `titleBarStyle: "Overlay"` with `hiddenTitle`, positions the traffic lights for the 48 px title bar, and the component hides its custom controls and reserves the top-left inset (`is-macos`). Dragging uses `data-tauri-drag-region`; double-click zoom is handled by the overlay title bar on macOS and by the component elsewhere.
- **Integrated MenuBar (`MenuBar.vue`)**: Desktop dropdown menus (`File`, `Edit`, `View`, `Tools`, `Help`) with clean single-language rendering.
- **Left Navigation (`Sidebar.vue`)**: Collapsible navigation bar managing library views, recursive folder trees, color tags, and smart albums.
- **Center Canvas (`VirtualGrid.vue` & `FileList.vue`)**: Virtualized fixed-width Grid and Waterfall layouts. Viewport resizing changes column count without stretching cards; per-column binary search limits scroll-time visibility work to the active window.
- **Right Property Inspector (`InspectorPane.vue`)**: Tokenized positive/negative prompt chips with one-click copy, model specs table, Flux/SD3.5 guidance, distilled CFG, shift and schedule fields, collapsible dual text-encoder prompts, and raw JSON viewer.
- **Quick Look Lightbox (`LightboxModal.vue`)**: Immersive fullscreen viewer with pan, zoom, keyboard navigation, and video playback with loop, speed, frame stepping and mute.
- **Model Manager & Civitai (`ModelManagerModal.vue`)**: Cache import, hash reverse lookup, cached Civitai preview cards, version update badges and model filtering.
- **Video cards (`VirtualGrid.vue`)**: Frame thumbnails, hover scrubbing, duration badges and stack-aware presentation in Grid and Waterfall.

### 2. State & Localization

- **Action history**: execute/undo/redo admit one transition at a time and reject
  overlapping requests before invoking a callback. Commands move between stacks
  only after callback success, so rejected undo/redo remains retryable in its
  original position. Clearing history while a transition is pending rejects;
  this prevents a completed callback from repopulating cleared history. History
  records callback success, not filesystem atomicity or rollback of partial IPC.
- **Reactive i18n (`src/i18n/`)**: Lightweight reactive internationalization supporting 7 locales (`en`, `zh-CN`, `zh-TW`, `ja`, `de`, `fr`, `es`) and automatic OS language detection (`auto`).
- **Updater (`src/utils/updater.ts` & `UpdateModal.vue`)**: SemVer comparison against GitHub Releases API with automated asset matching and release notes rendering.
  Download and installation both use the streaming Minisign verifier in
  `src-tauri/src/update_verification.rs`. Release tooling shares that verifier,
  pins the public build input and verifies final draft installers and the
  `omera-cli` release archives before publication.
  See [SIGNED_UPDATES.md](SIGNED_UPDATES.md) for key custody and qualification gates.
- **Civitai lookups (`src-tauri/src/civitai.rs`)**: By-hash model lookups are
  cached in the `civitai_cache` table (schema v18) and previews are downloaded
  into the app-data `civitai/` directory, served through the asset protocol.
  Lookups share the HTTPS-only proxy transport, throttle requests and never let
  the WebView load Civitai images directly.
- **Async Feature Surfaces**: Infrequent modals, drawers, managers, onboarding, and comparison views use dynamic component imports and are mounted only while open, keeping their JavaScript and scoped CSS out of the initial bundle.

### 3. Startup and Thumbnail Scheduling

- The shell loads the indexed SQLite library first so the gallery becomes usable without waiting for filesystem I/O.
- Optional startup scans are rate-limited per folder. New installations leave startup scanning disabled by default.
- A cross-platform `notify` watcher records coalesced events in the v10 SQLite journal. After a short quiet period, `omera-scan` reconciles only the affected files or subtrees and the frontend refreshes from SQLite.
- Visible thumbnails have priority. Each viewport change advances a monotonic request generation, canceling stale visible and look-ahead work before decode. Near look-ahead outranks backward look-ahead, begins only after scrolling settles, and runs through serialized bounded batches.
- Gallery surfaces derive the thumbnail tier from rendered dimensions and device scale. The user's resolution preference is an upper bound, so compact cards and Table rows do not pay the decode or disk cost of the largest configured tier.
- On an exact-tier miss, the manifest supplies the smallest valid larger tier for the same source revision. Broken manifest paths are pruned during lookup before the decoder is used.
- Scanner progress crosses the Tauri boundary on a bounded cadence rather than once per file. Completion always emits immediately so the UI receives exact final counts.
- Full scans consume the directory walker as a stream and flush database upserts in bounded batches. The existing fingerprint map doubles as the unseen-file set, avoiding separate full-tree and seen-path allocations. Progress remains indeterminate during discovery and becomes exact on completion.
- Cache misses render lightweight reduced-motion-aware placeholders instead of decoding original full-resolution files inside gallery cards.
- The disk cache is populated lazily rather than generated in full during import. The v11 SQLite manifest records each file revision, size tier, codec, byte count, and rate-limited access time. A background startup worker imports legacy cache files without delaying first paint, and bounded LRU cleanup enforces the configured disk budget.
- Cache statistics, manifest synchronization, clearing, decoding, and eviction run outside the WebView thread. See [PERFORMANCE.md](PERFORMANCE.md) for tradeoffs and the remaining optimization plan.
- Standard library and structured-search queries return `FilePage` batches with an exact filtered total. All three gallery modes request subsequent pages near their loaded boundary and reject stale responses after context changes.
- Page filters execute against complete stored metadata, then the gallery projection removes only raw parameter/workflow fields. Prompt/model display fields and stack identity/order remain in each row, so filtering and grouping semantics are unchanged. Selection and Lightbox navigation hydrate the full record through a revision-aware bounded detail cache.
- Text-query criteria are merged with the active navigation scope before paging. Filtered stack summaries reuse the same SQLite predicate, choose a hero from matching members, and omit single-match groups; expansion requests remain inside that context. Bounded semantic results compute the equivalent summary locally in one pass.

---

## ⚡ Multi-Mode Folders & AIGC Ingestion Pipeline

Omera extends conventional folder management into three high-performance modes (see [INGESTION_AND_STACKING.md](INGESTION_AND_STACKING.md) for full specifications):
- **Link Folders (`link`)**: Zero-copy in-place file surveillance without file movement.
- **Managed Vaults (`managed`)**: Managed repository supporting direct drag-and-drop Copy or Move ingestion.
- **AIGC Ingestion Pipeline (`pipeline`)**: Automated surveillance of WebUI, ComfyUI, and Fooocus output directories with write-lock debouncing, atomic ingest to the library, and non-destructive delayed cleanup (grace period) moving aged source files to the OS Recycle Bin.

---

## 🗃️ Image Stacking Architecture

To solve the "AI Burst / Roll" gallery clutter problem:
- **Burst Clustering**: `omera-domain` builds a mutation-free grouping plan from normalized prompt fragments. It excludes empty prompts and existing stack members, keeps groups inside one folder/model context, and bounds comparisons by the configured generation window before the Tauri adapter persists each stack.
- **Discoverable Organization Flow**: `Tools > Organize Library by Prompt` can rescan either the current folder or every registered folder before applying the saved similarity and time-window preferences.
- **Manual Stacking**: Full keyboard-driven grouping via `Ctrl+G` (stack) and `Ctrl+Shift+G` (unstack).
- **Poker Deck Presentation**: Collapsed stack presentation with item count badges (`📚 N`), inline expansion, hero cover selection (`Alt+S`), and side-by-side comparison (`C`).
- **Filter-Aware Grouping**: Folder, album, tag, favorite, sensitivity, structured metadata, and text filters constrain both stack counts and expanded members. A stack becomes a standalone result when only one member matches.
