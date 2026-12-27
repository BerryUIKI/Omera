# Signed update delivery

Updated: 2026-12-13. Follow-up for #256; the repository is trunk-based and
integration targets `main`. This contract precedes release integration. It does
not authorize publishing a release.

## Capture listener entitlement — prepared 2026-12-13

`src-tauri/Entitlements.plist` now includes
`com.apple.security.network.server`, alongside the existing
`com.apple.security.app-sandbox`,
`com.apple.security.files.user-selected.read-write` and
`com.apple.security.network.client`. The shipped DMG (via
`tauri.conf.json` → `bundle.macOS.entitlements`) and the Mac App Store build
(`mas-release.yml`) both sign with this same file.

Why it is required: the App Sandbox refuses to bind any TCP listener,
including on loopback, without this entitlement. The capture endpoint
(`/v1/capture`) would therefore work in a dev build and fail in the notarized
release artifact. It is added here with the endpoint, not separately.

Scope of the entitlement: the listener still binds `127.0.0.1` only and is
started only when the user turns on **Settings → Capture** (default off).
With the toggle off, no socket exists. The entitlement permits a listener; it
does not make one run, and it opens no port to the LAN or the internet.

Receipt status: pending a notarized 0.9.0 DMG that binds the listener with the
toggle on and shows no listener with it off. Until that receipt is recorded
here, this section describes the prepared change, not a verified artifact.

## Installed-upgrade acceptance — recorded 2026-12-13

#256 closes on the owner's report that installed applications completed an
in-application update on all three supported platforms, for both an adjacent
version step and a step that skipped intermediate releases. Reported scope:

| Platform | Package | Reported outcome |
|---|---|---|
| macOS aarch64 | signed DMG (`.dmg.minisig`) | In-application update completed |
| Windows x64 | NSIS `x64-setup.exe` (signed) | In-application update completed |
| Linux x64 | AppImage / DEB / RPM (signed) | In-application update completed |

Reported upgrade spans: adjacent stable-to-next-stable, and a jump across
intermediate releases. Together with the published pairs this covers the matrix
the earlier sections deferred — v0.5.2 → v0.6.0 → v0.7.0 → v0.7.1 on the
adjacent path, and a skipped-version transition among those tags.

Scope of this receipt. It records the owner's verification that the update path
works on each supported platform. It does not add new evidence for the
negative-case procedure in "Installed-version qualification procedure" below
(altered installer, missing signature, wrong key), for credential-store
preservation, or for a per-platform restart-and-reopen check. Those remain
unrecorded rather than failed; if a future release needs them, run the
procedure below against that candidate.

This closes #256's remaining acceptance criterion — "Publish matching
`.minisig` assets and verify complete updates on supported platforms". The
earlier sections keep their original wording because they recorded the state
before this receipt.

## 1.0 release-train contract — planned, 2026-12-13

The 1.0 release train is 0.8.0 (W15) → 0.9.0 (W22) → 1.0.0 (W28). See
[OMERA_1.0_MILESTONE_IMPACT.md](OMERA_1.0_MILESTONE_IMPACT.md) §4. Three
constraints in this document change as a result, and they apply before any tag
on this train is cut.

- **No prerelease flags.** The in-app updater reads
  `https://api.github.com/repos/BerryUIKI/Omera/releases/latest`
  (`src-tauri/src/update_metadata.rs`), and that endpoint excludes prereleases.
  Publishing 0.8.0 or 0.9.0 as a GitHub prerelease would make installed
  clients skip them and would leave the 0.7.1 → 0.8.0 → 0.9.0 → 1.0.0
  acceptance path untestable. "Alpha" and "beta" belong in release notes, not
  in the prerelease flag.
- **Extension assets are published outside the installer signing path.**
  `scripts/update-signing.mjs` signs only paths matching
  `/\.(exe|msi|dmg|AppImage|deb|rpm)$/`, and
  `scripts/release-update-assets.mjs` asserts exactly the three platform
  installers plus their `.minisig` siblings. `omera-capture.zip`,
  `omera-capture-<version>.zip` and their SHA-256 files must therefore be
  uploaded by a step in the `Publish release` job, and must not be passed to
  `release-update-assets.mjs upload|qualify|verify`.
- **The macOS listener changes an entitlement.** From 0.9.0 the DMG build
  requests `com.apple.security.network.server` in
  `src-tauri/Entitlements.plist`, behind a `Settings → Capture` toggle that
  defaults to off, so the loopback endpoint can bind under the App Sandbox.
  Record the entitlement diff and the privacy-policy update in the 0.9.0
  receipt before publication.

The closure above covers the releases up to v0.7.1. Acceptance for this train
is recorded per release, not once before 1.0.0: each of 0.7.1 → 0.8.0, 0.8.0 → 0.9.0, 0.9.0 → 1.0.0 and a
skipped-version transition needs a line on Windows x64, macOS aarch64 and
Linux x64 before the next tag in the train.

## v0.8.0 release preparation — 2026-12-13

The 1.0 train's first tag. Milestones 21 and 22 landed together, so 0.8.0 ships
the organization layer and the reference-capture layer in one release; 0.9.0
carries what remains, chiefly reference-to-generation.

- **Version.** `package.json`, `Cargo.toml` (`[workspace.package]`),
  `src-tauri/tauri.conf.json` and `Cargo.lock` are synchronized at `0.8.0`, and
  the seven-language release notes are authored in
  `src/i18n/locales/release-notes.json`.
- **Channel.** Published as a normal release with `--draft=false`, never a
  prerelease, because the updater resolves `releases/latest`. The notes
  describe the release as a beta in prose.
- **Entitlement.** The DMG build signs with
  `com.apple.security.network.server` alongside the existing sandbox,
  user-selected read-write and network-client entitlements. The listener is
  still off by default, so no socket exists until the user enables capture.
  This receipt records the prepared change; the notarized-artifact check in the
  section above is still pending.
- **Extension assets.** `omera-capture.zip`, `omera-capture-0.9.0.zip` and their
  SHA-256 sums are uploaded by the dedicated publish-release step, outside the
  installer signing path. The zip is not signed by `update-signing.mjs` and is
  not part of `release-update-assets.mjs` verification.
- **Schema.** v19 → v21. The v20 rebuild makes `folder_id` nullable, which is
  destructive-looking but preserves every existing row: it runs with foreign
  keys suspended and asserts `foreign_key_check` afterwards.

Acceptance for this tag restarts the per-release ledger: 0.7.1 → 0.8.0 has no
record on any platform yet, and it is recorded in
[VALIDATION_STATUS.md](VALIDATION_STATUS.md) when the owner reports it.

## v1.1.1 published release receipt — recorded 2026-12-27

[v1.1.1](https://github.com/BerryUIKI/Omera/releases/tag/v1.1.1) was published
on 2026-12-26 at 23:29:49 UTC (2026-12-27 in UTC+8). Its annotated tag points at
`db3ebeb13b5a1576a79d9e014f0db20697c057bf`, the `main` merge of the release PR
#547, which follows the macOS window chrome fix merged from PR #546
(`d8233fa`). [Release run 52023329869](https://github.com/BerryUIKI/Omera/actions/runs/52023329869)
passed all five jobs: `Validate release version and destination`, `Build macOS
(aarch64)`, `Build Linux (x64)`, `Build Windows (x64)` and `Publish release`.
Normal CI passed on the release branch (`chore/release-1.1.1`) and on the
merged `main` commit.

The public release is stable, not a draft or prerelease, and is what
`releases/latest` resolves to. It carries 18 assets: seven signed installer
packages, each with an adjacent `.minisig` — Windows NSIS `x64-setup.exe` and
`x64_en-US.msi`, macOS aarch64 `Omera_1.1.1_aarch64.dmg` and the renamed
`Omera_macOS_aarch64.dmg`, and Linux x64 AppImage, DEB and RPM — plus
`Omera_aarch64.app.tar.gz`, and the capture extension assets
`omera-capture.zip`, `omera-capture-0.9.0.zip` and `omera-capture.zip.sha256`.
Publication ran the same streaming verifier as the application over every
supported installer before promotion, and the seven-language release notes from
`src/i18n/locales/release-notes.json` are the published release body.

This receipt confirms public asset inventory and a green signed publication run.
It is not a new downloaded-byte verification. Installed-update acceptance for
1.1.0 → 1.1.1 is still unrecorded on every platform and is recorded in
[VALIDATION_STATUS.md](VALIDATION_STATUS.md) when the owner reports it.

## v1.1.1 release preparation — 2026-12-27

A patch release with one desktop fix: macOS uses the native window frame again.
The macOS-only platform config `src-tauri/tauri.macos.conf.json` keeps native
decorations for rounded corners, uses an overlay title bar with a hidden title
and positions the traffic-light controls; `TitleBar.vue` hides its custom
Windows-style controls on macOS. Windows and Linux are unchanged.

- **Version.** `package.json`, `Cargo.toml` (`[workspace.package]`),
  `src-tauri/tauri.conf.json` and `Cargo.lock` are synchronized at `1.1.1`, and
  the seven-language release notes are authored in
  `src/i18n/locales/release-notes.json`.
- **Schema.** No change: the database stays at v30 from 1.1.0.
- **Channel.** A normal release with `--draft=false`, never a prerelease.
- **Desktop trust.** No change to the signing trust, installer identity or
  macOS entitlements.
- **CLI binary.** `omera-cli` is built from the workspace but is not bundled by
  the desktop installer in this release; see [CLI.md](CLI.md).

Acceptance for this tag extends the ledger line started by 1.1.0: 1.1.0 → 1.1.1
has no record on any platform yet, and it is recorded in
[VALIDATION_STATUS.md](VALIDATION_STATUS.md) when the owner reports it.

## v1.1.0 published release receipt — recorded 2026-12-25

[v1.1.0](https://github.com/BerryUIKI/Omera/releases/tag/v1.1.0) was published
on 2026-12-25 at 07:52:21 UTC. Its annotated tag points at
`e298a384d4954293660094ac218b1f9f2cfafdb6`, the `main` merge of the release PR
#544. [Release run 51748574353](https://github.com/BerryUIKI/Omera/actions/runs/51748574353)
passed all five jobs: `Validate release version and destination`, `Build macOS
(aarch64)`, `Build Linux (x64)`, `Build Windows (x64)` and `Publish release`.
Normal CI passed on the release branch and on the merged `main` commit.

The public release is stable, not a draft or prerelease, and is what
`releases/latest` resolves to. It carries 18 assets: seven signed installer
packages, each with an adjacent `.minisig` — Windows NSIS `x64-setup.exe` and
`x64_en-US.msi`, macOS aarch64 `Omera_1.1.0_aarch64.dmg` and the renamed
`Omera_macOS_aarch64.dmg`, and Linux x64 AppImage, DEB and RPM — plus
`Omera_aarch64.app.tar.gz`, and the capture extension assets
`omera-capture.zip`, `omera-capture-0.9.0.zip` and `omera-capture.zip.sha256`.
Publication ran the same streaming verifier as the application over every
supported installer before promotion, and the seven-language release notes from
`src/i18n/locales/release-notes.json` are the published release body.

This receipt confirms public asset inventory and a green signed publication run.
It is not a new downloaded-byte verification. Installed-update acceptance for
1.0.0 → 1.1.0 is still unrecorded on every platform and is recorded in
[VALIDATION_STATUS.md](VALIDATION_STATUS.md) when the owner reports it.

## v1.1.0 release preparation — 2026-12-25

The CLI and MCP release. The [CLI/MCP RFC](CLI_MCP_RFC.md) (v6, accepted and
frozen on 2026-12-25) ships as a separate `omera-cli` binary and stdio MCP
server that open the same `omera.db`; the desktop app gains the coherence
monitor, library lock classes and operation-journal recovery the RFC depends on,
plus the missing-media album, the SigLIP 2 semantic search path and gallery,
file-operation and search fixes.

- **Version.** `package.json`, `Cargo.toml` (`[workspace.package]`),
  `src-tauri/tauri.conf.json` and `Cargo.lock` are synchronized at `1.1.0`, and
  the seven-language release notes are authored in
  `src/i18n/locales/release-notes.json`.
- **Schema.** v21 → v30, all additive: CLI/MCP foundation identities, jobs and
  plans (v24–v25), library root mappings and Git LFS storage state (v26), asset
  relations (v27), version groups (v28), project assets (v29) and character
  taxonomy (v30). Existing rows are preserved; the migration runs on first open.
- **Channel.** A normal release with `--draft=false`, never a prerelease.
- **Desktop trust.** No change to the signing trust, installer identity or
  macOS entitlements. The `network.server` entitlement and its receipt apply as
  recorded under v1.0.0.
- **Extension assets.** `omera-capture.zip`, `omera-capture-0.9.0.zip` and their
  SHA-256 sums keep the extension bundle's own 0.9.0 file names and are
  published beside the 1.1.0 installers outside the installer signing path.
- **CLI binary.** `omera-cli` is built from the workspace but is not bundled by
  the desktop installer in this release; see [CLI.md](CLI.md).

Acceptance for this tag begins a new ledger line: 1.0.0 → 1.1.0 has no record on
any platform yet, and it is recorded in
[VALIDATION_STATUS.md](VALIDATION_STATUS.md) when the owner reports it.

## v1.0.0 release preparation — 2026-12-13

**The train shipped as 0.8.0 → 1.0.0.** 0.9.0 was not cut. It carried one
scope item, *reference to generation*, and that item was not built: no code path
takes a reference through to a generated output beyond the 0.8.0
reference-to-ComfyUI upload. Publishing a tag with no content would have added a
install-step to the ledger without testing anything new, so 1.0.0 follows 0.8.0
directly and *reference to generation* moves to the post-1.0 roadmap
([ROADMAP.md](ROADMAP.md) Milestone 22).

What this changes in the contract above:

- **The ledger is two transitions, not three.** Acceptance is recorded for
  0.7.1 → 0.8.0 and 0.8.0 → 1.0.0; the 0.8.0 → 1.0.0 step is itself the
  skipped-version transition the contract asked for, because no 0.9.0 exists
  between them. A client that never installed 0.8.0 exercises 0.7.1 → 1.0.0.
- **The entitlement receipt moves to 1.0.0.** The `network.server` receipt that
  the section above assigned to a notarized 0.9.0 DMG is recorded, when it is
  recorded, against the 1.0.0 DMG. The entitlement itself is unchanged and the
  listener is still off by default.
- **Extension assets keep the 0.9.0 file names.** `omera-capture-0.9.0.zip` is
  the extension bundle's own versioned name, set by
  `scripts/package-extension.mjs`, and it does not track the application
  version. It is published beside the 1.0.0 installers by the same
  publish-release step, still outside the installer signing path.

- **Version.** `package.json`, `Cargo.toml` (`[workspace.package]`),
  `src-tauri/tauri.conf.json` and `Cargo.lock` are synchronized at `1.0.0`, and
  the seven-language release notes are authored in
  `src/i18n/locales/release-notes.json`.
- **Schema.** No migration in this release. The database stays at v21, the
  version 0.8.0 introduced.
- **Channel.** A normal release with `--draft=false`, never a prerelease.

Acceptance for this tag begins a new ledger line: 0.8.0 → 1.0.0 has no record on
any platform yet, and 0.7.1 → 0.8.0 is still unrecorded.

## v0.7.0 published release receipt — recorded 2026-12-13

[v0.7.0](https://github.com/BerryUIKI/Omera/releases/tag/v0.7.0) was published
on 2026-12-08 at 17:45:54 UTC. Its annotated tag points at
`682153712d78fdcd03e6523d7aade62beb6bbb39`, the `main` merge of the
`dev` release PR. [Release run 48115558068](https://github.com/BerryUIKI/Omera/actions/runs/48115558068)
passed all five jobs: `Validate release version and destination`, `Build macOS
(aarch64)`, `Build Windows (x64)`, `Build Linux (x64)` and `Publish release`.
Normal CI also passed on that `main` commit.

The public release is stable, not a draft or prerelease. It carries eight
release assets: seven signed installer packages, each with an adjacent
`.minisig` — Windows NSIS `x64-setup.exe` and `x64_en-US.msi`, macOS aarch64
`Omera_0.7.0_aarch64.dmg` and the renamed `Omera_macOS_aarch64.dmg`, and Linux
x64 AppImage, DEB and RPM — plus `Omera_aarch64.app.tar.gz`. That last file is
Tauri's default bundle byproduct and has no adjacent signature; nothing in the
release workflow signs it, and the application's macOS asset selection resolves
the signed DMG first, so it is not an update path. Publication ran the same
streaming verifier as the application over every supported installer before
promotion.

This receipt confirms public asset inventory and a green signed publication run.
It is not a new downloaded-byte verification. The installed-upgrade acceptance
recorded at the top of this file supersedes the deferral that was in force when
this release was published; at publication time no installed application had
been qualified. v0.5.2 → v0.6.0, v0.6.0 → v0.7.0 and the skipped
v0.5.2 → v0.7.0 transition were executable against published stable
releases; publishing v0.7.0 did not itself qualify any of them.

## v0.7.0 release preparation — historical, 2026-12-08

The v0.7.0 candidate was the video motion score plus its filter, the resolution
and codec facets, and completion-driven local ComfyUI indexing. Those are user
features, so the repository's minor-version rule selected v0.7.0. The three
manifests, `Cargo.lock`, the English changelog section and the seven localized
release-note entries were synchronized at that version on the preparation branch,
and publication used those values unchanged.

## v0.6.0 published release — 2026-11-04 receipt

[v0.6.0](https://github.com/BerryUIKI/Omera/releases/tag/v0.6.0) was published
on 2026-11-03 at 08:29:35 UTC from `8bdd80eec33569725e083e2921fca9e336e45ace`.
The public release contains Windows EXE/MSI, macOS aarch64 DMG and Linux x64
AppImage/DEB/RPM, each with an adjacent `.minisig`. This receipt confirms public
asset inventory, not a new downloaded-byte signature or native installation test.
The release is stable, not a draft or prerelease. #436 integrated the release;
#437 reconciled release ancestry into `dev` without changing application sources.

The preparation notes below are historical and describe the state before v0.6.0
was published. At that time #256 was open because native installed-upgrade
acceptance was incomplete; it closed on 2026-12-13 as recorded at the top of
this file.

## v0.6.0 ComfyUI studio release preparation — historical, 2026-11-03

Continue delivery under the owner's delegated release scheduling and continuation
request. The latest stable release is v0.5.2. The new node viewer, live queue and
Prompt Diff are user features, so the repository's minor-version rule selects
v0.6.0. Synchronize the three manifests, workspace lockfile, English changelog and
all seven authored release-note translations through a preparation PR to `dev`.
Then open the release integration PR from `dev` to `main`, preserving small
commits and the required approving review. Do not bypass branch protection.

The functional baseline is `dev` at `2da8f6d`. All three platforms passed CI.
The pre-versioning Windows NSIS qualification at source
`8d57b5677701d4de06fecf8ce11a23a624db8543` measured 17,899,220 bytes
(17.07 MiB), 126,005 bytes above published v0.5.2. Its
[non-publishing receipt](https://github.com/BerryUIKI/Omera/actions/runs/41588327512)
does not qualify the versioned, signed v0.6.0 installers. Candidate signing,
production macOS notarization/Gatekeeper, final installer-size budgets and
downloaded-byte verification must pass against this release candidate.

Schema, identity, update trust, native inference dependencies and the Windows
runtime floor are unchanged. ComfyUI testing remains limited to local protocol
fixtures as requested. Retain the owner's deferred installed-update testing
decision, disclose the incomplete native platform matrix in every release-note
language. Do not run a real installer or personal ComfyUI
instance as part of these automated release checks. Existing published assets
remain immutable.

Release ancestry reconciliation: merge published `main` at `68c799b` into the
candidate based on `dev` at `7d0e7ba`. Reviewed overlaps retain the complete
v0.6.0 candidate, including the prior GUI, release-note catalogs and update tests.
The reconciliation merge's Git tree is identical to `7d0e7ba`; this follow-up
receipt is the only subsequent file change. Application sources, manifests,
lockfile, catalog content and IPC stay byte-identical to the qualified candidate.

## Owner-approved v0.5.1 patch release — 2026-10-30

The owner authorized a PR to `dev`, version verification, and the release
process for the direct-update fix. The latest published stable release and all
three manifests were v0.5.0; v0.5.1 is the next patch version. Synchronize the
workspace lockfile and preserve the small implementation commits. Merge into
`dev`, then open the release integration PR from `dev` to release-only `main`.
Keep the required approving review on `main`; this authorization does not bypass
branch protection or the production signing/notarization/publication gates.

Retain the deferred native testing decision and disclose the pending installed
matrix in the changelog. Candidate CI, signed installer artifacts, and production
macOS qualification must be associated with this candidate; prior-version build
evidence does not qualify v0.5.1. No tag or release exists until approved release
integration completes. Do not change or replace v0.5.0 published assets.

## Direct Windows updates

The update dialog's **Update Now** action downloads the selected Windows
installer, verifies it and immediately requests installation. The backend checks
the signature again before launching. NSIS uses `/P /UPDATE /R` by default to
show progress without the setup wizard, skip the previous NSIS uninstaller,
preserve shortcuts and reopen Omera on success. The dialog always uses this
progress-only mode, without an installer-mode checkbox. The legacy IPC option
can still select `/S`; it is not the dialog's default. MSI uses `/i /norestart`,
`/passive` (or `/quiet` for explicit legacy callers), and
`AUTOLAUNCHAPP=True`. See the pinned [Tauri installer source](https://github.com/tauri-apps/tauri/blob/tauri-cli-v2.11.4/crates/tauri-bundler/src/bundle/windows/nsis/installer.nsi)
and the [updater launch configuration](https://github.com/tauri-apps/plugins-workspace/blob/v2/plugins/updater/src/config.rs).

Reopening the dialog or repeating an action during download/launch cannot start
another operation or discard its state. Download/verification failures allow a
fresh download; launch failures retain the verified package for an install retry.
The app exits only after a successful process spawn. An installer failure after
that handoff is outside the dialog's error reporting. No application-data cleanup
is part of this path. macOS/Linux retain their explicit installer handoffs.

The no-uninstall NSIS behavior applies to NSIS-to-NSIS upgrades. Tauri still
performs its installer-managed transition when switching from MSI to NSIS;
cross-format transitions are not qualified by command-plan or component tests.
Installed-version, data-preservation and restart acceptance still require the
disposable-profile matrix below. These changes do not publish a release or
retrofit the new updater into already installed older builds.

Automated validation on Windows (2026-10-30): `pnpm run build`,
`pnpm run test:stack` (318 passing tests), `pnpm run test:memory`,
`pnpm run bench:scroll`, `cargo fmt --check`,
`cargo clippy --workspace -- -D warnings`, `cargo test --workspace`, and
`node scripts/generate-ipc-reference.mjs --check` all passed. The component
regressions cover one-click ordering, progress, duplicate actions, reopen during
download, signature/download rejection, launch retry, and macOS/Linux handoffs.
No real application installer was executed for this change.

## Trust and custody

Release notes follow [RELEASE_NOTES.md](RELEASE_NOTES.md): the dialog selects the
current application language and renders safe Markdown. CI and publication
preflight require all seven translations. This changes presentation of the
existing release body, without adding IPC commands, networking, or trust bypasses.

The custom updater accepts official HTTPS GitHub release assets only. Each
installer requires an adjacent `<asset-name>.minisig` containing plain Minisign
text. The app verifies the downloaded bytes and verifies them again before launch.
Missing trust, missing signatures, invalid signatures and changed bytes fail closed.
The update dialog retains its browser download and official release-page actions.

Update networking uses a shared native HTTPS-only client with bounded connection
and request timeouts. Explicit `HTTPS_PROXY` / `ALL_PROXY` / `HTTP_PROXY` environment
settings (including lowercase variants) take precedence over the current-user
Windows manual proxy. Windows `ProxyEnable` and `ProxyServer` are re-read for each
operation; both a single server and per-protocol `https=host:port` are supported.
PAC/WPAD discovery, proxy bypass lists and OS proxy discovery on macOS/Linux are
not implemented by this client. Those configurations require an explicit proxy
environment variable or the browser download action. Never log proxy credentials.
Proxy routing does not weaken HTTPS enforcement or either signature check.

Release discovery runs through `fetch_update_metadata` on a blocking worker, so
WebView CSP and cross-origin rules cannot block either the GitHub API or latest-tag
redirect fallback. The command accepts only a fallback flag, never an arbitrary URL.
For an explicit real-network probe with the current user's proxy configuration,
run `cargo test -p omera --lib live_official_update_endpoints -- --ignored --nocapture`.
Normal tests use local response/redirect fixtures and do not contact GitHub.

Release builds must embed `OMERA_UPDATE_PUBLIC_KEY`, the raw base64 public-key
line accepted by `minisign-verify`. `BERRY_UPDATE_PUBLIC_KEY` remains a legacy
build fallback. Preserve an established key when available; rotation requires a
separate reviewed trust transition. Older installations without embedded trust
need a manual first upgrade; fetching a public key at runtime is prohibited.

Use repository variable `OMERA_UPDATE_PUBLIC_KEY` and encrypted repository secrets
`OMERA_UPDATE_SIGNING_KEY` and `OMERA_UPDATE_SIGNING_PASSWORD`. The private key uses
the Tauri CLI's encoded encrypted-key format. Never commit private keys, passwords,
or generated secret logs. A local recovery copy, if provisioned, lives outside the
checkout with owner-only access and a password protected by the owner's OS account.
Normal CI tests use a disposable test key, never the release private key.

On 2026-10-11, no established update trust was present in the repository variables,
secret names, checkout or build environment. A new encrypted key was provisioned
after a signing probe passed the production streaming verifier. The reviewed
public key is `src-tauri/update-public-key.txt`; repository signing inputs must
match it verbatim, without surrounding whitespace: Rust embeds that build input
without trimming it. The recovery directory is `%USERPROFILE%/.codex/signing/omera-update-20261011`,
restricted to its owner. Its password is protected with Windows DPAPI for that
account. Recovery requires that account and its profile; arrange an independently
protected maintainer recovery copy before release qualification. This establishes
initial trust and does not rotate a previously trusted installed application.

`cargo build -p omera --bin verify-update` builds the CLI that shares the app's
verifier. `node scripts/update-signing.mjs check` validates inputs; `preflight`
signs and verifies a disposable custody probe. `sign-bundle <directory>` signs
supported installer files, excluding `.app` internals; `sign <asset>...` handles
renamed final assets. Inventory is bounded to root files and the six known bundle
format directories; application/staging internals are excluded. Symlinked published
installers or format directories are rejected. `verify <asset>...` needs public trust only. Set
`OMERA_UPDATE_VERIFIER` when the CLI lives outside `target/debug`.

`node scripts/test-update-signing.mjs` exercises a disposable encrypted key and
an artifact larger than three streaming buffers. CI runs it on all three OSes;
the release key is never supplied to normal PR tests.

The separate `Signed installer artifact checks` workflow builds actual packages
with embedded public trust, signs them and verifies their bytes. It runs manually
or for an internal PR changing that workflow; fork PRs cannot use signing secrets.
It stores installers as short-lived Actions artifacts and cannot publish releases.
These are engineering test packages. Its macOS DMG lacks the release workflow's
Developer ID/notarization steps and must not be distributed as a production release.

For the production macOS signing gate, dispatch `Release Build & Publish` from the
reviewed candidate with `qualification_only: true` and leave `tag_name` empty.
This is the default for manual dispatch. It checks manifest agreement and runs
the same Developer ID, notarization, stapling, mounted-app and Gatekeeper steps as
publication. The build action receives neither a release tag nor a GitHub token;
release uploads, Windows/Linux release jobs and publication are disabled. It signs
the final DMG with the pinned update key and preserves the DMG/signature as a
seven-day Actions artifact. It does not create a tag or release.
The shared `release-update-assets.mjs qualify <target> [canonical-dmg]` command
uses the same final-file inventory, naming, signing and streaming verification as
release upload, with no GitHub API calls or release credentials.

The build-only behavior is supported by
[tauri-action's upload guard](https://github.com/tauri-apps/tauri-action/blob/v0/src/index.ts):
without a release ID or tag, it skips release creation/uploads. Keep that guard
and the workflow's publication conditions intact. Passing this gate still does
not establish installed-to-next-version acceptance or approve distribution.

## omera-cli release archives — prepared 2026-12-27

`omera-cli` is not an installer and is not bundled by the desktop installer.
From the next release it ships as three archives beside the installers:
`omera-cli-<version>-windows-x64.zip`, `omera-cli-<version>-macos-aarch64.zip`
and `omera-cli-<version>-linux-x64.zip`. Each holds the binary (the executable
bit is set on Unix) and `LICENSE`.

- **Signing.** Each platform build job builds the CLI for its target, runs
  `node scripts/package-cli.mjs --upload --target <triple>`, and the archive is
  signed with the same pinned update key through `signReleaseFiles`. The
  `.minisig` is uploaded beside the archive to the draft release. Archives are
  never passed to `release-update-assets.mjs`; the publication gate downloads
  the draft and runs `package-cli.mjs --verify`, which requires all three
  archives and their signatures and verifies them with `verify-update`.
- **Version.** Packaging runs `omera-cli --json --version` and refuses a binary
  that does not report the workspace version.
- **Qualification.** A `qualification_only` macOS dispatch builds the CLI and
  runs `package-cli.mjs --check` without release credentials; it does not sign
  or upload. CI builds the workspace CLI and runs the packaging check on all
  three platforms.
- **Trust.** The archives use the existing update key; no trust rotation or
  new signing input is introduced. The release notes must list the three
  archive names; the publication job rejects a generated body that omits any
  of them.

## Signing and publication

Before any publication build or release mutation, require the requested tag to match all three
version manifests. The tag must already exist, resolve to the checked-out commit,
and be included in `main`; a development checkout cannot create a release tag as a
side effect. Existing published releases are immutable: retries may resume only
an absent release or a draft. Authentication, network and unexpected API failures
must block the run rather than be treated as an absent release.

Serialize runs for the same tag without canceling an active publication. Recheck
draft status immediately before signed uploads and promotion. These checks prepare
the release path; they do not authorize creating tags, integrating into `main`, or
publishing a release. Installed-platform qualification remains required below.

`node scripts/release-preflight.mjs check` performs the read-only tag/version,
`main` ancestry and release-state checks using authenticated GitHub API reads.
`draft` requires an existing draft for upload/promotion. To publish an approved,
qualified release, explicitly set `qualification_only: false`, select its existing
tag and run from that exact commit. The form has no default release tag. Tag-push
runs use the publication path and must pass the complete preflight.

Validate trust inputs before building. Sign final installer bytes only, after
macOS signing, notarization, stapling and any renaming. Convert the Tauri CLI's
encoded `.sig` output to plain `.minisig`; these formats are not interchangeable.
Independently verify every result with the same streaming verifier as the app.
Upload each installer and its exact adjacent signature together to the draft.
Before promotion, download and verify the draft's supported installer assets;
require Windows x64, macOS aarch64 and Linux x64 coverage. An incomplete or altered
draft must remain unpublished. Preserve existing Developer ID/Gatekeeper gates.

The release workflow validates the pinned variable and proves key custody before
bundling. Windows/Linux installers and both final macOS DMG names receive exact
adjacent signatures. The publication job downloads the draft, requires the three
primary platform installers and verifies every supported installer, including
secondary MSI/DEB/RPM assets. Missing or wrong signatures block promotion. Do not
modify a published asset after signing. Run qualification before invoking release
publication; the qualification workflow is the non-publishing test path.

## Qualification and completion

Keep separate evidence for signing fixtures, actual platform artifacts and installed
application updates. Test valid, missing, malformed, wrong-key and modified-file
cases. Signing tests must exercise real Minisign output through the production
verifier, including files spanning several read buffers.

#256 closed on 2026-12-13 on the owner's installed-upgrade report recorded at
the top of this file: a trusted installed version updating to a subsequent
signed version on Windows x64, macOS aarch64 and Linux x64, on both the adjacent
and the skipped-version path. That report did not itemise the negative cases,
credential-store preservation or a per-platform restart-and-reopen check; those
stay unrecorded. Run this section against a future candidate if any of them
becomes a release gate again.

### Installed-version qualification procedure

Use disposable OS accounts and a synthetic library, keeping ordinary user data
outside the test. Record both package versions, build commits, OS/architecture,
artifact hashes, signature verification, and observed application behavior.

1. Manually install the first build containing the reviewed trust key. Confirm
   library records, saved preferences and legacy discovery/import with fixtures.
2. From that installed application, discover a subsequent signed official release,
   download it, and complete the platform installation flow. Confirm the displayed
   new version after reopening and the same library/configuration/credential access.
3. Use controlled fixtures for missing signatures, altered installers and wrong-key
   signatures, including disposable staged-file tampering before installation.
   Confirm installation is blocked and the manual release-page action remains usable.
   Do not publish malformed or tampered packages as public release assets.
4. Verify Windows shortcuts/uninstall registration, macOS Developer ID/notarization
   and Gatekeeper, and Linux AppImage/package behavior. Record staged restore and
   legacy-source retention separately. Never clean up original data during testing.

This procedure needs two versioned signed releases and Windows/macOS/Linux test
environments. The current artifact-check workflow builds one repository version
and does not exercise the installed application's release discovery or next-update
path. No production or prerelease publication was performed by this remediation.
Current application discovery uses GitHub's stable `releases/latest` endpoint;
a draft or prerelease alone does not exercise that discovery path. Keep the
installed-update and publication decisions explicit when planning the next stage.

### Production macOS signing evidence — 2026-10-12

[Qualification run 38159904889](https://github.com/BerryUIKI/Omera/actions/runs/38159904889)
at `b01e9c233c59b748e3168977a424824d417630e0` passed Developer ID certificate
validation, signing, app/DMG notarization, stapling, mounted-app verification,
Gatekeeper and final update signing/streaming verification. Release uploads and
publication were skipped; before/after API snapshots confirmed existing release
assets and tags were unchanged. The downloaded canonical DMG also passed the
production streaming verifier locally.

The retained Omera 0.4.3 `Omera_macOS_aarch64.dmg` is 18,640,094 bytes, with SHA-256
`a7169b70e37ccddb3ed72085a2308102bcb2ba9b5b90f140e592aa338cea8f00`.
It is a short-lived qualification artifact, not a published successor or evidence
of an installed application's next-version upgrade. Superseded by the #256
closure recorded at the top of this file.

### Deferred native qualification — 2026-10-12

The owner identified this device as Windows 11 x64 and will handle native macOS
and Linux testing. They then requested that update testing be skipped for now,
with Windows Sandbox setup deferred. No disposable account or Sandbox was created,
and no test installer was executed against the existing Windows installation or
library. Resume native testing only when a disposable environment is available.

A local Windows NSIS 0.4.4 test successor was built from the isolated fixture
revision `0f61a82`, with the reviewed embedded trust. Its resource version is
0.4.4; the 17,528,830-byte installer passed production signature verification.
SHA-256: `b61db56fc69cd74765529ce87c7ca1e1b7038c0abfcc25c55f5dc6a461ee2000`.
The fixture version is not a release approval and must not be merged into `dev`
or `main`. Verified 0.4.3 baseline installers, the Windows successor, synthetic
media and a qualification checklist were retained locally for a later handoff.

Successor [artifact run 38162255683](https://github.com/BerryUIKI/Omera/actions/runs/38162255683)
and [production macOS run 38162261453](https://github.com/BerryUIKI/Omera/actions/runs/38162261453)
used fixture revision `b62b244d50f0ee9ef6d6c25fab7fffe4592f90ee`. Cancellation was
requested following the owner's deferral. Partial artifact results do not qualify
the successor's full platform matrix, notarization or installed-update behavior.
The earlier completed production macOS evidence above remains valid for its 0.4.3
artifact. No successor release was published; #256's installed and official stable
discovery/download/install acceptance remains outstanding.

### Windows Sandbox qualification resumed — 2026-10-12

The owner enabled Windows Sandbox and authorized resuming the Windows test.
Use the retained signed 0.4.3 and 0.4.4 NSIS installers inside its disposable
guest profile, with only the four synthetic media fixtures transferred from the
host. Record fresh-install behavior, displayed versions, saved library/preferences,
upgrade/restart behavior and shortcut/uninstall registration. No host Omera
installation, personal library or signing credentials belong in the guest.

Record results after observing the installed applications. A local NSIS upgrade
did not qualify the official stable discovery/download/install path; #256 remained
open for that acceptance and the owner-run macOS/Linux installed matrix. Do not
publish a successor or integrate the fixture version as part of this test.

### Windows clean-profile startup failure — 2026-10-12

The 0.4.3 NSIS baseline installed successfully in Windows Sandbox under
`WDAGUtilityAccount`, including WebView2, Start Menu integration, an uninstaller
and the selected desktop shortcut. Launching the installed application failed
before first paint: Windows reported that `MSVCP140_1.dll` was not found.
No synthetic library or preferences could be created, so the 0.4.3-to-0.4.4
preservation test has not passed. Do not treat installer completion as app startup
qualification or provision a runtime silently and omit this failure.

Prioritize Windows runtime packaging before retrying the installed matrix. Keep
the original signed fixtures intact; record repaired package sources and hashes
separately. Native startup must work on a clean profile without development tools.

The owner requires system prerequisite detection and assisted installation,
instead of embedding runtime DLLs. Detect a compatible x64 Visual C++ runtime
during setup; when missing, explain the dependency and open Microsoft's official
download page on request. The user installs the x64 redistributable through its
standard license/elevation flow, then returns to setup. Recheck the runtime before
installing Omera; do not execute a downloaded file or bypass consent on the user's
behalf. Cancellation or failed runtime installation must leave the existing
application intact. Silent setup must report the unmet prerequisite instead of
opening an unexpected browser or interactive installer.
MSI must also reject an unmet prerequisite with actionable official guidance;
never start a nested MSI prerequisite transaction. Microsoft recommends
[central runtime deployment for independent servicing](https://learn.microsoft.com/en-us/cpp/windows/deployment-in-visual-cpp).

### Owner-approved 0.4.4 release plan — 2026-10-12

The owner subsequently authorized a fresh version bump to 0.4.4, integration
through `dev` into release-only `main`, and a public GitHub release with installers
after the system prerequisite fixes. The owner will run further native tests.
This decision supersedes the earlier publication deferral and the native-matrix
ordering in the roadmap for this release only. It does not qualify an installed
update or close #256 (closed 2026-12-13). Keep the historical fixture branch separate from the release.

Require automated regression checks, actual Windows installer compilation and
the production signing/notarization/publication gates before publication. Release
notes must disclose the pending installed-update matrix. NSIS guides interactive
users to Microsoft's official runtime page and rechecks before continuing; silent
and passive setup stop before replacing the existing app. MSI must stop before
the installation transaction and permit uninstall even if the runtime is absent.

### Installer prerequisite implementation checks — 2026-10-12

Windows builds derive their minimum four-part runtime version from the selected
MSVC redistributable's Microsoft-signed file metadata. Setup checks the system
x64 registration and seven native System32 runtime files against that minimum.
NSIS messages come from all seven application locales. MSI's existing English
package uses the English prerequisite guidance from the same locale source.
Neither package carries app-local Visual C++ DLLs or executes a runtime installer.

Both actual Tauri NSIS and MSI debug packages compiled locally. Compiled NSIS
fixtures exercise compatible runtime continuation and silent/passive unmet-runtime
rejection (1603) before a marker section. Compiled MSI fixtures execute only
AppSearch in a Windows Installer safe session: compatible and unmet version
results, action ordering before the transaction, and uninstall exemption pass.
The actual MSI package also passed those safe-session checks against the host's
compatible runtime. These checks do not qualify native app startup, library
preservation or official release discovery; the Sandbox startup failure remains
the latest installed-app evidence until the owner runs the repaired release.

### Release branch reconciliation — 2026-10-12

The 0.4.4 release PR exposed two conflicts with main-only historical PR #187.
All of its AutoTagModal contrast improvements and NSIS shortcut cleanup were
already present in `dev`; preserve them together with the newer batch progress
styles. Its PreviewPane theme assertions refer to a component removed from the
current application. Retain the current AutoTagModal and InspectorPane theme
coverage instead of restoring obsolete assertions. The reconciled application
and test sources are byte-equivalent to the approved `dev` candidate; the merge
records the existing release history without rewriting it.

### Latest owner testing decision — 2026-10-12

The owner postponed further Windows Sandbox tests and reported that automatic
updates were already tested with no issues. Record this as owner-reported success;
the precise platform, old/new versions and exercised stages have not yet been
provided. Do not repeat the deferred Sandbox test or infer full platform coverage.
Continue the approved 0.4.4 release and its automated/package-signing gates.

### Installed x64 runtime warning diagnosis — 2026-10-12

The owner reported that setup still requested Visual C++ despite an installed
x64 runtime. Both host registry views report `14.50.35719.0`, and all seven
native System32 runtime files have that version. The owner's downloaded
`Omera_0.4.4_x64-setup.exe` embeds a minimum of `14.51.36247.0`. The runtime is
present but older than this package's requirement; this observation does not
justify lowering the minimum or requiring end users to install developer tools.

NSIS now distinguishes absent registration, an outdated file (with filename and
detected version), and a missing/unreadable file. The required minimum remains
visible on the page and in retry errors. NSIS and MSI both discover x64 runtime
registration in either registry view while still validating native x64 files.
All seven locales identify Microsoft Visual C++ v14 Redistributable (x64).
The explicit download link opens Microsoft's official x64 runtime permalink;
setup never launches the downloaded installer. Build Tools and the Windows SDK
remain source-build requirements rather than packaged-app prerequisites.

Compiled NSIS fixtures now test the host's actual runtime version, equality at
the minimum, a newer required version, and an impossible minimum. They verify
the detected version in diagnostics, continuation for compatible files, and
silent/passive rejection before the marker section. MSI fixtures cover the same
version boundaries using AppSearch-only safe sessions, transaction ordering and
the uninstall exemption. No host application was installed or replaced during
these checks.

The owner also requested system-language defaults with an explicit language
choice. The NSIS EXE now enables Tauri's language selector for English,
Simplified Chinese, Traditional Chinese, Japanese, German, French and Spanish.
Windows UI language is the initial default, with English as the fallback;
the user's choice applies before the runtime prerequisite page is displayed.
The selector title and prompt are localized too. Silent/passive updates skip
the dialog and reuse the saved installer language when present. The NSIS
language macro is adapted narrowly to suppress Tauri's passive-mode dialog;
keep this adaptation compatible when upgrading the bundled NSIS/Tauri tooling.

Validation of this follow-up on Windows: frontend build, all 266 frontend
regressions, `cargo fmt --check`, Clippy with denied warnings, and all 385 Rust
tests passed. The NSIS fixture checks all seven localized diagnostics and
silent/passive rejection without a language-dialog timeout. Actual Tauri debug
EXE/MSI packages compiled; the generated NSIS script enables the selector and
all seven languages, and the actual MSI passed AppSearch-only safe-session
checks. These are local packaging/fixture checks, not a new published release
or installed-update qualification.

### Dependency-based Windows runtime floor — 2026-10-12

The owner requested a lower requirement based on what can run the application.
This supersedes the earlier build-machine redistributable metadata rule.
[ONNX Runtime documents Visual C++ 2019](https://onnxruntime.ai/docs/install/)
as its Windows requirement; Microsoft's version table lists the serviced VS 2019
runtime as `14.29.30157`. New packages now use the fixed x64 floor
`14.29.30157.0` from `windows/runtime-requirements.json`, shared by NSIS and MSI.
Only `msvcp140`, `msvcp140_1`, `vcruntime140`, and `vcruntime140_1` are required;
the three unrelated optional CRT DLL checks are removed. Runtime discovery,
multilingual guidance and silent/passive install safeguards remain in place.

The signed Microsoft 2019 redistributable was downloaded and extracted into an
ignored fixture directory without installing it or changing system files.
The published 0.4.4 executable and local debug executable each import 206 CRT
functions; every import exists in the baseline exports. The new `runtime-smoke`
example uses the same ONNX dependency as Omera and passed synthetic Identity
inference with four intra-op threads. Its module-path output confirms that all
four loaded runtime DLLs came from the isolated `14.29.30157.0` fixture rather
than the host's `14.50` runtime. This is the documented and locally verified
minimum; older, unqualified runtime versions are not claimed compatible.

Previously downloaded installers retain their embedded `14.51` requirement;
this source change requires a new package. See [RELEASING.md](RELEASING.md) for
the native dependency/toolchain requalification rule. CRT fixture DLLs are not
bundled with the application and no host application was installed or replaced.

Follow-up checks passed: frontend build, all 266 frontend regressions,
formatting, Clippy across all workspace targets with denied warnings, and all
385 Rust tests. Actual debug EXE/MSI installers were repackaged; the EXE header
contains `14.29.30157.0`, and the MSI passed its AppSearch-only safe-session
checks. This follow-up has not published or replaced release assets.

### Owner-approved 0.4.5 patch release — 2026-10-12

The owner authorized a patch-version bump and publication of the runtime
detection and multilingual installer fixes. Prepare 0.4.5 through `dev` into
release-only `main`, preserving the existing commits and signing trust. This
extends the owner's release authorization to this successor while retaining
the deferred Windows Sandbox decision and pending installed-update matrix.
It did not close #256 on its own; that closure rests on the owner's report recorded at the top of this file.

Require automated regressions, actual Windows installer compilation, baseline
CRT import/inference qualification and the existing production signing,
notarization and downloaded-asset verification gates. Release notes disclose
the pending native acceptance. Do not overwrite the published 0.4.4 packages.

### v0.4.7 release preparation — 2026-10-15

The owner requested work on releasing v0.4.7 after the workbench and language
bundle changes merged into `dev`. Prepare synchronized version manifests,
release notes and the release integration PR while preserving small commits.
The pinned update trust, installer identity, runtime floor and legacy import
contract are unchanged. Keep the v0.4.6 assets immutable.

Run candidate CI and the non-publishing signed installer and production macOS
qualification workflows. Record their exact source revision and results before
publication; prior-version package checks do not qualify this candidate. The
native installed WebView/media/gallery and complete installed-update acceptance
remain incomplete and are disclosed in the release notes. No new installed
acceptance or issue closure is implied by this preparation. `main` requires one
approving review before the release PR can merge.

### Owner-approved v0.4.8 updater patch — 2026-10-16

The owner authorized a patch-version increment and publication of the native
update/proxy fix, with integration and compilation directly on `main`. Preserve
the three tested fix commits and reuse their completed regression evidence.
Run the existing production release build, signing, notarization and downloaded
asset verification gates once; no separate qualification rerun is requested.
Existing published releases stay immutable and installed-platform acceptance
remains incomplete. This approval is specific to this patch release and does not
change the general `dev` integration policy.
