# Changelog

All notable changes to the Omera project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [1.2.0] - 2027-01-01

The desktop refresh adds four themes with Classic Dark as the default,
larger labels, a more compact wordmark and five stars with half-star
increments. Stored ratings keep their original precision. Grid and waterfall
layouts now track rendered heights more accurately, including when thumbnails
load at the bottom of a library. Stack controls, menus and dialogs fit
smaller windows.

### Added

- **Desktop multi-library switching** ([#556](https://github.com/BerryUIKI/Omera/pull/556),
  Milestone 25). The desktop app can list, create, register, switch and remove
  libraries and shares `libraries.json` and `library-location.json` with
  `omera-cli`. New IPC commands `list_libraries`, `create_library`,
  `register_library`, `switch_library` and `remove_library` reuse the existing
  registry and location files; `get_app_info` reports the active `library_id`
  and registry `library_name`. Switching validates the stored library identity,
  writes the selection atomically and restarts the app. Removing a registration
  never deletes a database or media.
- **Per-library state isolation.** Non-default libraries use
  `<app-data>/libraries/<library_id>/` for their thumbnail cache,
  `library-config.json` overlay (`root_mappings`, `cloud_backup`), automatic
  backup state and cloud sync namespace manifests, so `file_id` collisions,
  cache clearing and LRU eviction cannot affect another library. The default
  `<app-data>/omera.db` library keeps the historical app-data root. Global
  preferences (theme, locale, thumbnail budget, updates) stay in the shared
  `config.json`.
- **Library UI.** The Database & Storage modal lists libraries with
  active/default/missing/unregistered badges and Switch/Remove actions and
  offers create-new and register-existing forms. Onboarding now distinguishes
  "Create a new library" from "Open an existing library" (register and switch,
  no database copy), and the status bar shows the active library name.
- **`omera-cli` release archives** ([#549](https://github.com/BerryUIKI/Omera/issues/549)). Every release now publishes `omera-cli-<version>-windows-x64.zip`,
  `omera-cli-<version>-macos-aarch64.zip` and
  `omera-cli-<version>-linux-x64.zip`, each with a `.minisig` signature made
  with the pinned update key. Archives contain the binary (with the executable
  bit on Unix) and `LICENSE`; packaging refuses a binary whose
  `omera-cli --json --version` differs from the workspace version. The release
  workflow builds, signs and uploads the archive on each platform and verifies
  the downloaded archives before publishing the draft. CI builds the CLI and
  checks the archive packaging. The desktop installer still does not bundle
  `omera-cli` or add it to `PATH`; `docs/CLI.md` and the READMEs list the
  archives and the absolute-path MCP configuration per platform.
- **Curation in portable manifests** ([#551](https://github.com/BerryUIKI/Omera/issues/551)).
  `omera-cli libraries export-manifest` now carries tag definitions
  (`name`, `color`), user albums (`name`, `description`), per-asset curation
  (`tags`, `albums`, `rating`, `favorite`, `nsfw`, `notes`, `stack_id`,
  `stack_order`) and folder tags (`root_id`, `tags`, `inherit_tags`), all keyed
  by stable `asset_id`/`root_id`. `libraries import-manifest` restores them
  idempotently, creating missing tags and albums, skipping unresolved assets,
  and reporting counts that `--dry-run` also returns without writing. Existing
  manifests without curation fields still import. The single-library
  `export-manifest` JSON adds a per-asset `curation` array; CSV columns are
  unchanged.
- **Library identity protection for backups and restore** ([#561](https://github.com/BerryUIKI/Omera/issues/561)).
  Both local restore (`restore_database`) and cloud snapshot restore
  (`cloud_backup_restore_snapshot`) now compare the backup's
  `meta.library_id` with the active library before staging anything: a backup
  from another library is refused with `[LIBRARY_MISMATCH]` naming both
  identities, and a legacy backup without an identity is refused with
  `[RESTORE_UNVERIFIED]` until the user explicitly confirms (`allowUnverified`
  on both commands). Cloud snapshot manifests record `library_id`
  (`CloudSnapshotMeta.library_id`), and the manifest and the archived database
  are both checked. `backup_database` no longer deletes the destination before
  `VACUUM INTO` (the snapshot is produced in a staging file and published
  atomically) and refuses to overwrite an Omera library database
  (`omera.db`, `<slug>.omera.db`, `berry.db`, or any file carrying a library
  identity) with `LibraryOverwriteRefused`; refusals leave every database file
  and its WAL/SHM untouched. The Database Manager and cloud snapshot list
  explain the refusal, ask for explicit confirmation for unverified backups and
  mark snapshots from another or unknown library; all new strings are in the
  seven locales. No schema migration.

### Fixed

- **macOS sandbox: CLI and desktop default library** ([#570](https://github.com/BerryUIKI/Omera/issues/570)).
  `omera-cli` default library resolution now checks the sandboxed desktop
  container (`~/Library/Containers/com.berryuiki.omera/Data/Library/Application Support/com.berryuiki.omera`)
  before the unsandboxed standard app-data directory. Container-only,
  standard-only and ambiguous states are resolved without merging or modifying
  either database; when both exist the desktop container is preferred and a
  `warning[library_resolution]` naming both paths and `--data-dir`/`--db` is
  printed. `info` and `libraries list` report `data_dir_source` and warnings,
  and an inaccessible container falls back or fails with
  `library_access_unavailable` (exit 5). Explicit `--data-dir`/`--db` skip
  detection.
- **macOS sandbox: linked library access recovery** ([#571](https://github.com/BerryUIKI/Omera/issues/571)).
  The desktop app persists a security-scoped bookmark per registered folder
  root (`folder-access-bookmarks.json`), restores access at startup (including
  stale-bookmark refresh) and exposes `list_folder_access` /
  `reauthorize_folder`. Reauthorization opens the native picker for the same
  root, never registers a duplicate folder and emits `folder-access-restored`.
  Thumbnail failures are classified as `permission_denied`, `unavailable`,
  `decode`, `io` or `canceled` (`thumbnail_error:<kind>: ...`), batch results
  report failure counters, and the gallery shows distinct permission/unavailable
  placeholders, an access recovery banner and automatic retry after access is
  restored.

### Changed

- **Website moved to its own repository** at <https://omera.cuevell.com/>
  ([BerryUIKI/Omera-Website](https://github.com/BerryUIKI/Omera-Website)). The
  `site/` directory, the GitHub Pages workflow and the OG link-card generator
  left this repository; the site is deployed to our own edge server by the
  website repository's workflow. README and wiki links now point at the new
  origin.
- `omera-cli` preview caches resolve to the same per-library state root as the
  desktop app.
- **Local library file names and identity validation** ([#560](https://github.com/BerryUIKI/Omera/issues/560)).
  New libraries created from the desktop app or `omera-cli libraries create`
  are named `<slug>.omera.db` (for example `studio.omera.db`) instead of
  `omera.db`. Registration accepts `<name>.omera.db` and the legacy `omera.db`,
  resolves a folder only when it holds exactly one library database, and
  requires integrity, a supported schema version and a non-empty
  `meta.library_id`. Creating a library refuses a folder that already contains
  any `omera.db` or `*.omera.db` and never overwrites files. The default
  `<app-data>/omera.db` and existing installs are unchanged; no schema
  migration.

## [1.1.1] - 2026-12-27

A patch release with one desktop fix: macOS uses the native window frame again.
Windows and Linux are unchanged.

**Compatibility.** No database schema change (stays at v30), no library or
settings migration, and no change to identity, update trust or `omera-cli`.
Installed libraries open unchanged.

### Fixed

- **Native macOS window chrome** ([#546](https://github.com/BerryUIKI/Omera/pull/546)).
  `src-tauri/tauri.conf.json` disables window decorations for the custom
  frameless title bar used on Windows and Linux. On macOS that produced a
  borderless window: the corners were square and the custom Windows-style
  minimize/maximize/close buttons were shown on the right. A macOS-only
  platform config (`src-tauri/tauri.macos.conf.json`, merged by Tauri at build
  time) now keeps native decorations for rounded corners, uses an overlay
  title bar with a hidden title, and positions the native traffic-light
  controls for the 48 px title bar. `TitleBar.vue` hides its custom controls on
  macOS, reserves the top-left inset for the traffic lights and leaves
  double-click zoom to the overlay title bar. Dragging, the title bar contents
  and the menu bar are unchanged.

## [1.1.0] - 2026-12-25

Omera 1.1 is the CLI and MCP release: the full [CLI/MCP RFC](docs/CLI_MCP_RFC.md)
(v6, accepted and frozen on 2026-12-25) ships as a new `omera-cli` binary and
stdio MCP server that open the same `omera.db` as the desktop app. The desktop
gains the coherence and recovery foundation the RFC depends on, the missing-media
album, the SigLIP 2 semantic search path, and a set of gallery, file-operation
and search fixes.

**Compatibility.** The database schema moves from v21 to v30 and upgrades
automatically on first launch. Existing libraries, ratings, tags, albums, stacks
and notes are preserved; new tables and columns are additive. The desktop app's
UI, identity and update trust are unchanged. The new `omera-cli` binary is not
bundled by the desktop installer yet; build it with `cargo build -p omera-cli
--release` and reference it by path in MCP client configuration.

### Added

- **`omera-cli` and the local MCP server** ([#501](https://github.com/BerryUIKI/Omera/issues/501),
  [#502](https://github.com/BerryUIKI/Omera/issues/502)–[#517](https://github.com/BerryUIKI/Omera/issues/517)).
  A new `crates/omera-cli` binary opens the library directly through
  `omera-storage` (no desktop app needed) and exposes the same code paths as a
  scriptable CLI (`--json` envelope, stable exit codes) and a newline-delimited
  JSON-RPC 2.0 MCP server over stdio (`omera-cli mcp`, read-only by default).
  - **M1 read commands** — `info`, `search` with the app's query grammar,
    `show`, `resolve`, `folders`, `tags`, `albums`, `models`, `stats`,
    `libraries`, plus explicit read-only and read-write database open modes
    ([#503](https://github.com/BerryUIKI/Omera/issues/503)). File DTOs carry
    stable asset identity fields: `asset_id`, `library_id`, `root_id`,
    `relative_path`, `content_sha256`, `availability` and `storage_backend`.
  - **M2 MCP and previews** — granular permissions (`read`, `preview`,
    `organize`, `ingest`, `export`, `move`, `trash`, `models`) with combined
    permission rules, library pinning, `thumbnail` and `contact-sheet` commands
    and `get_thumbnail` / `get_contact_sheet` image tools
    ([#505](https://github.com/BerryUIKI/Omera/issues/505),
    [#506](https://github.com/BerryUIKI/Omera/issues/506)).
  - **M3 metadata writes** — `tags create/delete`, `files tag/untag`, album
    lifecycle, `rate`, `favorite`, `nsfw` and the `organize` MCP tools
    ([#507](https://github.com/BerryUIKI/Omera/issues/507)).
  - **M4 file operations and output** — `folders add`, `scan`, `import`, `move`,
    `trash`, `cull`, persisted background jobs with detached workers and
    cooperative cancel/resume, single-use dry-run plans with TTL and stale/
    mismatch checks, the operation journal and `recover`, `transform`, `export`,
    `estimate-export` and `export-manifest`
    ([#508](https://github.com/BerryUIKI/Omera/issues/508),
    [#509](https://github.com/BerryUIKI/Omera/issues/509),
    [#510](https://github.com/BerryUIKI/Omera/issues/510)).
  - **M5 local inference** — `search --semantic`, `similar`, `embeddings
    index|status`, `autotag`, `models download`, and the `semantic_search`,
    `similar_files`, `embeddings_status`, `index_embeddings`, `autotag_files`
    and `download_model` tools; model download/verification code moved into
    `omera-clip` and `omera-tagger` so desktop and CLI share one implementation
    ([#511](https://github.com/BerryUIKI/Omera/issues/511)).
  - **M6 multi-library, Git LFS and manifests** — `libraries add/remove/switch`,
    MCP `--allow-libraries`, Git LFS pointer detection (`storage_backend:
    git_lfs`, `availability: remote_only`, `content_sha256` from the pointer
    `oid`), `assets availability` / `assets fetch`, `folders remap`, portable
    cross-device manifests (`libraries export-manifest` / `import-manifest`)
    and MCP `get_asset_availability` / `fetch_assets`
    ([#512](https://github.com/BerryUIKI/Omera/issues/512)).
  - **M7 relations, versions and metadata import** — explicit asset relations
    (`relations add/remove/list`, `related`, MCP `add_relation`,
    `remove_relation`, `list_relations`), version groups and final markers
    (`versions list/add/final/unmark/remove/compare`, MCP `list_versions`,
    `add_version`, `mark_final_version`, `unmark_final_version`,
    `remove_version`, `compare_versions`), `compare`, and external generation
    record import (`metadata import <json>` / MCP `import_metadata`)
    ([#513](https://github.com/BerryUIKI/Omera/issues/513),
    [#514](https://github.com/BerryUIKI/Omera/issues/514),
    [#517](https://github.com/BerryUIKI/Omera/issues/517)).
  - **M8+ project assets and character taxonomy** — scan recognizes Live2D and
    generic project manifests and indexes a project as one asset with member
    files and roles (`projects`, `projects show`, MCP `list_projects` /
    `get_project`); structured character/costume/expression/action/style
    attributes (`taxonomy list/values/set/clear`, MCP `get_taxonomy`,
    `list_taxonomy_values`, `set_taxonomy`, `clear_taxonomy`) with
    `character:`/`costume:`/`expression:`/`action:`/`style:` search tokens in
    both the Rust and frontend parsers ([#515](https://github.com/BerryUIKI/Omera/issues/515),
    [#516](https://github.com/BerryUIKI/Omera/issues/516)).
  - **Hash backfill and duplicates** — `assets hash` fills `content_sha256`
    through a resumable `hash` job, `find-duplicates` and MCP `find_duplicates`
    group by hash and report unhashed rows; scans now skip dot-prefixed files
    such as macOS `._*` AppleDouble files.
  - M2 field acceptance against the real Huayuqi asset set is recorded in
    [docs/M2_FIELD_ACCEPTANCE.md](docs/M2_FIELD_ACCEPTANCE.md).
- **Desktop coherence, lock classes and operation recovery**
  ([#504](https://github.com/BerryUIKI/Omera/issues/504)). The desktop app keeps
  a dedicated long-lived read-only `PRAGMA data_version` monitor (focus and idle
  checks) so external CLI/MCP writes appear without a restart; file operations
  take library-scoped OS advisory lock classes and record a per-item operation
  journal that startup reconciliation and `omera-cli recover` can roll forward
  or finalize.
- **Missing-media album for lost files**
  ([#481](https://github.com/BerryUIKI/Omera/pull/481)). A file that disappears
  from disk is marked `missing_at` instead of deleted, keeping its ratings,
  tags, albums, stacks, notes and embeddings; missing rows appear only in a
  reserved "Missing media" system album and restore automatically when the file
  returns.
- **SigLIP 2 semantic search path** — the app downloads and verifies the vetted
  SigLIP 2 model (new IPC `list_downloadable_clip_models`, `download_clip_model`
  with progress, cancel, staging and checksum verification), loads CLIP and
  SigLIP through a model spec derived from the model directory, scopes semantic
  results to the active folder/album/tag/Inbox filter with real totals and
  pagination, and defaults new installs to SigLIP 2.

### Fixed

- **Read-only linked folders are protected from Move and Trash**
  ([#483](https://github.com/BerryUIKI/Omera/issues/483)). File operations now
  plan every copy, move and trash request through one shared planner in Rust;
  destructive actions on external linked sources are blocked there, while Copy
  from a linked folder remains available and carries owned sidecars. The
  operation dialog previews blocked items with reasons and only executes allowed
  items in mixed selections, leaving linked originals, sidecars and index rows
  intact. Stack-draft culling uses the same planner.
- **Moving or trashing one image keeps shared and unrelated sidecars safe**
  ([#484](https://github.com/BerryUIKI/Omera/issues/484)). Same-stem `.txt` and
  `.json` files are included only when every media sibling with that stem is in
  the same batch and the content looks like generation metadata. Shared sidecars
  stay with the remaining media, unrelated same-named text stays in place, and
  the confirmation dialog lists the actual affected files plus excluded sidecars
  and their reasons.
- **Compare respects sensitive-content masking**
  ([#485](https://github.com/BerryUIKI/Omera/issues/485)). Both panes now
  follow the gallery's session masking policy, rendering a blurred image with
  an explicit reveal control and keeping metadata and Prompt Diff hidden until
  revealed. Each pane matches the currently displayed file path, so swapping a
  revealed slot to another sensitive file requires a fresh reveal; revealed
  panes expose a remask control. Stack comparison applies the same policy to
  every member.
- **Keyboard rating follows the visible selection**
  ([#486](https://github.com/BerryUIKI/Omera/issues/486)). Rating, favorite,
  lightbox, reveal and delete shortcuts resolve one target from the checked
  rows and current result set; Ctrl/Cmd-click deselection no longer leaves a
  stale primary, and loads, filtering, refreshes and view/context changes
  reconcile the primary against visible results so commands cannot change a
  deselected or filtered-out file.
- **Newer gallery intent always wins over slower similarity responses**
  ([#488](https://github.com/BerryUIKI/Omera/issues/488)). Browse, search,
  similar-file results and pagination now share one gallery request generation.
  Starting a new request retires older responses and stale pagination, so a
  slower similarity search can no longer replace newer results or clear the
  active loading indicator.
- **Keyboard rating uses confirmed writes and refreshes filtered views**
  ([#490](https://github.com/BerryUIKI/Omera/issues/490)). Single-file rating
  shortcuts now await the backend through the shared curation path, show write
  failures instead of leaving an unsaved score, and refresh rating-filtered or
  rating-sorted results so items that no longer match disappear.
- **Partially successful file operations refresh and retry only failed items**
  ([#487](https://github.com/BerryUIKI/Omera/issues/487)). Copy, move and
  trash now return a per-file outcome report instead of an aggregate count or
  error string. The operation dialog records each file's result, refreshes the
  gallery after any mutation, keeps errors and progress visible, retries only
  failed items, and prevents Escape, backdrop clicks or the close button from
  dismissing a running operation.
- **One ten-point rating control across every editor**
  ([#489](https://github.com/BerryUIKI/Omera/issues/489)). The inspector and
  lightbox now show ten star buttons with the exact numeric score instead of
  representing scores 5 through 10 with five filled stars. Keyboard shortcuts
  cover 1–9 and Shift+0 for 10 (0 still clears), and docs, help content and all
  locales reflect the shared ten-point scale so scores 5, 6, 8 and 10 round-trip
  unchanged.
- **Search input accessibility and debounce** — the search box is a proper
  combobox with `aria-expanded`/`aria-controls`/`aria-activedescendant`, starts
  with no active suggestion, does not capture Tab, cancels a pending debounced
  search when cleared or when a suggestion is accepted, and keeps placeholders
  short with examples shown as focus help.
- **Capture startup failures stay visible** — saving settings after a listener
  failure keeps the Capture tab and dialog open with the error and a retry
  instead of closing over the alert.
- **Queued jobs are not reported interrupted before a worker claims them**, and
  project manifest paths match canonically on Windows short-name paths.

### Changed

- **Schema v30** — the CLI/MCP foundation (v24), background jobs (v25), library
  root mappings and Git LFS storage state (v26), asset relations (v27), version
  groups (v28), project assets (v29) and character taxonomy (v30) are additive
  migrations applied automatically on first open.
- The desktop model download and verification code now lives in `omera-clip`
  and `omera-tagger`; `src-tauri` keeps thin wrappers and the existing progress
  events.
- The CLI/MCP RFC is finalized at v6 and all tracked workstreams (#502–#517) are
  delivered; the M2 field-acceptance record is in
  [docs/M2_FIELD_ACCEPTANCE.md](docs/M2_FIELD_ACCEPTANCE.md).

## [1.0.0] - 2026-12-13

Omera 1.0 is the release the local library is finally presented as its own
product: the interface is built on the 1.0 identity handover rather than the
pre-1.0 skin, and everything the 1.0 train promised for import, capture and
organizing landed in 0.8.0 immediately before it.

**The train skipped 0.9.0.** [SIGNED_UPDATES.md](docs/SIGNED_UPDATES.md) and
[OMERA_1.0_MILESTONE_IMPACT.md](docs/OMERA_1.0_MILESTONE_IMPACT.md) planned
0.8.0 → 0.9.0 → 1.0.0. 0.9.0 carried one line item, *reference to generation*,
and it was not built: no code path takes a reference through to a generated
output beyond the 0.8.0 reference-to-ComfyUI upload. Rather than tag a 0.9.0
with no content, 1.0.0 ships after 0.8.0 and *reference to generation* moves to
the post-1.0 roadmap. The consequence for the installed-update ledger is that
the accepted transitions are 0.7.1 → 0.8.0 and 0.8.0 → 1.0.0 (a skipping jump),
not the three-step chain the plan assumed.

### Changed

- **Omera 1.0 identity across the interface.** The app now renders on the
  handover's token layer: `src/design-tokens/tokens.css` is the only file holding
  literal colour, and every component reads `--om-*` (or a legacy alias mapped
  onto it). Inter and JetBrains Mono are self-hosted from local woff2 files — no
  remote font origin — with data values set in mono and tabular figures. The
  frame takes the spec's numbers (48 px title bar, 220 px sidebar, 280 px
  inspector, 168 px thumbnail reflowing within 96–320, 28 px nav rows, 44 px
  toolbar), selection is a 2 px ground gap under a 1.5 px action line rather than
  a glow, dialogs settle with an 8 px rise over 220 ms instead of scaling in, and
  radii resolve from the 2/4/8/12/16/999 scale. Toolbar glyphs come from the
  24-glyph, 24 px-grid `AppIcon` set, the violet theme is retired in favour of
  system/midnight/graphite/light (a stored `violet` selection opens as
  `midnight` and is rewritten on the next settings save, not reset to system),
  and the new mark, wordmark, favicons and app
  icon ladder ship in the shell. The identity documents are vendored under
  [docs/brand](docs/brand/README.md).

## [0.8.0] - 2026-12-13

The first release on the 1.0 train, and the largest feature release since 0.6.0:
Eagle `.library` import, an Inbox for unfiled items, Smart Folders, folder-level
tags, clipboard and drag ingest, the loopback capture endpoint with its browser
extension, and a reference-to-ComfyUI handoff. Release notes call this a beta; it
is published as a normal release, never a GitHub prerelease, because the updater
resolves `releases/latest`.

Milestones 21 and 22 were planned as 0.8.0 and 0.9.0. Their implementation landed
in one cycle, so this release carries both sets of features: the organization
layer (Eagle import, Inbox, Smart Folders, folder tags, clipboard and drag
ingest) and the reference-capture layer (loopback endpoint, browser extension,
macOS listener entitlement, reference-to-ComfyUI). 0.9.0 therefore carries what
remains of the 1.0 scope, chiefly the reference-to-generation handoff.

### Added

- **Eagle `.library` import** ([#457](https://github.com/BerryUIKI/Omera/issues/457)).
  A read-only `omera-eagle` crate parses Eagle 4's on-disk format — the
  `metadata.json` folder tree, each item's `<id>.info/metadata.json` and
  `tags.json` — and copies media into a managed vault before writing any record.
  A preview classifies every item as imported, duplicate, trashed, unsupported or
  broken before a single write; re-runs are idempotent on the Eagle item id;
  drawings and other unsupported containers are reported rather than skipped
  silently; and the source library is fingerprinted before and after so a write
  into someone else's data is caught. Eagle `star` 0–5 maps to Omera `rating`
  1–10, multi-folder items become folder tags, and notes, source URL, tags and
  palettes are carried across. Covered by a 10,000-item fixture and a
  byte-identical re-run test.
- **Inbox for unfiled items** ([#458](https://github.com/BerryUIKI/Omera/issues/458)).
  An imported, captured or dropped item without a destination is unfiled rather
  than refused, and the sidebar offers a single triage queue with a bounded
  count. Removing a folder now files its items into the Inbox instead of
  deleting them.
- **Smart Folders** ([#459](https://github.com/BerryUIKI/Omera/issues/459)).
  Persisted rule-based collections over the existing query grammar, with create,
  update, duplicate and delete, live sidebar counts, and a per-folder error state
  instead of a silently empty result when a rule stops parsing.
- **Folder-level tags** ([#460](https://github.com/BerryUIKI/Omera/issues/460)).
  Tags attach to folders with opt-in inheritance, so every tag on a nested path
  applies exactly once. The Inspector separates direct from inherited tags, and
  the `tag:` token matches both through one grammar. Linked folders on disk are
  never written.
- **Clipboard and drag ingest**
  ([#461](https://github.com/BerryUIKI/Omera/issues/461)). Pasting an image with
  no text field focused imports it, while pasting into the search bar, a rename
  field, the prompt editor or any textarea still pastes text. Dropping files
  opens a keyboard-operable destination list that remembers the last choice and
  defaults to the Inbox. A drop whose content already exists asks whether to
  reuse the existing item or keep another copy, and a long batch shows progress
  with a cancel button instead of blocking the gallery. Content is hashed once on
  the way in, so the duplicate check costs no second read.
- **Loopback capture endpoint**
  ([#462](https://github.com/BerryUIKI/Omera/issues/462),
  [#465](https://github.com/BerryUIKI/Omera/issues/465)). An `axum` listener on
  `127.0.0.1` (default port 8724), started only when the user turns capture on.
  The pairing token is 32 random bytes held in the OS credential store; SQLite
  keeps only a `keyring:` reference, so a configuration export or cloud snapshot
  cannot leak it. Requests need the bearer token and an `X-Omera-Version`
  handshake, bodies are capped at 64 MiB before and during the read, and the
  declared type must agree with the magic bytes. The URL path refuses loopback,
  private, link-local, CGNAT, multicast and documentation ranges and re-validates
  every redirect. Settings → Capture shows the listener state, port, minimum
  extension version and every pairing with its last-used time; a token can be
  revoked, which stops it working immediately.
- **The Omera Capture browser extension**
  ([#463](https://github.com/BerryUIKI/Omera/issues/463)). A Manifest V3
  extension for Chrome and Edge: right-click an image to save it to the library,
  with a destination submenu built from the app's managed vaults. It talks to
  `127.0.0.1` only, falls back to fetching through the page when a host blocks
  hotlinking, and honours the `srcset` candidate you actually right-clicked.
  Permissions are narrow on purpose: `host_permissions` names `127.0.0.1`, there
  is no `<all_urls>` and no persistent content script, and a fixed manifest `key`
  keeps the extension id stable so re-packing never needs re-pairing. It ships as
  `omera-capture.zip` with a versioned copy and SHA-256 sums, uploaded by its own
  publish step outside the installer signing path.
- **Send a library image to ComfyUI as a workflow input**
  ([#464](https://github.com/BerryUIKI/Omera/issues/464)). The inspector gains
  *Send as ComfyUI input*: the image is uploaded to ComfyUI's `input/` folder and
  the name is written into the `LoadImage` or ControlNet node you choose, then
  the workflow is queued. The node is never guessed, a workflow without one says
  so before anything is uploaded, and the library copy is never modified. A
  regression test runs the whole path against a local ComfyUI-shaped fixture.
- **Organization schema, v20 and v21.** v20 rebuilds `files` with a nullable,
  `ON DELETE SET NULL` `folder_id` and adds `folders.parent_id`,
  `folders.inherit_tags`, `folder_tags`, `smart_folders`, `files.notes`,
  `files.source_url` and an indexed `files.content_hash`. The rebuild suspends
  foreign keys and verifies `foreign_key_check` afterwards, so the table swap
  cannot cascade child rows away. v21 adds `files.source_title`,
  `files.captured_at`, `files.capture_channel` and the `capture_pairings` table,
  which stores only a keyring reference to each token.

### Changed

- The IPC inventory generator now reads commands from the focused modules beside
  `commands.rs`, so moving a command out of that file no longer drops it from the
  generated documentation. The registry reads 198 commands.
- `docs/ROADMAP.md` declares 1.0 as the next package, adds Milestones 21–23, and
  moves Milestones 18–19 behind it, with color analytics first.
- The English, Japanese, Simplified Chinese and Traditional Chinese READMEs
  describe the 1.0 scope instead of the retired "Milestones 18–19 are next"
  caption, and no longer cite v0.5.0 as the roadmap state.
- `docs/DELIVERY_ROADMAP.md` gains Phase 7 for the 1.0 train;
  `docs/SIGNED_UPDATES.md` and `docs/RELEASING.md` record the per-release
  acceptance rule, the no-prerelease rule for 0.8.0/0.9.0, and the separation of
  the extension zip from the installer signing path.
- `site/privacy.html` discloses the optional loopback listener, the browser
  extension's data handling, and the `network.server` entitlement.
- The 1.0 scope is frozen in
  [docs/OMERA_1.0_SCOPE_AND_RELEASE_PLAN.md](docs/OMERA_1.0_SCOPE_AND_RELEASE_PLAN.md)
  with its milestone impact in
  [docs/OMERA_1.0_MILESTONE_IMPACT.md](docs/OMERA_1.0_MILESTONE_IMPACT.md), and
  the nine workstreams are tracked as issues
  [#457](https://github.com/BerryUIKI/Omera/issues/457)–[#465](https://github.com/BerryUIKI/Omera/issues/465).
  The Eagle 4 on-disk format and its `star` (0–5) to `rating` (1–10) mapping are
  documented there, and Eagle import joins
  [docs/INGESTION_AND_STACKING.md](docs/INGESTION_AND_STACKING.md) as a fourth
  ingress path.

### Fixed

- Close the native installed-upgrade gate in
  [#256](https://github.com/BerryUIKI/Omera/issues/256). The owner recorded
  in-application updates completing on macOS aarch64, Windows x64 and Linux x64,
  on both an adjacent version step and a step that skipped intermediate
  releases, against the signed stable releases v0.5.2 → v0.6.0 → v0.7.0 →
  v0.7.1. The altered-installer, missing-signature and wrong-key cases,
  credential-store preservation and a per-platform restart-and-reopen check were
  not itemised in that report and remain unrecorded. See
  [docs/SIGNED_UPDATES.md](docs/SIGNED_UPDATES.md).

### Compatibility

- Database schema moves from v19 to v21. Both migrations apply automatically on
  first launch; the v20 rebuild keeps existing folders, files and child rows, and
  an item that loses its folder becomes unfiled rather than deleted.
- Application identity, signing trust and the Windows runtime floor are
  unchanged. Pre-1.0 legacy "Berry" discovery/import and separately confirmed
  legacy cleanup remain supported.
- The capture listener is off by default: no socket is opened and no credential
  is created until the user enables it in Settings → Capture. The macOS builds
  carry `com.apple.security.network.server` so the listener can bind under the App
  Sandbox.
- Validation limits: the 10,000-item Eagle fixture is synthetic, and the three
  sampled real libraries were used to derive the field mapping rather than
  re-imported in CI. The extension was exercised against local fixtures; its
  manual matrix (Chrome and Edge, a hotlink-protected image, `srcset` selection,
  duplicate, revoked token, a 70 MiB file, the app closed mid-save) has not been
  recorded. The installed-update matrix restarts for this train: 0.7.1 → 0.8.0
  has not yet been accepted on any platform, and the motion-score real-media
  measurements and the measured storage-evolution work remain open.

## [0.7.1] - 2026-12-13

A documentation-only patch release. No application code, schema, configuration
field, identity or update-trust input changes, so an installed 0.7.0 library and
its settings open unchanged.

### Fixed

- Correct the registered IPC command count to 171 in `CLAUDE.md` and
  `docs/API_CONTRACTS.md`. The generated inventory had reported 171 since the
  motion-score commands landed in 0.7.0 while both documents still said 167 and
  169.
- Record the published v0.7.0 release in `docs/SIGNED_UPDATES.md`, including the
  tag commit, the green release run, the asset inventory and the unsigned
  `app.tar.gz` bundle byproduct. The preparation section previously still said no
  tag, release or asset had been created, and `docs/RELEASING.md` still named
  v0.6.0 as the latest published release.
- Reconcile the roadmap and validation log with three consecutive signed stable
  releases (v0.5.2, v0.6.0, v0.7.0) rather than two, so the installed-update
  matrix in #256 is described against published versions. Milestone wording no
  longer calls v0.7.0 a release candidate.

### Compatibility

- Database schema stays at v19; no migration runs on this version.
- Application identity, signing trust and the Windows runtime floor are
  unchanged. Pre-1.0 legacy discovery/import and separately confirmed legacy
  cleanup remain supported.
- The installed-upgrade matrix (#256), the motion-score real-media measurements
  and the measured storage-evolution work remain open; this release records
  documentation corrections and adds no validation evidence.

## [0.7.0] - 2026-12-08

### Added

- Video motion score, derived from decoded frames and stored per asset. Hovering
  a video card scores it once, riding the decode the thumbnail already needed,
  and Settings gains a bounded "Compute Motion Scores" sweep for the rest of the
  library. The sweep pages by id cursor so a clip this machine cannot decode
  does not block the ones behind it, stops after a run of consecutive failures
  rather than grinding through an undecodable library, and can be cancelled
  mid-run. A score is only written when the file's modification time still
  matches the decode, and anything unmeasurable stays unscored rather than
  being recorded as motionless.
- Filter videos by motion score (0–100). The `motion:` token takes the same range
  grammar as the other numeric facets (`motion:>=60`, `motion:10..30`,
  `motion:0`), and the filter drawer offers Still / Subtle / Lively / Dynamic
  bands. A clip that has not been measured holds `NULL` and no comparison
  matches it, so it drops out of a motion-filtered result instead of being
  counted as motionless.
- Filter videos by pixel width and height (with SD / HD / FHD+ / 4K+ presets in
  the filter drawer) and by codec (`h264`, `hevc`, `vp8`, `vp9`, `av1`). The
  `width:`, `height:` and `codec:` query tokens share the existing range syntax,
  codec matching ignores case, and no schema migration is needed because the
  geometry and codec are already in stored metadata.
- Optional completion-driven indexing for a local ComfyUI server: select a
  registered linked output folder when connecting, then saved image events index
  named files and refresh the gallery. Source files and existing ratings remain
  intact; duplicate unchanged events do not trigger another refresh. Monitoring
  alone remains the default. Enabled copy-only pipelines can harvest named outputs
  with sidecars into a separate destination; move pipelines and cleanup are
  excluded. Remote outputs and reconnect history catch-up remain pending.

### Changed

- Motion scoring (new in this release) samples eight fixed positions across a
  clip, reduces each frame to a 64×64 grayscale buffer and averages the mean
  absolute difference between consecutive samples onto a 0–100 scale. The score
  is resolution-independent by construction, insensitive to global brightness
  ramps, and clamped to zero below a dead zone so compression grain does not read
  as movement. Decoding happens in the WebView because no Rust-side video
  decoder is bundled, so a clip the platform cannot decode stays unscored.

### Fixed

- Reserve copied media destinations exclusively during managed import and ordinary
  pipeline publication, preventing a concurrent writer's file from being overwritten.
  Source permissions are retained, including private Unix file modes.
  Explicit legacy pipeline overwrite requests retain their existing behavior.

### Build

- Stop letting the `ort` crate's default `copy-dylibs` feature symlink ONNX
  Runtime into the Cargo target directory. On hosted Windows runners that
  feature's `fs::copy` fallback panicked before compilation started and failed
  every build. The features actually used are now named explicitly; the release
  build already copied those DLLs itself, so packaged output is unchanged.

### Compatibility

- Database schema v19 adds a nullable, indexed `files.motion_score`. The
  migration applies automatically on first launch of this version; existing rows
  report `NULL`, which means "not measured" rather than "still", and a rescan
  preserves a score that has been written instead of clearing it.
- Application identity, signing trust and the Windows runtime floor are
  unchanged. Pre-1.0 legacy discovery/import and separately confirmed legacy
  cleanup remain supported.
- Motion scoring's real-media validation matrix — resolution/bitrate
  consistency, a known-static versus known-busy comparison, the H.264/HEVC/VP8/
  VP9/AV1 decode result per platform, and a bounded batch run — has not been
  recorded. The algorithm ships; those measurements remain open in
  [MOTION_SCORE_DESIGN.md](docs/MOTION_SCORE_DESIGN.md).
- ComfyUI completion indexing was validated with local HTTP/WebSocket fixtures
  only. Compatibility with all real server and custom-node variants is not
  established by those fixtures.
- The complete native installed-upgrade matrix remains pending (#256).

## [0.6.0] - 2026-11-03

### Added

- View ComfyUI API prompt and UI workflow nodes on demand from Inspector or the
  live queue. Inspect inputs, search, navigate with the keyboard, highlight
  connections, and pan/zoom a bounded graph with prompt, sampler, ControlNet and
  LoRA categories.
- Explicit native HTTP/WebSocket monitoring for queue order, active node and
  step progress, recent outcomes and GPU memory. Reconnects retain client
  identity and reconcile snapshots; closing the studio preserves monitoring,
  while Disconnect or application exit stops it. Status bar and Activity expose
  queue/progress/memory summaries. Monitoring does not mutate the queue.
- Prompt Diff in image comparison: select images A/B, compare positive/negative
  and optional CLIP-L/T5 prompts, highlight insertions/deletions and explicit
  weight edits, and compare models, seeds, samplers and other parameters. Full
  details load only for the active pair; late replies are fenced and long-text
  comparison/rendering is bounded. Complete originals remain available to copy.
- Translate the studio and comparison controls into all seven application
  languages. Node viewing uses existing Vue/HTML/SVG and loads on demand.

### Packaging

- Enforce installer size budgets before signed upload and final publication:
  Windows NSIS EXE/macOS DMG 25 MiB, MSI/DEB/RPM 40 MiB, AppImage 120 MiB.
- Add a non-publishing Windows NSIS qualification workflow with exact byte size,
  source revision and SHA-256 receipts. ComfyUI and model weights are not bundled.

### Compatibility

- Database schema, application identity, signing trust and Windows runtime floor
  remain unchanged. Pre-1.0 legacy discovery/import and separately confirmed
  legacy cleanup remain supported.
- ComfyUI validation used local HTTP/WebSocket fixtures; compatibility with all
  real server/custom-node variants is not established by those fixtures.
- The complete native installed-upgrade matrix remains pending (#256).

## [0.5.2] - 2026-11-01

### Changed

- Align sidebar text, icons, rounded corners, spacing and click targets while
  preserving navigation, colors and interactions.
- Add bounded mouse/keyboard panel resizing with per-device width preferences,
  keeping gallery card widths fixed and work proportional to the visible range.
- Use shared line icons and larger prompt/release-note reading text.
- Keep sorting, view modes and thumbnail size available in a compact display
  disclosure in narrow galleries; retain direct search, filter and privacy controls.
- Extend Activity with bounded session-local export, model-download and update
  history. Progress survives dialog teardown; duplicate operations are blocked
  and partial export failures retain their error and output path.

### Fixed

- Default Windows updates to unattended installation with visible progress and
  automatic relaunch. Remove the hidden-install checkbox from the update flow.
- Render release-note Markdown safely and select authored notes in all seven
  application languages. Group fallback actions and show signature verification
  separately from byte transfer and installer launch.

### Compatibility

- Pre-1.0 legacy discovery/import and separately confirmed legacy cleanup remain.
- Automated regression checks pass. The complete native installed-upgrade matrix
  remains pending (#256); browser fixtures do not qualify real installations.

## [0.5.1] - 2026-10-30

### Fixed

- Make Windows **Update Now** download, verify, and launch installation with one
  click. NSIS updates use the existing installation without first uninstalling,
  preserve shortcuts, and reopen Omera after success. MSI updates use unattended
  Windows Installer mode and request application relaunch.
- Prevent duplicate update operations and state resets while downloading or
  launching installation. Retain verified packages for retry after launch errors.

### Changed

- Show the silent-install option before updating and localize installation
  progress in all seven languages. macOS/Linux retain their explicit package
  installation steps.
- Update the localized help guide, user documentation, architecture diagrams,
  and website to describe current features and supported release platforms.

### Release testing

The updater implementation passed the Windows frontend build, 318 frontend
regressions, workspace Rust tests, strict formatting and linting, memory/scroll
checks, and the 167-command IPC inventory check. Candidate CI and signed installer
qualification are tracked separately. The real installed-update platform matrix
remains incomplete (#256); these checks do not establish native upgrade or
data-preservation acceptance. Older installed builds receive the new one-click
flow only after upgrading to this version. Legacy discovery and supported import
remain available throughout pre-1.0; cleanup requires a separate explicit
in-application decision.

---

## [0.5.0] - 2026-10-26

### Added

- Parse Flux.1 and SD3.5 A1111/Forge generation parameters, including Guidance,
  Guidance Scale, Distilled CFG Scale, Shift, and Schedule type. Parameter keys
  are matched case-insensitively.
- Extract ComfyUI Flux guidance, SD3 sampling shift, scheduler names, and
  separate CLIP-L / T5-XXL text-encoder prompts. The Inspector shows the new
  fields and a collapsible dual-prompt section in all seven locales.
- Add direct Civitai integration: checkpoint and LoRA hashes can be looked up,
  results are cached in SQLite (schema v18), preview cards are downloaded
  through the app-data cache and asset protocol, newer published versions are
  flagged, and cached trained words, descriptions and previews can be merged
  into a local LoRA entry.
- Add `lookup_civitai_model`, `get_civitai_cache`, `list_civitai_cache`,
  `fetch_civitai_preview`, and `apply_civitai_to_lora` IPC commands.

### Changed

- Share the HTTPS-only, proxy-aware transport between signed updates and
  Civitai requests. Civitai lookups are throttled, bounded, restricted to
  Civitai HTTPS hosts, and the WebView never loads third-party images directly.

### Fixed

- Stabilize the background backup worker test on slow Windows runners by
  waiting for both the published completion and the cleared running flag.

### Release testing

Windows x64 frontend build, 312 frontend regressions, workspace Rust tests,
strict formatting, all-target linting, and the generated 167-command IPC
inventory passed. A live Civitai lookup and preview download passed, and a dev
build verified the v18 migration plus a real Model Manager lookup, cached
preview, and update badge against a copied library; the active database was
restored unchanged. Native installed WebView/media/gallery checks and the
complete installed-update platform matrix remain incomplete (#256). Legacy
discovery and supported import remain available throughout pre-1.0; cleanup
still requires a separate explicit in-application decision.

---

## [0.4.9] - 2026-10-16

### Changed

- Merge Inspector tabs into one continuous detail flow, with the generation
  summary, model, prompt, and parameters before organization and file details.
- Use expandable long prompts and collapsible negative prompts, LoRA details,
  and raw metadata. Preserve the current view during curation and reset it when
  selecting another image or file revision.

### Fixed

- Wrap Inspector quick actions at narrow widths and improve generation button
  contrast in light themes. Workflow and LoRA trigger actions support keyboard
  activation, and Inspector animations respect reduced-motion preferences.

### Release testing

Windows x64 NSIS/MSI compilation, all 309 frontend tests, and 406 Rust tests
passed (one Rust test remains ignored). Synthetic browser checks cover both
Inspector widths and light/dark themes. Native installed WebView/media/gallery
and the complete installed-update platform matrix remain incomplete (#256).
Legacy discovery and supported import remain available throughout pre-1.0;
cleanup still requires a separate explicit in-application decision.

---

## [0.4.8] - 2026-10-16

### Fixed

- Check for updates through the native backend so WebView CSP and cross-origin
  restrictions cannot block the GitHub API or latest-release redirect fallback.
- Use the current Windows manual system proxy for update checks and signed
  downloads, with explicit proxy environment variables taking precedence. Proxy
  changes take effect on the next request without restarting the application.
- Bound update metadata requests and preserve useful network diagnostics while
  retaining HTTPS enforcement and installer signature verification.

### Release testing

The updater fix passed the frontend build, 306 frontend regressions, workspace
Rust checks and live GitHub API/fallback requests using Windows proxy settings.
The existing native installed-update acceptance limitations from 0.4.7 remain;
this patch does not claim completion of the installed-platform matrix (#256).
PAC/WPAD and proxy bypass lists are not supported by the native update client.

---

## [0.4.7] - 2026-10-15

### Added

- Preview images in the center workspace while keeping library navigation and
  a shared Inspector available. Fit, physical-pixel 100% zoom, panning, optional
  full screen and bounded next-page navigation are available from the viewer.
- Inspector tabs separate image facts and organization, generation parameters,
  and raw metadata. Ordinary photos show technical details and organization
  without empty generation sections.
- Search translated settings descriptions and jump to the matching control.
  Theme choices edit a draft and apply only after preferences save successfully.

### Fixed

- Inspector ratings, favorites and sensitive classifications use the registered
  commands and publish confirmed field changes without replacing newer metadata.
  Marking a revealed image as sensitive masks it again while retaining its tab.
- Returning from preview restores the latest gallery scroll anchor. Late page
  replies cannot navigate after a selection round trip or source replacement.
- Embedded preview keeps application preferences, help, folder and sidebar
  shortcuts available while isolating hidden-gallery actions and nested dialogs.
- Tag and album dialogs close and refresh organization through their actual
  emitted events. Video navigation and source revisions reset the old timeline
  and replace the video element.

### Changed

- Load non-English translation catalogs only when needed. The main JavaScript
  asset decreases from 695 kB to 374 kB, with all seven languages still packaged.
  Saved-language startup, legacy language preferences and the English fallback
  remain supported; failed catalog loads retain the active interface language.

### Release testing

Native installed WebView, real-media/video, gallery/reduced-motion and complete
Windows x64, macOS Apple Silicon and Linux x64 installed-update acceptance remain
incomplete ([#256](https://github.com/BerryUIKI/Omera/issues/256)). Automated
regressions, synthetic browser checks and signed package verification do not
establish native acceptance. Legacy discovery and supported import remain
available throughout the pre-1.0 series; cleanup still requires a separate
explicit in-application decision after destination validation.

---

## [0.4.6] - 2026-10-14

### Added

- First Omera setup now lets users choose the application language and database
  directory, including users who completed onboarding in Berry. Media, settings,
  models and caches keep their existing locations.
- Reviewed legacy import plans show source/destination paths, storage estimates
  and warnings. Verified snapshots activate after restarting; source libraries
  remain intact. Optional cleanup requires a separate explicit decision and
  revalidates the reviewed artifacts before removing eligible application data.
- Clicking the application version opens the update check; the titlebar includes
  a link to the Omera GitHub repository.

### Fixed

- Legacy imports reject changed or redirected sources, detect open legacy
  databases on Windows, and stage snapshots without replacing an active library.
- Setup and migration feedback is localized in all seven supported languages;
  Windows capacity checks and byte-size formatting report storage consistently.

### Changed

- The project license is now Apache License 2.0. Package metadata, contribution
  guidance, translated READMEs, user guides and the website reflect the change.
- Installation guides document database selection, restart activation and
  separately approved cleanup. Website download fallbacks open the official
  release page when current package information is unavailable.

### Release testing

This release is requested by the owner. Automated regressions and signed package
checks remain separate from native installed-update acceptance. The complete
Windows x64, macOS Apple Silicon and Linux x64 installed-update matrix remains
pending ([#256](https://github.com/BerryUIKI/Omera/issues/256)). Legacy discovery
and supported import remain available throughout the pre-1.0 series.

---

## [0.4.5] - 2026-10-12

### Fixed

- Windows setup now requires Visual C++ 2019 x64 `14.29.30157.0` instead of
  inheriting the build machine's newer runtime version. Compatible existing
  installations can continue without an unnecessary runtime upgrade. The floor
  is verified against the required CRT imports and a native ONNX CPU inference
  fixture using the baseline DLLs.
- Runtime checks search both registry views and verify the four required native
  system DLLs. Setup explains missing or outdated files with their detected
  versions and links directly to Microsoft's official x64 redistributable.

### Added

- Windows EXE setup defaults to the system language and lets users select English,
  Simplified Chinese, Traditional Chinese, Japanese, German, French or Spanish.
  Runtime guidance and language-selection text are localized. Silent and passive
  update installations remain free of language-selection dialogs.

### Release testing

Automated regressions, native runtime compatibility and actual Windows installer
compilation are checked separately from installed-update acceptance. The owner
authorized this patch release; further Windows Sandbox testing remains deferred.
The complete Windows x64, macOS Apple Silicon and Linux x64 installed-update
matrix remains pending ([#256](https://github.com/BerryUIKI/Omera/issues/256)).

---

## [0.4.4] - 2026-10-12

### Added

- Opt-in automatic database/configuration snapshot backups, interval settings,
  last-result feedback and restart/failure recovery. Media and external credentials
  are not included in these snapshots.
- Saved Table column preferences, expandable Table stacks, clearer selection
  scope, prompt insights and a session masking shortcut.
- Signed update installers with adjacent `.minisig` files, pinned verification
  trust, fail-closed download/install checks and manual installation guidance.

### Fixed

- Windows setup now checks the required system Microsoft Visual C++ x64 runtime.
  The EXE installer links to Microsoft's official download page and rechecks after
  you install or repair the runtime. MSI explains the requirement and stops before
  changing the installation. Runtime DLLs are not bundled; administrator approval
  may be needed for Microsoft's runtime installer.
- Legacy migration, staged restore, source retention, import collisions and
  incomplete scans preserve existing data more reliably.
- Transformation metadata/privacy, sidecar handling and derivative dimensions
  stay consistent with published files. AVIF discovery no longer claims unsupported
  managed-library decoding.
- Cloud transfer limits, cancellation, root namespaces and checksum comparisons
  handle concurrent and same-size changed files more reliably.
- Settings save failures, stale forms, batch refresh, keyboard interaction,
  localized feedback and table/gallery selection behavior are corrected.

### Release testing

This release is published at the owner's request for further testing. Automated
regressions and installer/signing checks are separate from native acceptance.
The owner reports successful automatic-update testing with no issues; the exact
platform/version pair has not yet been recorded. Windows Sandbox testing is
postponed at the owner's request.
The complete installed-update matrix on Windows x64, macOS Apple Silicon and
Linux x64 remains pending, including library/settings preservation and official
next-release discovery/download/install ([#256](https://github.com/BerryUIKI/Omera/issues/256)).
The clean Windows Sandbox 0.4.3 baseline failed startup because its system runtime
was missing; 0.4.4 adds prerequisite guidance before installation.

---

## [0.4.3] - 2026-10-05

### Phase 6 T4 Advanced Transform Controls, Resilient In-App Updater & Windows NSIS Integration

Version 0.4.3 delivers Phase 6 T4 (Advanced Image Transcoding Controls #118, #184), fortifies the in-app GitHub updater against API rate limits, deepens Windows installer integration with Start Menu folder indexing and process safety hooks, introduces ModelScope ultra-fast domestic model mirror downloads for WD14 AI Auto-Tagger, and unifies adaptive UI contrast across 7 languages:

#### ⚡ Phase 6 T4: Advanced Image Transform Controls (#118, #184)
- **Target Size Search (Byte Budget Optimization)**: Iterative search algorithm (bounded to 4 cycles) that converges image quality and dimension downscaling toward an exact target file size (e.g. 1MB/2MB sharing targets) without overshoot or degenerative cycles.
- **Scale Percentage Downscaling**: Aspect-ratio-preserving Lanczos3 scaling supporting 75%, 50%, and 25% downsampling constraints across both managed vault imports and bulk gallery optimizations.
- **Pixel Multiple Alignment**: Enforces 8x (codec DCT block friendly) or 16x (AI tensor/latent friendly) dimension alignment to eliminate padding artifacts and optimize compression efficiency.
- **One-Click Reusable Presets**: Built-in presets for Web Fast Sharing (WebP 80% / 1920px), Archive Grade (AVIF 65%), Target 1MB, and Lossless WebP.
- **Adaptive UI Integration**: Seamlessly integrated into `BatchTransformModal.vue` and `ImportTransformModal.vue` with real-time responsive form controls and estimated savings feedback.

#### 🔄 Resilient In-App Updater & GitHub Fallback (#184)
- **Rate-Limit Resilience (GitHub 403 Fallback)**: Added custom `Omera-Updater` user-agent and an automated fallback engine in `src/utils/updater.ts` that gracefully recovers from GitHub REST API anonymous rate limits (HTTP 403) by querying releases via HTML 302 tag redirection.
- **Canonical Multi-Platform Asset Matching**: Robust asset matcher for Windows (.exe / .msi / legacy installers), macOS (.dmg universal / aarch64), and Linux (.AppImage / .deb), ensuring seamless one-click update detection from v0.4.1 and v0.4.2 onward.

#### 🪟 Windows NSIS Installer Customization & Desktop Integration (#184)
- **Start Menu Folder Organization**: Explicitly sets `startMenuFolder: "Omera"` in NSIS configuration, registering shortcuts cleanly under `%AppData%\Microsoft\Windows\Start Menu\Programs\Omera`.
- **Optional Desktop Shortcut**: Configured NSIS page allowing users to toggle desktop shortcut creation during installation.
- **Process Safety Hooks (`hooks.nsh`)**: Pre-install termination hook (`taskkill /F /IM omera.exe`) to prevent file lock errors during updates, and clean uninstall hooks to remove empty parent application directories.
- **In-App Desktop Shortcut Creation**: Added one-click "Create Desktop Shortcut" button in Settings (`SettingsModal.vue`) with dynamic Shell COM path resolution for both local and OneDrive redirected desktops.

#### 🤖 WD14 AI Auto-Tagger UX & Mainland China Mirror (ModelScope) (#184)
- **ModelScope Domestic Mirror**: Added high-speed direct download support for WD14 Tagger models (`BerryUIKI/wd-v1-4-convnext-tagger-v2`) via ModelScope (`modelscope.cn`), solving slow or blocked network downloads in mainland China.
- **One-Click Auto-Download & Progress Monitoring**: Seamless empty-state onboarding card that downloads models with a single click, streaming real-time download progress, downloaded bytes, and speed (MB/s) with full cancellation support.
- **Light Theme Contrast & Accessibility**: Replaced hardcoded slate/white text in `AutoTagModal.vue` with semantic CSS variables (`var(--color-text-primary)`, `var(--color-text-secondary)`), guaranteeing crisp readability across all themes.

#### 🌐 Complete 7-Language Internationalization
- **Multi-Language Coverage**: Added localized strings across English (`en`), Simplified Chinese (`zh-CN`), Traditional Chinese (`zh-TW`), Japanese (`ja`), German (`de`), French (`fr`), and Spanish (`es`) for all new transform presets, mirror sources, installer options, and download states.

---

## [0.4.2] - 2026-10-04

### Phase 6: Native Image Transcoding, Managed Import Presets & Safe Gallery Optimization

Version 0.4.2 delivers Phase 6 of the Omera roadmap (#118, #182), introducing pure-Rust image transcoding and compression engines, instant export size estimation, configurable vault import optimization presets, non-destructive gallery batch transformation with safe original disposition, and full internationalization across 7 languages:

#### ⚡ Native Image Transcoding & Compression Engines (#118)
- **Pure-Rust AVIF & Lossless WebP**: Built-in support for AVIF encoding (`ravif`) and fast lossless WebP transcoding (`image` / `webp`) in `crates/omera-scan` with tuneable quality and speed tradeoffs.
- **Format Fallback & Reliability**: Graceful fallback strategies during transcoding to ensure zero image corruption and verifiable file outputs.

#### 📊 Export Estimation & Live Preview (#118)
- **Instant Size Estimation (`estimate_export_file`)**: Added fast single-file simulation command calculating exact estimated byte sizes, space delta, and compression percentage before running full batch exports.
- **Export Modal Comparison Card (`ExportModal.vue`)**: Interactive visual before/after comparison showing source size, projected output size, and space savings percentage.

#### 📥 Managed Vault Import Presets & OS Drop Handling (#118)
- **Import Optimization Modal (`ImportTransformModal.vue`)**: Configurable import workflow for managed vaults with resolution downscaling constraints (e.g. max width/height while preserving aspect ratio), target format conversion (WebP, AVIF, JPEG, PNG, Original), AI metadata stripping or preservation, and filename collision handling.
- **Direct Sidebar Import & Drop Routing**: One-click import button on the sidebar and native OS drag-and-drop routing directly to managed vault folders with automatic preset transformation.

#### 🔄 Gallery Batch Transformation with Safe Disposition (#160, #182)
- **Batch Transform Workflow (`BatchTransformModal.vue`)**: Gallery multi-select action to transcode and optimize existing library images in bulk with real-time progress tracking, cancelability, and aggregated savings summaries.
- **Non-Destructive Original Disposition**: Supports three user-chosen policies:
  - `Keep`: Retains the original file alongside the transcoded file.
  - `Archive`: Moves the original into a hidden `.omera_archive/` subfolder preserving relative file structure.
  - `Trash`: Safely relocates the original to the OS system Recycle Bin / Trash without permanent deletion.
- **Linked Folder Read-Only Protection**: External linked library folders are strictly safeguarded against destructive original disposition (`trash` / `archive` disabled, forcing non-destructive output).
- **Metadata & DB Seamless Sync**: Automatically preserves AI generation parameters and updates SQLite database records and thumbnail caches without losing favorites, ratings, or tags.

#### 🌐 Complete 7-Language Internationalization
- **Multi-Language Coverage**: Added localized strings across English (`en`), Simplified Chinese (`zh-CN`), Traditional Chinese (`zh-TW`), Japanese (`ja`), German (`de`), French (`fr`), and Spanish (`es`) for all import, export, and batch transformation dialogs.

---

## [0.4.1] - 2026-10-04

### Theme Contrast & Design Tokens Unification, Aggregated Facet Counts & High-Load Performance Caching

Version 0.4.1 is a maintenance and performance patch release fixing theme contrast issues across dark and light modes, unifying semantic design tokens, aggregating filter/tag statistics into single-pass database queries, and caching distinct metadata models and samplers to eliminate CPU overhead under heavy library load:

#### 🎨 Theme Design Tokens & Contrast Unification (#177, #178)
- **Eliminate Hardcoded Colors**: Replaced all hardcoded dark and light hex values across `SortBar.vue`, `TitleBar.vue`, `SettingsModal.vue`, `TagModal.vue`, `AlbumModal.vue`, and form controls with semantic CSS custom properties (`--color-text-primary`, `--color-text-secondary`, `--color-bg-surface`, `--color-bg-hover`, `--color-bg-card`, `--color-border-subtle`).
- **TitleBar Version Visibility**: Resolved muted version subtitle contrast in Light mode, ensuring crisp readability across all operating systems.
- **Select & Dropdown Contrast**: Fixed native `<option>` background and text contrast across custom select inputs in light mode to prevent unreadable white-on-white text.
- **Automated Theme Regression Test**: Added comprehensive theme contrast tests in `tests/theme-contrast.test.mjs` verifying design token adherence across all components.

#### ⚡ High-Load Facet Aggregation & In-Memory Caching (#180)
- **Single-Query Library Summary Counts**: Replaced separate queries with a unified SQLite query calculating total files, favorites, and NSFW flags simultaneously (`SELECT COUNT(*), COALESCE(SUM(is_favorite), 0), COALESCE(SUM(is_nsfw), 0) FROM files`), cutting startup and navigation IPC latency.
- **Aggregated Tag Counts**: Replaced potential N+1 tag frequency lookups with an indexed `GROUP BY tag_id` aggregation (`get_tag_counts`), directly displaying counts on Sidebar and TagModal chips.
- **Distinct Models & Samplers Facet Cache**: Added thread-safe `RwLock` in-memory caching for `list_distinct_models` and `list_distinct_samplers`, eliminating repetitive full-table JSON parsing across 50,000+ files on repeated drawer opens. Cache is automatically invalidated upon folder scan completion.
- **Sidebar & Tag Badges**: Added live count badges for Favorites and Sensitive navigation items, as well as file count indicators on tag chips.

---

## [0.4.0] - 2026-10-03

### Omera Identity Transition, Single-Instance Lifecycle, Hardened Security & Verified Transformations

Version 0.4.0 is a milestone pre-release completing the official project identity transition to **Omera** (`com.berryuiki.omera`), enforcing single-instance desktop lifecycle, restricting WebView CSP and local protocol boundaries, introducing verified image export and managed vault transformation engines, auto-detecting adult content with user override preservation, and embedding a comprehensive offline feature documentation drawer:

#### 🌟 Omera Canonical Identity & Migration Bridge
- **Canonical App Identity**: Fully transitioned binary naming, application metadata, OS bundles, and packaging to **Omera** (`com.berryuiki.omera`, repository `BerryUIKI/Omera`, primary SQLite database `omera.db`, local preferences prefix `omera_`).
- **Zero-Data-Loss Migration Bridge**: Integrated automatic discovery for legacy Berry AI Studio installations (`berry.db`, `berry_*` local storage keys, and legacy snapshots), migrating them seamlessly into Omera with verifiable receipts (`berry-to-omera-v1`).
- **Core Crate Restructuring**: Reorganized core architectural components under `crates/omera-*` (`omera-domain`, `omera-metadata`, `omera-scan`, `omera-storage`, `omera-tagger`, `omera-clip`).

#### 🪟 Desktop Lifecycle & Security Hardening
- **Single-Instance Enforcement (#124)**: Integrated `tauri-plugin-single-instance = "2"`, preventing duplicate database locks and taskbar clutter by unminimizing and focusing the active application window upon secondary launch.
- **Defense-in-Depth WebView CSP (#107)**: Enforced strict Content Security Policy denying untrusted remote scripts, inline object embeds, and arbitrary frame nesting, while permitting necessary local asset rendering and verified API endpoints.
- **Scoped Local Asset Protocol (#107)**: Removed wildcard scopes (`scope: []`) and dynamically authorized local asset protocol access strictly to user-registered library folders and the managed WebP thumbnail cache.

#### 📤 Verified Export & Transcoding Precision (#158)
- **Format & Extension Agreement**: Synchronized container encoding for `ExportFormat::Original` with resize or privacy options across JPEG, WebP, and PNG, preventing mislabeled file signatures.
- **Strict Privacy Sidecars**: Ensured `.txt` prompt and `.json` metadata sidecars strictly follow effective sanitization policies (`StripAll` completely omits sidecars; `StripAllAiMetadata` scrubs all AI workflow chunks).
- **Collision Suffixing**: Safe collision detection appending numeric increments (`_1`, `_2`) for both directory and ZIP package exports, preventing accidental file overwrites.
- **Accurate Outcome Reporting**: Counted exported items only after verified completion of image and sidecar disk writes, reporting granular per-file errors.

#### 🔄 Staged Image Transformation & Managed Vaults (#159, #160)
- **Managed Import Transformation (T2, #159)**: Optional image compression and conversion during import into managed vaults, with staged decode verification before database indexing; external source images remain unmodified by default.
- **Library Batch Compression & Safe Disposition (T3, #160)**: Gallery batch action to convert and compress existing managed media assets. Supports explicit user-directed original disposition (`Keep`, `Archive` to `.omera_archive/`, or move to OS `Trash` without permanent deletion fallback). External linked folders are strictly read-only.

#### 🔞 Rule-Based NSFW Auto-Detection (#128)
- **Rule-Based Keyword Analysis**: Integrated automated prompt and WD14 tag analysis in `omera-metadata` to flag sensitive content on initial ingest.
- **User Override Absolute Priority**: SQLite upsert policies ensure explicit user curation (`is_nsfw` manual toggle) is permanently preserved across library rescans and folder walks.

#### 📖 Global In-App Help Drawer & Feature Documentation (#137)
- **Offline Help & Feature Guide**: Lightweight, zero-network documentation reader (`HelpGuideDrawer.vue`) featuring 11 feature chapters, quick keyword search, and keyboard shortcut matrix.
- **Smart Context Deep-Linking**: Auto-detects active workspace context (burst stacks, video media, settings, models, CLIP, search) to highlight relevant documentation.
- **Global Keybinding**: Summonable from any screen via `F1` or `Ctrl+Shift+H` / `Cmd+Shift+H`, and accessible via the top MenuBar across all 7 supported UI locales.

#### ⚡ Asynchronous Command Concurrency & Schema Evolution (#102, #135)
- **Asynchronous Command Scheduling**: Offloaded blocking filesystem operations, network requests, and ONNX inference to `tauri::async_runtime::spawn_blocking`, keeping database lock durations minimal.
- **Large-Library Storage Benchmarks**: Verified keyset cursor indexing (`idx_files_cursor_mtime`, `idx_files_cursor_size`, `idx_files_cursor_rating`) and documented query plan metrics across 1k, 10k, and 50k item libraries in `docs/benchmarks/LARGE_LIBRARY_BENCHMARK.md`.

---

## [0.3.0] - 2026-09-21

### Cloud Sync & Export Utilities, Keyset Deep Pagination & Multi-Database Team Studio (Milestones 12, 13, 14)

Version 0.3.0 is a major milestone release delivering batch format conversion and privacy stripping, standalone HTML showcase export, S3 and WebDAV snapshot backup and incremental mirroring, keyset cursor deep pagination for 500,000+ assets, directory fingerprint benchmarking, and enterprise multi-database collaboration support:

#### ☁️ Cloud Sync & Export Utilities (Milestone 12)
- **Batch Transcoding & Packaging (12.1)**: Multi-threaded format conversion to WebP, JPEG, and PNG using Rayon; pure-Rust ZIP archive packaging and directory export.
- **4-Tier Privacy Sanitization (12.1)**: Configurable metadata stripping (`KeepAll`, `StripPromptOnly`, `StripAllAiMetadata`, `StripAll` pixel-only sanitization) removing embedded prompts, generation parameters, and sensitive EXIF/ICC chunks.
- **Filename Pattern Templating & Sidecars (12.1)**: Flexible export naming with tokens (`{name}`, `{date}`, `{model}`, `{id}`, `{rating}`) and optional `.txt` prompt or `.json` metadata sidecars.
- **Standalone Interactive HTML Showcase (12.2)**: Zero-dependency, single `index.html` export containing responsive dark-theme gallery, fullscreen pan/zoom lightbox with keyboard navigation (`Esc`, `←`, `→`), prompt inspector with one-click copying, and instant keyword filter.
- **S3 & WebDAV Snapshot Backup & Restore (12.3)**: Automated and manual snapshot creation targeting AWS S3 (SigV4), Cloudflare R2, MinIO, Backblaze B2, and WebDAV servers (Nextcloud/Synology). Includes hot SQLite `VACUUM INTO`, schema verification, pre-restore rollback backup, and live database connection hot-swapping.
- **Incremental Remote Asset Mirroring & Delta Sync (12.4)**: File-size and SHA-256 change detection for one-way remote asset upload mirroring (bidirectional sync planned), with a token-bucket `RateLimiter` aggregate bandwidth throttle, atomic cancellation, dry-run simulation, and live animated UI progress.

#### ⚡ Keyset Cursor Deep Pagination & Scalability (Milestone 13)
- **Keyset Cursor Deep Pagination**: Virtual gallery scrolling directly integrated with keyset cursors (`search_files_cursor_page` and `search_files_by_query_cursor_page`), eliminating SQLite `OFFSET N` scans and decoupling window counting for \(O(1)\) row traversal (< 1 ms at 40k+ assets, an 84x speedup over offset paging).
- **Directory Fingerprint Benchmarks**: Automated benchmark suite (`crates/berry-scan/benches/directory_fingerprint.rs`) evaluating 4 directory traversal strategies, showing parent directory mtime gating delivers a 2.5x speedup locally and 5.6x speedup over network shares (SMB/NFS/WebDAV).

#### 👥 Multi-Database Support & Team Studio (Milestone 14)
- **Storage Engine Abstraction**: Abstract `StorageEngine` trait supporting SQLite, MySQL 8.0+, and PostgreSQL 14+ backends.
- **Storage Root Mapping**: Cross-platform path normalization (`storage_roots` table and client mount configurations) for multi-user team collaboration across Windows, macOS, and Linux.
- **Optimistic Concurrency Control**: Row-level version tracking (`version` column) detecting concurrent modifications with last-write-wins and set-union conflict resolution.
- **Real-Time Collaboration Sync Engine**: Zero-DevOps change log journal polling engine (`CollaborationSyncEngine`) with automatic cadence adaptation and cross-client event dispatching.
- **Team & Database Settings**: Dedicated configuration tab with live database connection testing, latency ping diagnostics, and storage root mount mapping.

---

## [0.2.1] - 2026-09-19

### Large-Library Performance & Gallery Virtualization (Milestone 13)

Version 0.2.1 delivers comprehensive performance optimizations across gallery rendering, thumbnail caching, database queries, filesystem indexing, and application bundles to ensure fluid navigation with tens of thousands of local images:

#### ⚡ Virtual Gallery & Layout Optimization
- **Responsive Fixed-Width Columns**: Maintained stable card widths during viewport resizing, dynamically adjusting column counts instead of stretching images.
- **Frame-Coalesced Scrolling**: Coalesced scroll events through `requestAnimationFrame`, limiting reactive updates to at most one per rendered frame.
- **Per-Column Binary Search**: Replaced full dataset filtering in Waterfall view with per-column binary search for visible items.
- **Filter-Aware Stack Summaries**: Kept stack counts, heroes, and expanded members aligned with active text, structured, and semantic search filters.

#### 📦 Incremental Data Delivery & Deferred Payloads
- **Bounded 400-Item Paging**: Replaced full table materialization with bounded 400-item SQLite queries returning exact filtered window counts.
- **Deferred Raw Metadata**: Omitted heavy prompt strings and ComfyUI workflow JSON from gallery page IPC; loaded detailed records on-demand with a 64-entry LRU cache.
- **Stale Response Invalidation**: Discarded in-flight page queries when navigation filters, folders, or sort orders change.

#### 🖼️ Smart Multi-Tier Thumbnail Pipeline
- **Persistent Thumbnail Manifest (Schema v11)**: SQLite-backed manifest tracking image IDs, modification times, size tiers, and codecs with rate-limited access tracking.
- **Configurable 2 GB Cache Budget**: Automated LRU eviction maintaining disk usage within the configured budget during generation and background migration.
- **Rendered-Size Tier Selection**: Selected the smallest sufficient thumbnail tier covering rendered card dimensions across Grid, Waterfall, and compact Table rows.
- **Existing Tier Reuse**: Reused existing larger cached tiers for the same revision to eliminate redundant decoding.
- **Cancelable Decode Priority**: Prioritized visible thumbnails before speculative look-ahead, using monotonic viewport generations to drop stale decoding jobs.

#### 📂 Streaming Ingestion & Filesystem Watcher
- **Native Directory Watcher**: Registered long-lived platform watchers with a durable SQLite journal, 750ms quiet-period coalescing, and targeted path reconciliation.
- **Streaming Folder Scans**: Streamed media entries into bounded database batches without keeping full directory trees in memory.
- **Throttled Scan Progress**: Coalesced scan progress IPC events to at most one per 64 files or 100 ms.
- **Startup Scan Cooldown**: Added a six-hour default cooldown preventing repetitive full-tree walks on app launch.

#### 🚀 Bundle & Resource Reduction
- **Async Modal Bundle Splitting**: Dynamically imported 18 infrequent modals and drawers, reducing the entry JavaScript bundle by ~103 KB and CSS by ~87 KB uncompressed (~25 KB gzipped).

---

## [0.2.0] - 2026-09-16

### AI Semantic Search, LoRA Catalog, Multi-Mode Pipelines & Advanced Stacking

Version 0.2.0 is a major milestone release delivering AI-assisted tagging, local CLIP semantic search, a LoRA trigger word library, multi-mode ingestion pipelines, burst image stacking, stack merge safety, and a virtualized waterfall gallery:

#### 🧠 Local CLIP Semantic Search & AI Tagging (Milestone 8)
- **Local CLIP Vision & Text Embeddings**: Integrated ONNX-powered CLIP/SigLIP embedding pipeline with tokenization and batch indexing dashboard (`ClipManagerModal.vue`).
- **Natural Language Semantic Search**: Direct text-to-image semantic search in the main search bar with similarity scoring.
- **Visual Similarity Search**: Find similar compositions and styles from the context menu with threshold tuning and limit controls.
- **WD14 / Danbooru Anime Tagger**: Automated anime and realistic tag extraction with confidence score thresholds and batch tagging.
- **Persistent Embedding Storage**: SQLite schema v7 `file_embeddings` table with fast cosine similarity ranking.

#### 🔮 LoRA Trigger Library & Parameter Extraction (Milestone 9)
- **LoRA Detection**: Extracted `<lora:name:weight>` from prompts and parsed ComfyUI `LoraLoader` / `LoraLoaderModelOnly` graph nodes.
- **LoRA Trigger Manager**: Manage Civitai trigger words, copy triggers on click, and inspect detected LoRAs in the Property Inspector.
- **Batch Civitai Metadata Sync**: Scan LoRA directories, match model hashes with Civitai cache, and fetch trigger words.

#### 🗃️ Multi-Mode Ingestion Pipelines & Burst Stacking (Milestone 10)
- **Multi-Mode Folder Architecture**:
  - *External Link Mode*: Reference in-place with zero-copy, read-only watch.
  - *Managed Vault Mode*: Dedicated app storage with automated copy/move file management.
  - *AIGC Pipeline Mode*: Automated harvest from WebUI/ComfyUI output folders with debounced ingestion and delayed trash cleanup.
- **Automated Burst Stacking**: Automatically groups generations produced with similar prompts within a short time window.
- **Poker Deck Stack Cards**: Stack cards with count badges, inline click expand/collapse, and Hero Cover designation (`Alt+S`).
- **Side-by-Side Compare Mode**: Compare stack members side-by-side with synchronized zoom and panning (`C`).
- **Flat Stack Merge Safety**: Safe transactional merging of stacks with pre-merge confirmation dialog and user warning suppression preferences.
- **Authoritative Hero Selection**: Eliminates duplicate zero-order stack members, ensuring consistent hero representation across loading, collapse, and card interactions.

#### ▦ Virtualized Waterfall Gallery & Selection Polish
- **Virtualized Waterfall Layout**: New masonry waterfall view alongside the standard grid view, supporting varying image aspect ratios with high-performance virtual rendering.
- **Robust Range Selection**: Predictable Shift-click range selection starting on the very first click, respecting anchor items.
- **Gallery Stability**: Maintains gallery mount state during stack operations to prevent layout jumps.
- **Settings Redesign**: Reorganized settings modal with dedicated Display, Stacking, and Parsers workflow sections.

---

## [0.1.3] - 2026-09-06

### macOS Universal Build & Retina Icon Polish
- Built universal macOS binaries supporting both Apple Silicon (ARM64) and Intel (x86_64).
- Added high-resolution 1024x1024 retina icon assets to `.icns` bundle for Mac App Store compatibility.
- Hardened CI release packaging, Gatekeeper notarization, and bundle discovery scripts.

---

## [0.1.2] - 2026-09-01

### Cross-Platform Packaging & Updater Fixes
- Added automated GitHub Releases updater with SemVer comparison and multi-state feedback.
- Standardized cross-platform release package naming convention across Windows (NSIS, portable zip), macOS (DMG), and Linux (AppImage, deb, rpm).
- Improved SQLite database compaction and backup export workflows.

---

## [0.1.1] - 2026-08-31

### Eagle-Style Studio Workspace & Frameless Window Upgrade

Version 0.1.1 delivers a major UI/UX transformation with a professional Eagle-style three-pane studio layout, custom frameless window, integrated desktop menu bar, and GitHub Releases auto-update features:

#### 🎨 Eagle-Style Three-Pane Studio Layout
- **Frameless Window**: Custom window title bar with drag region, native-like minimize, maximize/restore, and close controls.
- **Top Desktop MenuBar**: Integrated `File`, `Edit`, `View`, `Tools`, and `Help` dropdown menus with single-language i18n support.
- **Left Navigation Sidebar**: Redesigned library groups (All Images, Favorites, Sensitive 18+), folder tree with real-time scan state, smart albums, and color-coded tags.
- **Center Gallery Canvas**: Virtual scrolling grid with dynamic column resizing, smooth thumbnail zoom slider (130px–360px), and Grid (⊞) / Table (☰) view switcher.
- **Right Property Inspector**: Dedicated inspector pane with large preview cards, star rating (0–5), favorite toggle, tokenized prompt chips with one-click copy, model specs, and raw workflow JSON tree viewer.
- **Full-Screen Lightbox (Quick Look)**: Immersive modal viewer with mouse-wheel zoom, pan, and keyboard arrow navigation.

#### 🚀 GitHub Releases Auto-Updater
- **Check for Updates**: Direct update check from `Help > Check for Updates...` via GitHub Releases API.
- **Multiple Update States**: Real-time status indication for `Checking`, `Up to date`, `Update available` (with release notes & direct installer downloads), `Development / Ahead of Release`, and `Error`.

#### 🌐 Localization & Pre-Release Polish
- **Auto System Language Detection**: Added `Auto (System)` option in i18n to automatically track OS language.
- **Multilingual Documentation**: English, Simplified Chinese, Traditional Chinese, and Japanese READMEs with quick language switchers.
- **Standardized Release Asset Naming**: Standardized multi-platform release artifacts convention: `<AppName>_<OS>_<Architecture>.<extension>`.
- **UI Platform Badges**: Normalized generator badge labels to `WebUI`, `ComfyUI`, `NovelAI`, `Fooocus`, `InvokeAI`, and `SD`.

---

## [0.1.0] - 2026-08-31

### Complete Clean-Slate Rewrite (Tauri 2 + Rust + Vue 3)

Version 0.1.0 marks the initial release of the complete clean-slate rewrite of Berry AI Studio from the legacy C#/.NET architecture to a modern, high-performance, cross-platform stack powered by Tauri 2, Rust core crates, and Vue 3 + TypeScript.

---

### Features by Milestone

#### Milestone 1: Scaffolding & Foundation
- Modular Rust multi-crate Cargo workspace layout (`berry-domain`, `berry-metadata`, `berry-scan`, `berry-storage`, and `berry-ai-studio`).
- SQLite storage engine with transactional versioning via `PRAGMA user_version` (`migrations.rs`).
- CI/CD build and verification pipelines for Windows, macOS, and Linux.

#### Milestone 2: Scanning & Indexing
- High-performance recursive directory scanner with container detection (`JPG`, `PNG`, `WebP`, `MP4`).
- Incremental indexing skipping unchanged files by `(size, modified_at)` and forced metadata rebuild support.
- Native PNGInfo text chunk extraction and EXIF parsing with `.txt` sidecar fallback.

#### Milestone 3: Browsing & Metadata View
- Responsive virtualized grid view (`VirtualGrid.vue`) rendering thousands of images with 60fps scrolling and memory efficiency.
- Preview & Metadata Inspector dialog (`PreviewPane.vue`) with full-resolution zoom, navigation (`←`/`→`/`Esc`), star ratings (1–10), and one-click prompt copying.
- Multi-criteria sorting by creation date, file name, size, rating, and aesthetics score.

#### Milestone 4: Search Engine & Batch Actions
- Parameterized SQLite search engine (`berry-storage`) with JSON parameter extraction (`prompt`, `negative_prompt`, `model_name`, `model_hash`, `sampler`, `steps`, `cfg_scale`).
- Free-form search query parser (`search_parser.rs`) supporting key-value tokens, quotes, comparison operators, and ranges (`steps:20..40`).
- Visual filter drawer (`FilterDrawer.vue`) with dynamic checkpoint and sampler dropdowns.
- Floating batch actions toolbar (`BatchActionBar.vue`) with multi-selection, batch ratings, and clipboard copying.

#### Milestone 5: Organization & Insights
- Custom Albums (`AlbumModal.vue`) with batch assignment and sidebar collection counts.
- Color-coded taxonomy Tags (`TagModal.vue`) with batch tagging and search filtering (`tag:anime`).
- Favorites and NSFW privacy blur overlays with click-to-reveal.
- Prompt & Metadata Insights (`PromptStatsModal.vue`) analyzing top keyword distributions, average ratings, top models, and samplers.

#### Milestone 6: Performance, Cache & Polish
- Multi-format metadata parsers for **ComfyUI** (node graph JSON), **NovelAI** (Comment JSON), **InvokeAI** (`sd-metadata`), **Fooocus** (parameters text), **EasyDiffusion**, and **Stable Swarm**.
- Checkpoint Model Catalog & Hash Cache (`ModelManagerModal.vue`) supporting AUTOMATIC1111 `cache.json` import and bidirectional hash resolution.
- File-level operations: moving, copying, safe deletion to system Trash / Recycle Bin (`trash` crate), and reveal in system file manager (Finder / Explorer / Files).
- HTML5 Drag-and-Drop from virtual grid directly onto sidebar Folders, Albums, and Tags.
- Database maintenance dashboard (`DatabaseManagerModal.vue`) with real-time metrics, one-click `VACUUM` compaction, and point-in-time backup export/restore (`VACUUM INTO`).
- Global keyboard navigation (`Space`/`Enter` preview, `Esc`, Arrow keys, `Cmd+A`, `1-5` ratings, `F` favorite, `Delete` trash, `?` guide).

#### Milestone 7: Localization & Release
- Reactive i18n localization framework with 7 supported languages:
  - English (`en`)
  - Simplified Chinese (`zh-CN`)
  - Traditional Chinese (`zh-TW`)
  - Japanese (`ja`)
  - German (`de`)
  - French (`fr`)
  - Spanish (`es`)
- Header Language Selector dropdown (`LanguageSelector.vue`) with automatic OS language detection and persistent storage.
- Desktop bundle configuration and installers for macOS (.dmg / .app), Windows (.msi / .exe), and Linux (.deb / .AppImage).
