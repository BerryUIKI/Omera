# Browser capture extension plan

Status: design proposal, 2027-01-02. **Not implemented.** This document settles
the next steps for the Omera Capture browser extension and its loopback
endpoint: which correctness gaps to close first, how the extension should
stabilize before it grows capabilities, and how distribution should move from
a manually unpacked zip to a store listing. It builds on the shipped Milestone
22 work ([ROADMAP.md](ROADMAP.md), [API_CONTRACTS.md](API_CONTRACTS.md) §
Capture ingest, `extension/capture/README.md`) and on the deferral recorded in
[OMERA_1.0_SCOPE_AND_RELEASE_PLAN.md](OMERA_1.0_SCOPE_AND_RELEASE_PLAN.md) §3.2
("Batch web capture, full-page and area screenshots — after the extension
stabilizes").

Related: #463 (extension), #462 (endpoint), Milestone 22 in
[ROADMAP.md](ROADMAP.md), Milestone 25 (desktop multi-library switching).

## 1. What exists today (2027-01-02)

| Area | State |
| --- | --- |
| Extension | `extension/capture/`, Manifest V3, version 0.9.0, fixed manifest `key` (id `kekmmdmdemecpbnmelolcnmcfmkpeilk`). Right-click an image → **Save image to Omera** submenu (Inbox + managed vaults), page toast, duplicate notice. |
| Permissions | `contextMenus`, `storage`, `activeTab`, `scripting`, `notifications`; `host_permissions` is exactly `http://127.0.0.1/*`. No `<all_urls>`, no `tabs`, no persistent content script. `scripts/package-extension.mjs` refuses to package anything wider and `tests/extension-package.test.mjs` asserts it. |
| Capture paths | 1. `POST /v1/capture/url` — the endpoint fetches the image (SSRF-guarded). 2. Fallback when the host blocks direct fetch: the page fetches the bytes (`fetchThroughPage`) and posts multipart to `/v1/capture`. |
| Endpoint | `src-tauri/src/capture_server/` — `axum` on `127.0.0.1`, off by default, started by `apply_capture_settings`; routes `/v1/health`, `/v1/capture`, `/v1/capture/url`, `/v1/folders`; pairing tokens in the OS credential store, `capture_pairings` table per library; 64 MiB cap; content-type vs magic-byte agreement; CORS for `chrome-extension://` origins only; `X-Omera-Version` handshake (`MIN_EXTENSION_VERSION = "0.9.0"`). |
| Provenance | `files.source_url` (schema v20) and `files.source_title`, `captured_at`, `capture_channel` (schema v21); DTO fields in `src/types.ts`. |
| Packaging | `scripts/package-extension.mjs` builds `omera-capture.zip`, a versioned copy and SHA-256 sums; the release workflow uploads them in its own step. Not on Chrome Web Store or Edge Add-ons. |
| Tests | `tests/extension-package.test.mjs` (manifest invariants, version parity with `policy.rs`). No unit tests for `background.js` or `popup.js` logic; the manual matrix in [VALIDATION_STATUS.md](VALIDATION_STATUS.md) is still open. |

## 2. Verified gaps

These were read from the current tree, not assumed. Each is small; together
they are what "stabilize before expanding" means.

### 2.1 Provenance is stored two different ways and never shown

- The upload path stores the **page** URL: `background.js` sends
  `X-Omera-Source-Url: tab.url`, and `Provenance::from_headers` writes it to
  `files.source_url`.
- The URL path stores the **image** URL: `capture_url_inner` passes
  `source_url: Some(payload.url)` (`src-tauri/src/capture_server/mod.rs`), so
  `source_url` means the page on one path and the asset on the other. The page
  URL from the header is dropped.
- `capture_channel` is written as `"extension"` for both endpoint paths
  (`store()` hardcodes `IngestChannel::Extension`). `IngestChannel::Url`
  (`"url"`) is defined and parsed but never produced. Eagle import writes
  `"import"`; paste and drop write their own ids.
- No frontend component renders `source_url`, `source_title`, `captured_at` or
  `capture_channel`; they exist only in `src/types.ts`. The 1.0 scope named
  "two-way provenance" (Inspector shows where an image came from) as a
  connective piece, and the Inspector does not show it yet.

### 2.2 The listener does not survive an app restart

`CaptureServer::start` is called only from `apply_capture_settings`
(`src-tauri/src/capture_ingest.rs`), and that command is invoked only when
Settings saves or retries (`src/components/SettingsModal.vue`). The app setup
leaves `capture_server: Mutex::new(None)` (`src-tauri/src/lib.rs`). With
`capture_enabled: true` saved, restarting the app leaves nothing listening
until Settings → Capture is saved again. This also breaks capture after
`switch_library`, which restarts the app.

### 2.3 Pairings and menu destinations are per library, the extension assumes one library

- `capture_pairings` lives in the active library's database, and the in-memory
  `PairingStore` is loaded from it at startup. After a library switch the
  extension's stored token is unknown to the new library (`401
  invalid_token`) until the user creates a pairing there and pastes it again.
- The context menu is built from a cached folder list. It is rebuilt on
  install, browser start and popup **Save**, not on popup open: the popup's
  `loadDestinations()` refreshes the cache but never messages
  `omera-menus`. After a library switch the cached folder ids can point at a
  different folder or a missing one (`422 bad_destination`).
- `/v1/health` carries no library identity, so neither the popup nor the toast
  can say which library the extension is paired with.

### 2.4 The capture is not refreshed until the coherence monitor notices

The loopback server writes through its own connection; clipboard and drop
captures emit `library-files-changed` directly, but endpoint captures rely on
the desktop `PRAGMA data_version` monitor (~3 s cadence). The 1.0 success
criterion says "lands in the library within two seconds". Either the server
should emit the same event or the bound should be documented as ~3 s.

### 2.5 Formats the extension offers but the pipeline rejects

- **GIF.** `fileNameFor` maps `image/gif`, but `detect_container` has no GIF
  signature and `Container` has no variant, so a right-clicked GIF is rejected
  with `unsupported_content` (415). The image crate is built without the `gif`
  feature in `omera-scan`, and the scanner's `MEDIA_EXTENSIONS` omits `gif`.
  (The import dialog's file filter lists `gif` anyway, which is a separate
  inconsistency.)
- **Video.** The endpoint accepts `video/mp4` and `video/webm` (magic-byte
  agreement in `policy.rs`), but the context menu is registered only for
  `contexts: ['image']`, so it never appears on a `<video>` element. Ingest
  corrects the extension from the sniffed container, so the stored name is
  fine; the entry point simply does not exist.

### 2.6 Distribution and qualification debt

- Install is "Developer mode → Load unpacked"; updates are manual
  (re-download, re-extract, Reload). The fixed `key` already makes a later
  store listing keep the same id.
- The manual acceptance matrix (Chrome and Edge, hotlink-protected image,
  `srcset` selection, duplicate, revoked token, 70 MiB file, app closed
  mid-save) is not recorded; the security review of the endpoint and
  extension is an open checklist item in Milestone 22.
- The extension UI is English-only hardcoded strings; the app ships seven
  locales.

## 3. Constraints (do not weaken)

1. **One network destination: `127.0.0.1`.** No `host_permissions` beyond
   `http://127.0.0.1/*`; no `<all_urls>`; no remote service; no telemetry.
2. **No persistent content script.** Page-side work is injected on demand
   under `activeTab` after an explicit user gesture, as today.
3. **The pairing token stays the authentication.** It lives in the OS
   credential store; SQLite holds only a reference; revocation is immediate.
4. **Capture writes only into managed vaults** (never linked folders), with
   the 64 MiB cap, type sniffing and the SSRF guard unchanged.
5. **`scripts/package-extension.mjs` and `tests/extension-package.test.mjs`
   enforce the manifest.** Any new permission is a deliberate change to the
   allow-list, the privacy disclosure (maintained in `BerryUIKI/Omera-Website`
   now that the site moved) and this document — in the same change.
6. **Version handshake stays honest.** `manifest.version` and
   `MIN_EXTENSION_VERSION` move together; the test fails if they drift.

## 4. Phased plan

### Phase 0 — Correctness fixes (no new permissions, no new capability)

Goal: what is advertised works reliably and provenance means one thing.

1. **Listener lifecycle.** Start the endpoint at app launch when
   `capture_enabled` is true (same code path as `apply_capture_settings`), so
   a restart or a library switch does not silently stop capture. Keep the
   "off by default, no socket when off" guarantee.
2. **One provenance model.** Define `source_url` as the page URL on both
   paths (header wins; fall back to the image URL only when no page is known),
   store the fetched image URL separately if it is worth keeping (for example
   in capture metadata rather than `source_url`), and record the real channel:
   `extension` for uploads, `url` for endpoint-fetched captures. Update the
   contract tests in `capture_server/mod.rs` accordingly.
3. **Surface provenance in the Inspector.** Show source page (clickable via
   `open_external_url`), page title, captured time and channel for captured
   items; localized in all seven locales.
4. **Refresh latency.** Have the capture server emit `library-files-changed`
   (pass an emitter through `CaptureContext`) so an endpoint capture appears
   without waiting for the 3 s coherence pass, matching the two-second
   criterion.
5. **Library-aware extension.**
   - Add an authenticated endpoint (for example `GET /v1/library`) returning
     the active library's id and name; keep `/v1/health` library-free.
   - The popup shows the paired library; on a library mismatch it says so and
     offers to clear the cached destination list.
   - Rebuild the context menu whenever the popup refreshes the folder list,
     not only on Save.
   - Decide the pairing model: **keep pairings per library** (a token for the
     personal library cannot write into the team library) and treat `401` as
     "re-pair for this library", with the toast saying which library is
     active. The alternative — an install-wide pairing — is simpler but
     widens what one token can write to; it needs an explicit decision.
6. **Honest formats.** Either add GIF end to end (signature detection,
   `Container::Gif`, scanner extensions, `image` crate `gif` feature,
   thumbnail decode, CLI/export matches) or reject it in the extension with a
   clear message and stop mapping `image/gif` in `fileNameFor`. Add
   `contexts: ['image', 'video']` so the menu appears on `<video>` elements
   the endpoint already accepts.
7. **Tests.** Move the pure logic of `background.js` (destination mapping,
   version comparison, filename choice, URL resolution policy) into a module
   Node tests can import, and add `tests/` coverage beside the packaging test.

### Phase 1 — Stabilize and qualify

Goal: the recorded evidence Milestone 22 is still missing, and an extension a
non-technical user can keep updated.

1. Run and record the manual matrix in [VALIDATION_STATUS.md](VALIDATION_STATUS.md)
   (Chrome and Edge; hotlink-protected image; `srcset` selection; duplicate
   reuse and "save another copy"; revoked token; 70 MiB file; app closed
   mid-save; app restarted with capture enabled; library switched).
2. Complete the security review of the endpoint and extension (open item in
   Milestone 22): CORS origin handling, token storage, URL guard, extension
   permission set, zip integrity.
3. Extension localization: `_locales` + `chrome.i18n` for the seven shipped
   locales; manifest `name`/`description` via `__MSG_*__`.
4. Chrome Web Store and Edge Add-ons listings, with the store's auto-update
   replacing the manual re-download path. The fixed manifest `key` keeps the
   unpacked and zipped builds on a stable id; a store listing under that same
   id needs the private half of the key, which is not in this repository (see
   `extension/capture/README.md`). A store-assigned id is acceptable if pairing
   is done once more. The privacy disclosure stays consistent with the website
   repository.

### Phase 2 — Capability expansion (only after Phase 0–1)

These are the items deferred by the 1.0 scope as "after the extension
stabilizes". Each is gated on a permission or gesture decision recorded in
this document before code lands.

1. **Batch capture from a page.** On an explicit user gesture (page context
   menu or toolbar click under `activeTab`), collect the page's `http(s)`
   image URLs (skip `data:`/`blob:` in the first version), show a picker,
   and send the selected ones through the existing endpoint; the endpoint's
   content-hash dedupe reports what was already present. No new host
   permission: URLs are resolved in the page, and the endpoint or page fetch
   retrieves the bytes as today.
2. **Visible-area screenshot.** `chrome.tabs.captureVisibleTab` under
   `activeTab` after a gesture (page context menu or a keyboard command);
   post the PNG to `/v1/capture`. New manifest surface: a `commands` entry
   and, if used, the `activeTab` grant path for the command — recorded in
   the permission allow-list and privacy disclosure.
3. **Area selection screenshot.** An injected overlay for the drag
   rectangle, then `captureVisibleTab` and a crop in the extension worker.
   More UI code in the page; same permission envelope as (2).
4. **Full-page screenshot** — **not planned for the first pass.** It needs
   scroll-and-stitch (fragile on fixed headers and lazy content) or the
   `debugger` permission (too broad for this extension's threat model).
   Revisit only if visible-area and area capture prove insufficient.
5. **Keyboard shortcut** for "save image under cursor" / screenshot, via the
   `commands` manifest key, shown in the popup.

### Phase 3 — Distribution maturity

- Store listings are the primary install path; the zip is kept for offline
  and development use.
- Signed release notes for extension changes in seven languages alongside
  the app release notes.
- Optional: a Firefox build (`browser_specific_settings`) only if demand is
  shown; Safari stays out of scope (separate Xcode project, separate review).

## 5. Explicit non-goals

- `<all_urls>`, persistent content scripts, or site adapters that scrape
  specific galleries. Site adapters are an open-ended tail and were deferred
  by the 1.0 scope.
- Any remote destination, cloud relay, account, or telemetry. The extension
  talks to `127.0.0.1` and nothing else.
- Writing into linked folders or bypassing the managed-vault rule.
- Automatic background capture without a user gesture.
- A second store of library data in the extension (favorites, history);
  the library stays in SQLite.

## 6. Acceptance criteria

- With `capture_enabled: true`, capture works immediately after an app
  restart and after a library switch without re-saving Settings.
- Every captured item has one consistent meaning for `source_url` (the page),
  a real `capture_channel`, and the Inspector shows the source page, time and
  channel in every locale.
- A capture appears in an open gallery within two seconds.
- The popup names the active library; a library mismatch is explained and the
  destination menu never offers another library's folders.
- Right-clicking a GIF either works end to end or is refused with a message
  that says why; the menu appears on videos.
- The manual matrix and the security review are recorded in
  [VALIDATION_STATUS.md](VALIDATION_STATUS.md) and Milestone 22 respectively.
- Any Phase 2 capability lands with its permission change recorded here, in
  `scripts/package-extension.mjs`, and in the privacy disclosure.

## 7. Open decisions

1. **Pairing scope across libraries** — per library (recommended; one token
   writes to one library) versus install-wide.
2. **GIF** — support end to end (schema/container/decoder work) or refuse it
   explicitly in the extension (recommended first, given the pipeline cost).
3. **Store submission timing** — after Phase 0 fixes and the recorded matrix,
   or alongside them.
