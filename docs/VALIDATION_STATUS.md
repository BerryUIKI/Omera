# Handoff baseline and validation status

> **Historical record.** This file is a chronological log of validation
> snapshots; later sections supersede earlier ones. The latest release evidence
> is in [CHANGELOG.md](../CHANGELOG.md) and the GitHub release notes. Reconciled
> against `dev` on 2026-10-29; the repository is now trunk-based on `main`, and
> `dev` references below are historical.

Recorded: 2026-09-23. No release readiness is implied.

## Outstanding evidence for 1.0 (2026-12-13)

One item is carried forward from an earlier milestone into 1.0 qualification
with no recorded evidence yet, and one gate restarts for the 1.0 train. They are listed here so they cannot be lost
between this historical log and the release itself:

- **M15 motion-score real-media measurement.** The feature ships and is
  documented, but the real-media validation described in
  [MOTION_SCORE_DESIGN.md](MOTION_SCORE_DESIGN.md) has not been recorded.
  Budget 0.5 engineer-week inside 1.0 hardening.
- **Installed-update acceptance.** [#256](https://github.com/BerryUIKI/Omera/issues/256)
  closed on 2026-12-13 on the owner's report of installed updates on all three
  platforms. It applies to the releases up to v0.7.1; the 1.0 train
  (0.8.0 → 0.9.0 → 1.0.0) starts a fresh per-release ledger, because each tag
  in that train has to be accepted before the next one is cut. See
  [SIGNED_UPDATES.md](SIGNED_UPDATES.md) and
  [OMERA_1.0_MILESTONE_IMPACT.md](OMERA_1.0_MILESTONE_IMPACT.md) §4.

Scope for both is frozen in
[OMERA_1.0_SCOPE_AND_RELEASE_PLAN.md](OMERA_1.0_SCOPE_AND_RELEASE_PLAN.md).

## v1.1.1 candidate checks (2026-12-27)

Recorded against the release branch `chore/release-1.1.1` before the tag. No
native installer, installed update or real inference model was exercised; this
section records automated checks only. The release carries the macOS window
chrome fix from PR #546.

| Check | Result |
| --- | --- |
| `pnpm build` | Passed |
| `pnpm run test:stack` | Passed: 478 tests, 476 passed, 2 skipped, 0 failed |
| `node scripts/bump-version.mjs --check` | Passed at 1.1.1 |
| `node scripts/generate-release-notes.mjs --check` | Passed, seven languages |
| `cargo check --workspace` | Passed; `Cargo.lock` refreshed |
| CI on the release branch | Passed: Ubuntu, macOS and Windows |
| CI on merged `main` (`db3ebeb`) | Passed |

The candidate carries no schema migration: the database stays at v30 from
1.1.0. The full Rust test, format and clippy gates ran in CI on the release
branch and on the merged `main` commit; they were not re-run locally for this
documentation-only receipt.

Published on 2026-12-26 at 23:29:49 UTC (release run 52023329869, all five jobs
green; receipt in [SIGNED_UPDATES.md](SIGNED_UPDATES.md)).

Open for this release:

- **Installed update 1.1.0 → 1.1.1** — no platform recorded.
- **macOS visual confirmation** — the rounded corners and traffic-light
  placement were not captured visually on the build machine (no screen-recording
  permission); the built app launched and created its window.
- **macOS entitlement receipt** — the `network.server` check applies to the
  1.1.1 DMG as it did to 1.1.0.
- **Motion-score real-media measurement** remains open from Milestone 15.
- **Installer size** — `scripts/installer-budget.mjs` needs a bundle directory,
  and no 1.1.1 bundle was measured locally.

## v1.1.0 candidate checks (2026-12-25)

Recorded against the release branch `chore/release-1.1.0` before the tag. No
native installer, installed update or real inference model was exercised; this
section records automated checks only.

| Check | Result |
| --- | --- |
| `pnpm build` | Passed |
| `pnpm run test:stack` | Passed: 478 tests, 478 passed, 0 failed |
| `cargo fmt --all -- --check` | Passed |
| `cargo clippy --workspace --all-targets -- -D warnings` | Passed |
| `cargo test --workspace` | Passed, every suite green |
| `node scripts/bump-version.mjs --check` | Passed at 1.1.0 |
| `node scripts/generate-release-notes.mjs --check` | Passed, seven languages |
| `node scripts/generate-ipc-reference.mjs --check` | Passed, 208 signatures |
| `node scripts/package-extension.mjs --check` | Passed, extension 0.9.0 |

The candidate moves the database schema from v21 to v30 with additive
migrations (identities, jobs/plans, root mappings and Git LFS state, asset
relations, version groups, project assets, character taxonomy). M2 field
acceptance against the real Huayuqi asset set is recorded in
[M2_FIELD_ACCEPTANCE.md](M2_FIELD_ACCEPTANCE.md).

Published on 2026-12-25 (release run 51748574353, all five jobs green; receipt
in [SIGNED_UPDATES.md](SIGNED_UPDATES.md)).

Open for this release:

- **Installed update 1.0.0 → 1.1.0** — no platform recorded.
- **macOS entitlement receipt** — the `network.server` check applies to the
  1.1.0 DMG as it did to 1.0.0.
- **Motion-score real-media measurement** remains open from Milestone 15.
- **Installer size** — `scripts/installer-budget.mjs` needs a bundle directory,
  and no 1.1.0 bundle was measured locally.

## v1.0.0 candidate checks (2026-12-13)

Recorded against the release branch `chore/release-1.0.0` before the tag. No
native installer, real-media motion measurement or installed update was
exercised; this section records automated checks only.

| Check | Result |
| --- | --- |
| `pnpm build` | Passed |
| `pnpm run test:stack` | Passed: 418 tests, 416 passed, 2 skipped |
| `cargo fmt --all -- --check` | Passed |
| `cargo clippy --workspace --all-targets -- -D warnings` | Passed |
| `cargo test --workspace` | Passed, every suite green |
| `node scripts/bump-version.mjs --check` | Passed at 1.0.0 |
| `node scripts/generate-release-notes.mjs --check` | Passed, seven languages |
| `node scripts/generate-ipc-reference.mjs --check` | Passed, 198 signatures |
| `node scripts/package-extension.mjs --check` | Passed, extension 0.9.0 |

The candidate carries no Rust source change and no migration: the database stays
at v21, introduced in v0.8.0.

Open for this release:

- **Installed update 0.8.0 → 1.0.0 and 0.7.1 → 1.0.0** — no platform recorded.
  0.9.0 was never cut, so the second path is the skipped-version transition; see
  [SIGNED_UPDATES.md](SIGNED_UPDATES.md).
- **macOS entitlement receipt** — the `network.server` check planned for a
  notarized 0.9.0 DMG now applies to the 1.0.0 DMG.
- **Motion-score real-media measurement** remains open from Milestone 15.
- **Installer size** — `scripts/installer-budget.mjs` needs a bundle directory,
  and no 1.0.0 bundle was measured locally.

## v0.8.0 candidate checks (2026-12-13)

Recorded against the release branch `chore/release-0.8.0` before the tag. No
native installer, real Eagle library or personal ComfyUI server was exercised.

| Check | Result |
| --- | --- |
| `pnpm build` | Passed |
| `pnpm run test:stack` | Passed: 416 tests, 414 passed, 2 skipped |
| `cargo fmt --all -- --check` | Passed |
| `cargo clippy --workspace --all-targets -- -D warnings` | Passed |
| `cargo test --workspace` | Passed, including `omera-eagle`'s 6 tests (10,000-item fixture and byte-identical re-run) |
| `node scripts/bump-version.mjs --check` | Passed at 0.8.0 |
| `node scripts/generate-release-notes.mjs --check` | Passed, seven languages |
| `node scripts/generate-ipc-reference.mjs --check` | Passed, 198 signatures |
| `node scripts/package-extension.mjs --check` | Passed, extension 0.9.0 |

Open for this release:

- **Installed update 0.7.1 → 0.8.0** — no platform recorded yet.
- **Extension manual matrix** — Chrome and Edge, a hotlink-protected image,
  `srcset` selection, duplicate, revoked token, a 70 MiB file, and the app
  closed mid-save. Only local fixtures were exercised.
- **Eagle import against real libraries** — the on-disk mapping was derived
  from three sampled libraries, but CI imports only the synthetic fixture.
- **macOS entitlement receipt** — no notarized 0.8.0 DMG has yet been opened
  with capture on to prove the listener binds under the App Sandbox.
- **Motion-score real-media measurement** and the measured storage-evolution
  work remain open from earlier milestones.

## Baselines

- Integrated documentation: [PR #136](https://github.com/BerryUIKI/Omera/pull/136), merged into `dev` by the repository owner/workflow. The assistant did not merge it.
- Current `dev` baseline for this documentation follow-up: `4f57246b9aeaa6ce556e960171ab590e58584f3e`. Later documentation translations are preserved.
- Unmerged implementation snapshot: `5fabdd8`, branch `codex/repository-review-fixes`, [draft PR #138](https://github.com/BerryUIKI/Omera/pull/138). Runtime changes were committed at `b1b5afb`; `5fabdd8` only removes an extra blank line. This is a checkpoint of partial remediation, not an approved feature baseline or completed rename.
- IPC_REFERENCE.md describes the 138 command signatures in `5fabdd8`. Proposed migration IPC is not part of that registry.
- **Resolved 2026-09-23:** PR #138 was merged into `dev` and the `codex/repository-review-fixes` branch was deleted. The snapshot notes below describe archived history only.

To inspect/check the archived snapshot commits without replacing a working checkout
(the commits are no longer reachable from a branch; fetch them from PR #138 if they
are not present locally):

```sh
git show 5fabdd8:src-tauri/src/commands.rs
node scripts/generate-ipc-reference.mjs --source-ref 5fabdd8 --check
```

## Completed automated checks on the implementation snapshot

Environment: Windows, repository workspace, available local Rust/Node/pnpm toolchains. These checks were run against the checkpoint content before commit; the final source change was whitespace-only.

| Check | Result |
| --- | --- |
| `pnpm run build` | Passed |
| `pnpm run test:stack` | Passed: 23 tests |
| `pnpm run test:memory` | Passed: 2 production-cache tests |
| `pnpm run bench:scroll` | Passed: 3 production-helper tests/measurements |
| `cargo fmt --check` | Passed |
| `cargo clippy --workspace -- -D warnings` | Passed, including the final recheck |
| `cargo test --workspace` | Passed after fixing Windows connection-release teardown and an obsolete hardcoded schema-version assertion |
| IPC signature generator | All 138 registered snapshot commands parsed; no missing registered declaration |

The storage recovery suite covers source-preserving WAL-inclusive copy, upgrading only the copy, refusing existing destinations, rejection of future schemas, invalid backups, and staged restore with retained recovery data. These tests do not constitute a complete migration coordinator or crash-fault matrix.

The Node benchmark measures helper execution, not WebView painting, image decode, full application memory or native scrolling FPS. No general product speedup is inferred from it.

## Not validated / not complete

Each entry keeps the 2026-09-23 statement; the status prefix records what has
changed since. Evidence is in the later sections of this file,
[CHANGELOG.md](../CHANGELOG.md) and the linked issues. Anything still open gates
release regardless of green development CI.

- **Partly closed.** Native Grid, Waterfall and Table matrix at narrow/wide sizes, rapid dragging, stacks, keyboard and reduced motion. The same matrix passed in the production-app browser fixture on 2026-10-14 (synthetic media, mocked IPC). A native installed session, real-media/video codecs and a native reduced-motion run remain open.
- **Build path closed.** macOS/Linux build and runtime validation for the working changes, including credential-store dependencies. Required CI has run on Windows, macOS and Linux for every change since, and the production macOS qualification signs, notarizes and Gatekeeper-checks a real build. Credential storage on those platforms is covered only by automated tests, not by a native session.
- **Closed 2026-12-13.** Actual Berry-to-Omera installer migration, App Store/provisioning implications, signed release artifacts, skipped-version upgrades and the next Omera update. v0.4.3–v0.7.1 ship signed artifacts, four consecutive signed stable releases (v0.5.2, v0.6.0, v0.7.0 and v0.7.1) exist, and the owner reported installed in-application updates on Windows x64, macOS aarch64 and Linux x64 on both adjacent and skipped-version paths. [#256](https://github.com/BerryUIKI/Omera/issues/256) is closed; the negative cases and credential-store preservation were not itemised in that report — see [SIGNED_UPDATES.md](SIGNED_UPDATES.md). App Store/provisioning implications remain a separate Mac App Store question.
- **Application flow closed.** Legacy source discovery, multi-artifact receipts, source selection, old WebView-origin export/import, final Omera activation and separately approved cleanup. The 2026-10-14 setup follow-up covers these against SQLite and browser fixtures; no real legacy directory, media, credential or shared vault was migrated or removed.
- **Issue set closed.** Full file-operation fault/partial-result cases, config secret reuse/conflicts, watcher initialization/revocation races and the remaining #98–#117 acceptance cases described in the task cards. All twenty issues are closed as completed. A full crash-fault matrix against a native installation has still not been run.

Passing checks here do not close native-installation or release gates. Treat them as inputs to reviewed, issue-sized implementation work. The interface/assignment documents can be distributed independently, but engineers must use the baseline and readiness gate stated for their task.

## First Omera setup and legacy import follow-up (2026-10-14)

Local validation on Windows in `codex/version-update-check`, based on the current
`dev` integration checkout. This evidence does not replace the historical
snapshot records above or imply installer/release readiness.

- `pnpm run build`: passed (existing bundle-size advisory remains).
- `pnpm run test:stack`: 274 tests passed, including production setup/migration
  controls with controlled IPC, stale replies, failed saves, failed import
  invalidation, separately approved cleanup IDs and seven-locale diagnostics.
- `cargo fmt --check`, `cargo clippy --workspace -- -D warnings`, and
  `cargo test --workspace`: passed. The application suite has 82 tests and the
  storage suite 98; the other workspace unit, integration and doc tests passed.
- IPC inventory generation/check: 161 registered commands. Compatibility checks
  separately cover optional destination arguments, nullable measured capacity,
  new receipt defaults, and inherited configuration defaults.
- Temporary SQLite fixtures cover live empty-target staging, verified restart
  activation, changes after preview, custom destinations retaining the active
  library, source-preserving WAL snapshots, cache exclusion, legacy open-handle
  detection on Windows, stale cleanup artifacts, protected media, and partial
  disposal failure retaining the source database for renewed review.
- Browser fixtures mounted production components and the full application.
  Inherited Berry onboarding completion still opens first Omera setup; initial
  SQLite library requests precede discovery and optional startup cleanup does
  not run. English/Chinese text, GB capacity, unknown-space rejection, failed
  import invalidation, explicit cleanup approval, keyboard focus wrapping and
  500 px window layout were checked. Fixture cleanup used mocked IPC only.

No real user legacy directory, media, shared vault, or credentials were imported
or removed during these checks. Native installed old-to-new upgrade and
cross-platform installer/crash-fault matrices still require release validation.

## Workbench usability follow-up (2026-10-14)

Combined local evidence on Windows in `codex/version-update-check`, before
splitting the changes into the user-approved small PR stack:

- `pnpm run build`: passed; the existing bundle-size advisory remains.
- `pnpm run test:stack`: 290 tests passed. New coverage executes production
  Inspector/viewer/organization actions, verifies registered curation commands,
  late-reply fences, selected-tab preservation, bounded next-page navigation,
  conditional modal focus, pixel geometry, translated settings discovery,
  draft theme radios, and anchor capture before Vue clears element references.
- `cargo fmt --check`, `cargo clippy --workspace -- -D warnings`, and
  `cargo test --workspace`: passed, including 82 application and 98 storage
  tests. This phase introduces no Rust changes, IPC commands, or config fields.
- The production application was mounted in an isolated English browser fixture
  with mocked IPC and 520 synthetic entries. Grid, Waterfall, and Table were
  checked at wide and narrow sizes, including preview return, a rapid scrollbar
  drag, keyboard selection, stack expansion/collapse, ordinary-photo Overview,
  generated-image tabs, nested organization dialogs, Fit/100%, full-screen
  Escape, settings result focus, empty results, and save-only theme application.
  Mounted gallery cards/rows remained bounded to the visible window plus
  overscan. At display density 1, a 1600-pixel image measured 1600 display pixels
  at 100%. Reduced-motion safeguards are covered by style/regression checks;
  a native reduced-motion session was not exercised.

Browser evidence uses synthetic media and mocked persistence. Native installed
WebView behavior, real media/video codecs, and installed application smoke
checks remain separate release validation. No real library, legacy data,
credentials, or settings were changed by these fixtures. Each isolated PR also
receives its relevant TypeScript and production regression checks.

The follow-up is published as six draft PRs with individual commits preserved:

| PR | Scope | Current base |
| --- | --- | --- |
| [#393](https://github.com/BerryUIKI/Omera/pull/393) | Confirmed curation field patches and registered IPC | `dev` |
| [#394](https://github.com/BerryUIKI/Omera/pull/394) | Inspector tabs and shared UI-label foundations | #393 branch |
| [#395](https://github.com/BerryUIKI/Omera/pull/395) | Current-offset anchor capture before unmount | #394 branch |
| [#396](https://github.com/BerryUIKI/Omera/pull/396) | Central preview, shared Inspector, physical-pixel zoom | #395 branch |
| [#397](https://github.com/BerryUIKI/Omera/pull/397) | Settings search and draft theme cards | #394 branch |
| [#398](https://github.com/BerryUIKI/Omera/pull/398) | Organization dialog dismissal/refresh contracts | #396 branch |

The user explicitly approved stacked bases for this change. Merge #393, #394,
#395, #396, then #398; #397 can follow #394 independently. Retarget each child
to `dev` after its prerequisite merges and merge the updated `dev` into the
child to trigger required CI without rewriting commits. The current CI branch
filter schedules PR checks against `dev`; #393 passed Linux/macOS/Windows CI,
while the feature-based draft PRs still require those checks after retargeting.
Preserve individual commits instead of squash-merging.

> **Resolved 2026-10-15:** #393 and #394 merged; #395–#398 were integrated through the joint branch and #399, which merged into `dev` at `466b8bb`, and are closed. The merge-order instructions above are retained as history.

## Workbench review follow-up (2026-10-15)

A production regression pass reproduced three gaps before applying fixes:

- Inspector: reclassifying an already revealed image as sensitive did not mask
  it again. The classification watcher now remasks without resetting the tab.
- Viewer: a pending next-page reply could navigate after an A/B/A selection
  round trip or a same-path media replacement. A selection revision cancels it.
- App shortcuts: embedded preview blocked Preferences, help, sidebar, and folder
  shortcuts together with hidden-gallery actions. App commands now remain
  available; gallery mutations, editable focus, and modal isolation stay guarded.

Each fix has a separate commit and a regression that failed before the change.
`pnpm run build` and all 294 frontend tests passed on the combined checkout;
isolated Inspector/viewer branches also passed TypeScript and relevant tests.
The English production-app browser fixture verified Ctrl+comma opening
Preferences from preview, B toggling navigation, and renewed sensitive masking
with Raw Data still selected. Persistence and media were synthetic mocked IPC.
No native installed application or real library was changed. Rust, IPC, and
configuration schemas are unchanged; the October 14 Rust validation remains the
backend baseline rather than a claim of a new native desktop smoke test.

Follow-ups are added to #394 and #396; dependencies are refreshed using merge
commits, with no rebases or squash merges. #393 remains the first integration
candidate with its existing green Linux/macOS/Windows CI. Feature-based PRs still
need their required CI after dependency merges and retargeting to `dev`.

## Joint workbench integration (2026-10-15)

The user approved a shared integration branch, `codex/workbench-joint`, based on
`dev` at `3b445f9` after #393 merged. It combines #394–#398 through merge commits
from `codex/organization-dialog-events` and `codex/settings-search-themes`, which
include their Inspector, gallery anchor, and preview prerequisites. The focused
PRs remain available for review, and all their individual commits are retained.
Use merge commits when integrating this branch to preserve that history.

#393 was squash-merged upstream. Its original commit and the new `dev` commit
have identical trees; the resulting three conflicts were resolved against the
validated feature tree. Before this documentation update, the complete joint
tree matched the earlier combined checkpoint `4cee241` exactly.

Fresh local checks on the joint branch passed: `pnpm run build`, all 294 tests
from `pnpm run test:stack` (including the memory and scroll suites),
`cargo fmt --all -- --check`, and the IPC inventory check (161 commands).
The existing bundle-size advisory remains. The joint PR targets `dev`, allowing
the existing Linux/macOS/Windows CI matrix to validate the combined changes.
Native installed WebView, real-media/video, and native reduced-motion smoke
checks remain release acceptance work; the earlier synthetic browser evidence
continues to apply to the identical frontend source.

## Post-integration audit (2026-10-15)

- #399 merged into `dev` at `466b8bb`, preserving the small commits from
  #394–#398. The merged tree matches the validated joint head `3160331`.
  [Post-merge CI](https://github.com/BerryUIKI/Omera/actions/runs/38704249822)
  passed on Windows, macOS, and Linux. All included PRs are merged or closed
  with integration references; the audit found no remaining open feature PRs.
- A viewer follow-up reproduced stale video time/duration on navigation and
  source revision changes. `317f4ca` clears the timeline and keys the video
  element by source revision. Build and all 295 frontend tests passed. An
  isolated browser fixture verified the new duration fallback and replacement
  of the video element after a same-path revision. It used synthetic entries
  without playable media; codec playback was not tested.
- Remaining work: native installed WebView and real-media/video smoke checks;
  the native narrow/wide gallery, keyboard, and reduced-motion matrix; and
  installed next-version/signed publication qualification tracked by #256.
  Earlier synthetic browser checks and passing CI do not close these gates.
  Installer/Sandbox tests previously deferred by the owner were not restarted.
- The existing Vite bundle-size advisory remains a performance follow-up.
  This audit introduces no Rust, IPC, schema, or configuration changes and
  makes no release-readiness claim.

## Language bundle follow-up (2026-10-15)

- #400's [post-merge CI](https://github.com/BerryUIKI/Omera/actions/runs/38707586218)
  passed on Windows, macOS, and Linux.
- The language catalog follow-up loads only the requested non-English catalog,
  preserves the English fallback and legacy preference lookup, fences late
  language changes, and prepares settings drafts before persistence. No Rust,
  IPC, schema, configuration field, or dependency changed.
- `pnpm run build` passed without the previous Vite chunk-size advisory. The
  main JavaScript asset fell from 695.21 kB to 373.77 kB (gzip 230.46 to
  118.39 kB). Deferred catalogs remain packaged; this is not an installer-size
  or startup-time measurement. See [PERFORMANCE.md](PERFORMANCE.md).
- All 301 frontend tests passed, including production settings save failure,
  seven-locale search, legacy saved-language startup, shared catalog requests,
  stale selection/failure handling, preparation isolation, and retry behavior.
- The production build ran in an isolated browser with an empty synthetic
  library and mocked native IPC. English startup requested no extra catalog;
  French startup requested only French. Actual menu selections rendered all
  seven languages. A deliberate French chunk HTTP failure retained English
  and displayed the localized error; a new document then loaded French.
  Preferences did not request a catalog while editing the language draft and
  applied French after a successful mocked save. No real user data changed.
- Native WebView, real-media, gallery/reduced-motion and installed-update
  acceptance remain open as recorded above; this frontend change does not
  qualify them.

## Completion-driven local ComfyUI indexing (2026-11-04)

Work is on `codex/comfy-completion-ingestion`, based on `dev` at `5cdf8b9`;
application integration is committed at `b742ec4`. This is branch evidence,
not a claim that the new indexing feature shipped in v0.6.0.

- The GitHub stable release endpoint confirms v0.6.0 published from `8bdd80e`
  on 2026-11-03, with six installer packages and adjacent `.minisig` files.
  This inspection is asset-inventory evidence, not new signature/installer QA.
- Final production build passed using an isolated output directory after a
  concurrent build encountered the existing `dist` directory lock. TypeScript
  checks passed. All 353 frontend regressions passed; focused monitor/component
  checks also passed after the final test updates, covering explicit folder
  mapping, stale sessions, seven locales and linked-only folder choices.
- `cargo fmt --check`, strict workspace clippy and the generated IPC inventory
  check passed. The command count stays 169; `outputFolderId` is optional and
  omission/null preserves monitoring-only behavior. Existing Rust/TypeScript
  event serialization fixtures remain unchanged and passed their regressions.
- `cargo test --offline --workspace` passed: 431 tests passed, zero failed and
  two existing tests ignored. This includes all four local WebSocket monitor
  fixtures and both Windows indexing-service regressions. No model download or
  personal ComfyUI server was required. Windows compilation/linking dominated
  the elapsed check time; passing tests do not establish native UI acceptance.
- The native monitor serializes at most 64 saved-image descriptors per frame.
  Temporary, unsupported and unsafe paths are ignored or rejected. The reusable
  scanner checks registered folder ownership and canonical source/sidecar bounds,
  skips unchanged fingerprints and preserves source files. Source and destination
  cleanup, pipeline copying and remote downloads are outside this package.
- No personal ComfyUI server, real user library, native installer or Sandbox was
  used. Native narrow/wide interaction and the installed-upgrade platform matrix
  remain separate acceptance work. #256 stays open. Unix-only symlink fixtures
  require Unix CI; this Windows run does not qualify those cases.

## Targeted ComfyUI copy-pipeline follow-up (2026-11-04)

Continuation on `codex/comfy-completion-ingestion`. The exclusive-copy prerequisite
is committed at `b8c03ad`, targeted harvesting at `a3c16f8` and UI integration at
`4f55bd0`, with permission compatibility at `8921eb9`. The final Rust run validates
this source tree. Pipeline events build on the preceding local indexing package;
these changes remain unreleased.

- The selector includes registered linked roots and enabled copy-only pipelines,
  displaying source → destination. Move/paused pipelines and standalone managed
  folder entries are excluded. Optional IPC arguments and event DTOs are unchanged.
- Completion harvesting visits only named outputs, including nested paths; it
  never walks the source tree, schedules cleanup or invokes Trash. Canonical root,
  sidecar and destination checks reject escapes, overlapping directories, linked
  destination roots and orphan sidecars before publication. Filename collisions
  preserve both files and report an error; identical duplicates do not refresh.
- Exclusive file creation prevents copied imports and ordinary pipeline copies
  from overwriting another writer's media. Targeted sidecar failure compensates
  only files created by that operation. Explicit legacy Overwrite requests and
  existing manual/watcher disposition remain separate and unchanged.
  Copy publication also retains source permissions; a Unix private-mode fixture
  is included for Unix CI rather than claimed as verified by this Windows run.
- Production frontend build and all 353 frontend regressions passed, including
  seven-language production selector coverage. IPC inventory remains 169 commands;
  release-note validation for all seven languages and formatting checks passed.
- Final strict workspace clippy passed with warnings denied. Final
  `cargo test --offline --workspace` passed: 434 tests passed, zero failed and
  two existing tests ignored. The scan crate passed all 82 Windows tests,
  including copy-pipeline selection, nested outputs, sidecars, duplicate/collision
  handling, cancellation, linked-root overlap, orphan sidecars and exclusive copy.
- Tests use temporary files/databases and local protocol fixtures. Personal
  ComfyUI, real libraries, native GUI and installer/Sandbox qualification were not
  exercised. Unix symlink cases still require Unix CI. Remote transfer, reconnect
  history replay, move/cleanup and separate ingestion-worker scheduling remain
  follow-ups; #256 stays open.
  Legacy pipeline fallback traversal remains top-level; nested outputs missed while
  disconnected are not covered by this package's active-event tests.

## v0.7.0 release and post-release documentation reconciliation (2026-12-13)

Branch `docs/fix-post-0.7.0-drift`, based on `dev` at `0f094630`. This section
records a documentation-only pass; it adds no application evidence.

- v0.7.0 is published and stable. Tag `v0.7.0` resolves to
  `682153712d78fdcd03e6523d7aade62beb6bbb39`, the `main` merge of the `dev`
  release PR. [Release run 48115558068](https://github.com/BerryUIKI/Omera/actions/runs/48115558068)
  passed version/destination validation, all three platform builds and
  publication; normal CI passed on the same `main` commit. Asset inventory and
  the one unsigned `app.tar.gz` byproduct are recorded in
  [SIGNED_UPDATES.md](SIGNED_UPDATES.md).
- Documentation corrected here: the IPC inventory count in `CLAUDE.md` and
  `API_CONTRACTS.md` now matches the generated 171 commands; the latest
  published release named in `RELEASING.md` is v0.7.0; the roadmap and this file
  now list three consecutive signed stable releases rather than two.
- Local checks against this branch's tree (the diff is documentation only):
  `pnpm run build`, `pnpm run test:stack` (392 tests: 390 passed, 2 skipped),
  `cargo fmt --all -- --check`,
  `node scripts/generate-ipc-reference.mjs --check` (171 signatures) and
  `node scripts/generate-release-notes.mjs --check`.
- Open at the time of that reconciliation, then changed later the same day: the
  installed-upgrade matrix in #256 closed on the owner's report — see the
  section below. Still open: motion scoring's real-media measurements in
  [MOTION_SCORE_DESIGN.md](MOTION_SCORE_DESIGN.md) and the measured
  storage-evolution work in [STORAGE_EVOLUTION.md](STORAGE_EVOLUTION.md). No
  native installation, real media or personal ComfyUI server was exercised by
  the documentation passes.

## Installed-upgrade acceptance for #256 (2026-12-13)

Recorded on the owner's report; this was not a Claude-run test session.

- Owner reported that installed applications completed an in-application update
  on macOS aarch64, Windows x64 and Linux x64, covering both an adjacent
  version step and a step that skipped intermediate releases.
- Published signed stable releases available for that matrix: v0.5.2, v0.6.0,
  v0.7.0 and v0.7.1, each with adjacent `.minisig` assets verified during the
  publication gate.
- Not itemised in the report: the altered-installer, missing-signature and
  wrong-key cases, credential-store preservation, and a per-platform
  restart-and-reopen check. These stay unrecorded, not failed.
- Effect: [#256](https://github.com/BerryUIKI/Omera/issues/256) is closed. The
  remaining #256-adjacent question is Mac App Store identity/provisioning, which
  is a separate distribution decision, not an automatic-update gate.
