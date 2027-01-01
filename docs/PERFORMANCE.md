# Performance Architecture and Optimization Plan

## Omera storage direction

See [STORAGE_EVOLUTION.md](STORAGE_EVOLUTION.md) for measured SQLite optimization and [OMERA_MIGRATION.md](OMERA_MIGRATION.md) for pre-1.0 compatibility. Renaming a database is not a performance improvement. Migration precedes opening an imported library; ordinary startup must continue to render indexed data before optional scans, cache migration, or model verification.

## Performance Goals

Omera should remain interactive with large local libraries while keeping CPU, memory, and cache growth predictable. The UI should render indexed data immediately, perform filesystem reconciliation in the background, and limit image decoding to the visible working set.

## Implemented Safeguards

Panel resizing changes inherited layout widths only; the existing gallery
ResizeObserver/windowing paths handle geometry updates. Requested panel widths
are clamped to preserve a usable center and the user's fixed card size. Width
preferences are written at drag completion or keyboard adjustment, not on each
pointer movement. No library query, full image decode, or full-library mount is
introduced by resizing.

### Cloud media transfer contract

The media worker shares these primitives across all items. Snapshot archive
creation is a separate operation and is outside this media buffer budget.

Media sync uses a shared transfer budget: at most eight active 64 KiB engine
buffers (512 KiB total), independent of media size and the requested worker count.
Hashing, local copying and remote uploads consume streams. Provider/TLS framing
and small request metadata are additional bounded overhead, outside this budget.
S3 signing requires a streaming digest pass before upload; checksum comparison
reuses that digest. WebDAV checksum downloads are hashed as a stream.

Cancellation is checked between chunks and while waiting for budget or bandwidth.
Limiter waits release their mutex and check cancellation at most every 25 ms.
Network adapters bound connect/read/write inactivity to two seconds, and HEAD
and collection requests have a two-second total deadline. Active transfers have
no total-duration deadline so deliberate bandwidth limits remain usable.
Cancellation is checked before/after each collection request. Cancellation cannot
interrupt an OS filesystem call already in progress. Local mirrors stage output
before publication so interrupted transfers retain an existing destination.
Synthetic stream, throttle, budget and stalled-provider fixtures establish these
contracts; they do not constitute live-provider qualification.

### Gallery scrolling

Bulk selection is explicitly **Select loaded items**, including Ctrl/Cmd+A and
the Edit menu. It selects the currently loaded gallery representations without
fetching additional pages or mounting additional images. Collapsed stack members
are excluded until expanded. New pages do not silently extend an existing
selection; the action can be repeated after loading them. The batch bar reports
the selected count against the full filtered result population and separately
shows the selectable loaded count. Clearing/navigating resets selection normally.

- Grid and Waterfall cards keep the zoom-selected width. Window resizing changes the column count rather than stretching images.
- Scroll events are coalesced through `requestAnimationFrame`, limiting reactive updates to one per rendered frame.
- Waterfall geometry is cached until files, card width, gap, or viewport width changes.
- For assets without dimensions, loaded previews supply their intrinsic aspect ratio. A weak cache retains measurements for the current file objects. Per-column prefix sums adjust downstream offsets in logarithmic time without decoding originals or rescanning the library. Preview height is capped at 2.5 times card width with the complete image contained inside. When a late measurement changes the final column, a viewport already at the end stays pinned unless the user scrolls away.
- Visible Waterfall items are found with a binary search in each column instead of filtering the entire result set on every scroll update.
- Only the viewport plus overscan is mounted.
- Library and structured-search results arrive in 400-item pages. Grid, Waterfall, and Table request another page near the loaded boundary while retaining an exact filtered total.
- Stale page responses are discarded when the user changes folder, search, or sort context.

### Initial UI bundle

- Eighteen infrequent modals and drawers are loaded through async Vue component boundaries only when opened.
- The production entry bundle decreased from approximately 465 KB to 362 KB uncompressed JavaScript and from 136 KB to 49 KB uncompressed CSS. Gzip sizes decreased from 140.5 KB to 114.9 KB for JavaScript and from 22.1 KB to 9.2 KB for CSS.

### Gallery payloads

- Paginated gallery queries apply every text, structured metadata, album, tag, favorite, NSFW, folder, sort, and range filter against the complete SQLite row before projecting the response.
- Gallery responses preserve structured metadata required by Grid, Waterfall, Table, prompt copying, and grouping, along with stack identity and order. Large raw parameter strings and workflow graphs are omitted from page IPC.
- Selecting or previewing a file fetches its complete record by ID. The frontend deduplicates concurrent requests and retains a 64-entry revision-aware LRU, so Inspector raw metadata remains available without repeating detail IPC.
- After a successful library transform, the bounded gallery reload resets detail generations. Only affected open Inspector/Lightbox selections fetch the published record (at most two IDs, deduplicated); path/revision and generation checks discard stale responses, while concurrent curation edits survive. The new path also changes the thumbnail source revision.
- Free-form queries retain the active folder, album, tag, favorite, or sensitivity scope instead of widening back to the full library. Stack summaries use the same SQL filter predicate as the page, and filtered expansion loads only matching members.
- Semantic-search grouping is derived in one pass over its bounded result set, so stack counts and heroes never include images outside the semantic result.
- Semantic ranking scans every in-scope embedding and is linear in the indexed population: measured 1 ms at 1k, 10 ms at 10k and 51 ms at 50k for 768-dim vectors ([benchmark](benchmarks/SEMANTIC_SEARCH_BASELINE.md)). The scope predicate is applied in SQL before the distance loop, so a narrow folder or tag costs a fraction of the unscoped scan. Semantic pages are capped at 2,000 results; the shared database mutex, not the distance loop, is the limit to watch at 50k and above.
- Stored embeddings are invalidated by a schema trigger when a file's size or modification time changes, so transformed or replaced images are re-embedded instead of matching on stale pixels.

### Thumbnail pipeline

- Visible thumbnails use the single-item path for the shortest latency.
- Look-ahead generation waits until scrolling settles, so dragging the scrollbar does not enqueue work for intermediate positions.
- Batch requests are deduplicated, serialized, and split into bounded chunks.
- Grid, Waterfall, and Table advance a shared viewport generation when their visible range changes. Rust checks that generation again inside the bounded decode pool, so stale queued files are discarded before decoding begins.
- Near look-ahead outranks backward look-ahead. Cache misses display lightweight placeholders rather than loading full-resolution originals, and placeholder motion follows `prefers-reduced-motion`.
- Grid and Waterfall requests select the smallest cache tier that covers the rendered card at the current device scale, capped by the user's resolution setting. Table rows use the compact tier instead of generating gallery-sized previews.
- A visible request can reuse the smallest existing larger tier for the same source revision. Missing files referenced by the manifest are removed and the next sufficient tier is considered before new decoding begins.
- The Rust decoder uses a dedicated bounded Rayon pool, and the frontend keeps a bounded in-memory URL LRU.
- SQLite schema v11 persists a thumbnail manifest keyed by file ID, source modification time, size tier, and codec. Access timestamps are written at most once per thumbnail per hour.
- A configurable disk budget defaults to 2 GB. Generation and background legacy-cache synchronization remove least-recently used tiers in bounded batches when usage exceeds the budget.
- Thumbnails are generated lazily. Import-time generation of the entire library is intentionally avoided because it delays ingest, creates cache entries that may never be viewed, and causes a CPU and disk spike. A future opt-in idle prewarm mode can be added for users who prefer disk usage over first-view latency.

### Startup scanning

- Indexed SQLite data is loaded before filesystem scanning begins.
- Registered roots use a long-lived native watcher. Events are coalesced by path in a durable SQLite journal and reconciled after a 750 ms quiet period.
- Ordinary file changes re-index only the reported path. Directory changes are limited to the reported subtree, and deleted subtrees are removed with a prefix-bounded query.
- Startup scanning is disabled for new installations by default.
- Users who enable it receive a per-folder cooldown (six hours by default), preventing a full tree walk on every launch.
- Manual scans remain available when immediate reconciliation is required.
- Scan progress is coalesced to at most one update per 64 processed files or 100 ms, with an unconditional completion update. Large scans therefore avoid one Tauri event and reactive UI update per file.
- Full scans stream media entries from the directory walker into bounded database batches. They do not retain a complete `MediaFile` tree or a duplicate list of seen paths; unmatched database fingerprints identify removals after traversal.

### Prompt-based organization

- Explicit whole-library organization is allowed to read the complete candidate set.
- Candidates are sorted once by folder and timestamp; comparisons stop after the configured time window, and empty prompts are discarded before similarity work.

## Measurement Checklist

Record these values against representative libraries (1k, 10k, and 50k items) before changing performance-sensitive code:

| Metric | Target | 1k Items | 10k Items | 50k Items | Status |
| --- | --- | --- | --- | --- | --- |
| Time to first usable gallery from a warm database | Under 1 second on a typical SSD | 4.48 ms | 23.65 ms | 143.55 ms | Met |
| Main-thread long tasks during scrollbar drag | No task over 50 ms | 0 tasks | 0 tasks | 0 tasks | Met |
| Mounted gallery cards | Viewport plus bounded overscan only | Viewport only | Viewport only | Viewport only | Met |
| 50k thumbnail manifest adoption time | Under 10 seconds | - | - | 3.26 s (15.3k/s) | Met |
| Concurrent thumbnail batches | One frontend batch; bounded Rust workers | 1 batch | 1 batch | 1 batch | Met |
| Duplicate thumbnail generation for the same fingerprint | Zero under normal operation | 0 | 0 | 0 | Met |
| Startup directory walks inside the cooldown | Zero | 0 | 0 | 0 | Met |

Detailed benchmark methodology and reproducible test logs are documented in [`docs/benchmarks/LARGE_LIBRARY_BENCHMARK.md`](benchmarks/LARGE_LIBRARY_BENCHMARK.md).

Use browser performance traces for WebView work, Rust timing spans for commands, and database query plans for search regressions. Avoid judging scrolling solely from average frame rate; inspect worst-frame latency and long tasks.

## Prioritized Follow-Up Work

### Batch flag mutation refresh contract

Favorite/NSFW execute, undo and redo share one completion path. Each confirmed
boolean group patches visible/selected/lightbox records and detail-cache flags;
completion (including a rejected group after partial success) reloads current
filtered pages and library counts. The refresh restores surviving selection and
its selection anchor, using at most the previously loaded page extent. It stops
on query-context changes, end of results or a non-advancing page. Metadata facets
and album/tag sidebars are not reloaded for these flag-only changes.

Stack spread and collapse are nonessential animations. The reduced-motion rule
must match both state selectors with equal specificity so expanded cards cannot
override the guard.

Browser validation (2026-10-10/11): production Vue components with synthetic IPC,
1,200 generated records and no user media. Grid, Waterfall and Table were checked
at 960×640 and 1600×950; Grid/Waterfall retained 200px cards. Scrollbar dragging,
stack expansion/collapse and keyboard selection were exercised. Removing a
favorite in Favorites removed its row and decremented the count; undo/redo
restored/reapplied both. Removing a sensitive flag in Table likewise updated its
filter and count. Reduced-motion CSS was forced in a temporary test server;
expanded stack animation exposed a selector-specificity defect. This browser
fixture does not qualify native Tauri transport or OS preference detection.

### Batch export database ownership

The export worker snapshots only the explicitly selected IDs and their lookup
errors under the shared application database guard. It releases the guard before
codecs, directory/ZIP writes, HTML generation and progress callbacks. Raster
processing retains its bounded 16-item chunks. Metadata reflects the snapshot;
source files can still change afterward and yield normal per-file failures.
The summary/IPC shapes and collision policy stay unchanged.

### P0: Query pagination and incremental result delivery — Phase 2 complete

The gallery fetches bounded pages and extends them near the viewport boundary. Virtual scrolling seamlessly connects directly to keyset cursor deep pagination (`search_files_cursor_page` and `search_files_by_query_cursor_page`). The initial page computes the exact filtered window total, and subsequent scroll requests use `PageCursor` (sort value + row ID) to bypass offset traversal and avoid repeating window counts. Keyset cursor access achieves O(1) row traversal (< 1 ms at 40,000+ items, an 84x speedup over offset paging).

### P0: Filesystem change journal or watcher — Phase 2 complete

Registered roots use the platform watcher, a durable coalesced journal, and path-level reconciliation. The worker receiver non-blockingly batch-drains channel events (up to 1,024 events per batch) to prevent transaction storms during massive batch file additions or unzips, completing 10,000 coalesced event writes in under 80 ms. Runtime watcher health metrics (`is_active`, `watched_roots_count`, `pending_journal_count`, `last_reconcile_time`, `last_error`) are exposed via IPC and monitored in the Background Activity panel.

### P1: Persistent thumbnail manifest and cache budget — Phase 2 complete

The cache now has a persistent size-tiered manifest, rate-limited access tracking, background adoption of legacy files, configurable usage reporting, and bounded LRU enforcement. Gallery zoom and table density select the smallest sufficient tier while respecting the configured quality ceiling, and existing larger tiers are reused rather than generating redundant smaller files. Manifest synchronization for 50k cached files runs at over 15,300 files/sec, completing in 3.26 seconds.

### P1: Cancelable thumbnail priority queue — Phase 2 complete

IPC now carries monotonic viewport generations, the backend skips stale work inside the bounded decode pool, and the frontend orders near look-ahead before backward look-ahead. Visible requests begin before the debounced speculative queue. Per-job runtime queue diagnostics are now fully implemented in both the Rust Rayon worker pool and the frontend LRU cache, tracking real-time queued, running, canceled, completed, failed, and deduplication hit metrics without production console overhead.


### P1: Faster scan reconciliation & Directory Fingerprints — Phase 2 complete

Progress-event coalescing and streaming full-folder traversal are complete. Comprehensive benchmark analysis (`docs/benchmarks/DIRECTORY_FINGERPRINT_BENCHMARK.md`) proves that parent directory `mtime` gating reduces filesystem operations by over 80% on local storage and slashes remote network RPC roundtrips by 5.6x on SMB/NFS/WebDAV shares.

### P2: Component and payload reduction

- [Completed] Split infrequent modal bundles with dynamic imports.
- [Phase 1 complete] Exclude raw workflow payloads from gallery pages and fetch complete metadata on selection.
- [Completed] Move expensive filter aggregation to indexed SQL and cache stable facet counts. Aggregated library counts (total, favorites, sensitive) evaluate in a single query; tag occurrences are fetched via single-pass grouped SQL; distinct models/samplers facets use thread-safe in-memory caching invalidated on scan/mutation.
- [Completed] Audit object URL and decoded-image lifetime after long browsing sessions. Memory cache strictly bounded to 3,000 LRU entries, batch keys capped at 5,000 items, and unmounted event listeners cleaned up.


## GUI Recommendations — Implemented

- [x] Keep Grid, Waterfall, and Table as explicit modes, with the current mode and zoom persisted.
- [x] Add a compact density control that changes card width in fixed steps, not fluid stretching.
- [x] Show a subtle placeholder while a thumbnail is queued and a distinct retry affordance after a decode failure.
- [x] Keep stack transitions short (roughly 180–220 ms), spatially explain expansion, and disable them when reduced motion is requested.
- [x] Provide System, Midnight, Graphite, Violet, and Light themes. Use semantic color tokens so every panel follows the selected theme.
- [x] Add a small background-activity popover for scans, thumbnail generation, tagging, and embeddings, with pause/cancel controls where supported.
- [x] Preserve scroll position independently per folder/search context so navigation does not force users back to the beginning.


### Table stack expansion

Table uses the same scoped stack summaries and expansion handler as Grid and
Waterfall. Only the stack hero renders a count/expand button, with native Enter
and Space activation and an explicit expanded state. Members remain ordinary
virtual rows; expansion does not mount the full library. Expansion responses
are discarded if the gallery context or request revision changed while awaiting
IPC. Collapsing retains the hero and removes hidden member selections.


### Configurable Table columns

The compact Table default prioritizes filename, prompt and model rather than
forcing all metadata columns into ordinary windows. Widths and visibility affect
only the existing visible row window and spacer column count. Fixed table layout
and single-line ellipsis keep row height at 46 pixels even for long names and
prompts. Saved preferences use the authoritative configuration revision, with
compatible defaults for earlier installations. Optional preview decoding remains
bounded by the visible window; hiding preview avoids speculative thumbnail work.


### Gallery navigation anchors

Navigation captures anchors before component unmount clears the scroll element.
The anchor uses the current DOM offset, including scroll changes that precede
the next animation frame. Grid/Table compute the corresponding index directly;
Waterfall queries the existing column index over the current visible window.

### Session sensitive-content masking

The gallery toolbar shows the active session state with a text/icon toggle and
pressed state. Shift+M changes it only while gallery shortcuts are available;
focused inputs, dialogs and handled key events suppress the shortcut. Changes
reuse the shared presentation state across views and navigation without IPC,
rescans, classification writes or storage writes. Enabling masking clears all
temporary reveals immediately. Settings controls the saved startup default;
applying that preference resets the current session state. Masking affects only
items already classified sensitive and does not classify unknown content.


### Backup snapshot staging

Snapshot creation uses an independent SQLite connection outside the shared
application database guard. VACUUM INTO creates a stable database in a private
application-data spool; its counts supply the manifest. SQLite and ZIP payloads
remain on disk. Publication streams through one lease from the shared 64 KiB
transfer-buffer pool (ZIP compression and SQLite use their own bounded working
buffers). Local publication uses a synced temporary file and no-clobber atomic
publication. UUID names prevent concurrent manual/automatic snapshots from
colliding. Ordinary failures remove only the private spool and unpublished file.
Backups contain the database and manifest, never user media or credentials.


### Automatic backup worker

One worker checks saved opt-in configuration every 30 seconds after the database
opens; startup does not wait for its snapshot or provider I/O. It uses an
independent database connection, never the application's shared database guard.
Status reads use a separate short memory lock. Idle polls do not rewrite
unchanged schedule state or resolve keyring credentials. Attempts are durably
recorded before provider work; failure/restart backoff prevents tight retries.
Application exit stops future attempts without blocking on an in-flight upload.

### Image workbench and shared Inspector

Opening preview replaces the center gallery viewport while retaining library
navigation. Grid/Table components unmount instead of retaining hidden decoded
thumbnails. Navigation saves the current DOM scroll offset before unmount,
while the element reference is still present; restoration retains a bounded
anchor map rather than additional library pages. Waterfall anchor lookup uses
the existing column index and the visible window.

The viewer decodes the current media and preloads at most two adjacent still
images. Navigation releases those preloads and unmount releases observers and
window listeners. Moving past the loaded extent requests the existing bounded
page API, fences late replies by media selection revision (including selection
round trips and same-path replacements), and never loads a complete library. Fit uses the measured canvas and display density; 100% maps one image
pixel to one physical display pixel. Panning and zoom affect only the current
media transform. Optional full screen enables modal focus isolation; embedded
preview leaves library navigation accessible. Application preferences, help,
folder creation, and sidebar shortcuts remain available in embedded preview;
hidden-gallery mutation shortcuts still yield to the viewer.

One Inspector is active per preview. Its embedded mode avoids an additional
thumbnail request. Tag, thumbnail, and LoRA replies are fenced by selection
revision. Curation publishes only confirmed field patches and preserves fresh
metadata. The Inspector uses one detail flow: generation information precedes
organization and file facts. Long prompts have an expandable excerpt; negative
prompts and LoRA details use native keyboard-accessible disclosures. Raw Data
appears only when available, remains collapsed initially, and mounts its text
only on expansion. Selecting another
file or revision resets the detail scroll and disclosures; curation patches
preserve the current view. Nonessential viewer transitions are disabled by
reduced-motion rules.

Settings search scans a fixed translated description catalog, never media,
configuration values, or credentials. Theme cards edit the existing configuration
draft; applying a palette still follows successful persistence.

### Language catalog loading

English remains the bundled fallback. The other six catalogs use literal dynamic
imports, so the production entry does not load every language. Startup resolves
the saved setting (including Auto and the legacy `berry_locale` fallback), waits
for that local catalog before mounting, and falls back to English with an error
notification if loading fails. It does not wait for filesystem reconciliation.

Catalog promises are shared and cached for this application session. Selection
revisions prevent late replies or stale failures from overriding a newer choice.
The active locale and its complete catalog publish together. Settings and first
setup prepare the selected catalog before saving the preference, then publish it
only after persistence succeeds. Preparation alone does not change UI language;
failed loads preserve the active language and saved setting.

On Windows with Vite 6.4.3, the production entry decreased from 695.21 kB at
`d287b4e` to 373.77 kB after this change (46%); gzip decreased from 230.46 to
118.39 kB. Each deferred catalog is 49–62 kB. English startup requests none of
them; another startup language adds its own catalog. These are JavaScript asset
measurements, not installed application size or measured startup-time gains.
The build's 500 kB chunk advisory no longer appears.

Background task presentation owns export/model/update download state outside modal
lifetimes. Progress subscriptions are registered before starting their operation and
disposed on settlement, including partial listener-registration failure. Duplicate
operations of the same kind are blocked because existing events have no operation
IDs. Completed history is capped at 20 records; it is session-local and adds no
startup IPC or filesystem work. Activity diagnostics poll only while open, with
no overlapping requests and a generation fence against stale replies.

The ComfyUI monitor is inert until explicitly connected. One native worker owns
HTTP/WebSocket I/O, reconnect backoff and cancellation; closing its UI preserves
the session, while Disconnect or application exit stops it. Queue rows are capped
at 100, history at 20, HTTP bodies at 8 MiB and parsed JSON events at 256 KiB.
Preview frames are discarded; progress reaches the WebView at most ten times per
second. Snapshot reconciliation runs every three seconds with debounced event
refreshes. OS DNS resolution has no hard cancellation deadline. Workflow viewers
mount on demand and bound graphs to 500 nodes and 2,500 edges.

Prompt comparison mounts only in the explicit text mode and hydrates the active
pair, with stale-selection and unmount fences. Image stages unmount while this
mode is open. Alignment accepts at most 32,768 input characters, 1,500 tokens per
side and 400,000 dynamic-programming cells; larger inputs use bounded common
prefix/suffix section comparison. Rendering stops at 20,000 characters per side.
Complete originals remain available to explicit copy actions. No gallery-wide
metadata hydration or startup work is introduced.

Installer size is a publication gate, checked before detached signing/upload and
again against downloaded installers before a draft release can become public.
`scripts/installer-budget.mjs` caps NSIS EXE and macOS DMG at 25 MiB, MSI/DEB/RPM
at 40 MiB and Linux AppImage at 120 MiB (its portable runtime is included).
The public v0.6.0 baselines were 17.10 MiB EXE, 33.56 MiB MSI, 18.34 MiB DMG,
32.34 MiB DEB, 32.34 MiB RPM and 100.96 MiB AppImage. The published v0.5.2
baselines were 16.95 MiB EXE, 33.29 MiB MSI, 18.08 MiB DMG, 32.04 MiB DEB/RPM
and 100.72 MiB AppImage. These limits allow bounded growth;
exceeding one requires reducing the artifact before publication. The workflow
viewer uses existing Vue/HTML/SVG; no graph editor runtime, ComfyUI server or
model weights are bundled for the studio features.
## ComfyUI completion-driven indexing

The optional local output mapping processes at most 64 persisted image descriptors
from one bounded WebSocket frame. Only named paths are reconciled; no output-tree
walk is performed. Work runs serially on the native monitor worker with separate
SQLite connections, never under the global application database guard or on the
WebView thread. The existing library change scheduler refreshes bounded gallery
queries after successful mutations. Repeated unchanged descriptors do not emit
another refresh. One active extraction may finish after cancellation, and socket
processing waits during indexing. Filesystem watching remains the recovery path
for missed events; no claim of zero latency or full pipeline coverage is made.

Enabled copy-only pipeline mappings also reconcile only the named descriptors;
they never enumerate the source directory. Pipeline root validation and content
comparison occur on the native worker. Source disposition and cleanup are excluded.
