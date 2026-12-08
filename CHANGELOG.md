# Changelog

All notable changes to the Omera project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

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
