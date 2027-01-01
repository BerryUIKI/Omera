# 🚀 Releasing & Packaging Guide

## Omera transition release gate

The target product is Omera, identifier `com.berryuiki.omera`, canonical repository [BerryUIKI/Omera](https://github.com/BerryUIKI/Omera), binary `omera`, and asset prefix `Omera_`. Historical naming examples below must be migrated in lockstep with release workflows; they are not the new release contract.

Before publishing, follow [OMERA_MIGRATION.md](OMERA_MIGRATION.md). Verify migration to `omera.db`, `omera_*` settings and the Omera credential service; platform installer replacement; signed OS/architecture-specific updates; and the subsequent Omera update. Test upgrades that skip intermediate releases. Keep legacy data until validated migration and explicit cleanup confirmation. Never reset application/schema versions or publish an unverified rename build.

The repository is trunk-based: branches start from and target `main`, and a release is a tag on `main`. Signing key provisioning and actual installer upgrade tests are release gates. [v1.1.1](https://github.com/BerryUIKI/Omera/releases/tag/v1.1.1) is the latest published release (2026-12-26) with signed Windows, macOS and Linux assets, following v1.1.0 (2026-12-25), v1.0.0 (2026-12-13), v0.8.0, v0.7.1, v0.7.0, v0.6.0 and v0.5.2; its receipt is recorded in [SIGNED_UPDATES.md](SIGNED_UPDATES.md). The installed-update matrix up to v0.7.1 closed under [#256](https://github.com/BerryUIKI/Omera/issues/256) on 2026-12-13 on the owner's report of installed updates on all three platforms; 0.7.1 → 0.8.0 restarted that ledger, and the per-release rule below applies to every tag on the train. See [SIGNED_UPDATES.md](SIGNED_UPDATES.md). Record candidate package/signing results separately and retain the required approving review on `main`. A changed macOS Bundle ID requires checking provisioning and App Store distribution as a new identity.

### The 1.0 train (0.8.0 → 0.9.0 → 1.0.0)

The 1.0 scope ships as three tags, not one. [SIGNED_UPDATES.md](SIGNED_UPDATES.md) records the contract; [OMERA_1.0_MILESTONE_IMPACT.md](OMERA_1.0_MILESTONE_IMPACT.md) records the milestone mapping. Three points apply to every tag on the train:

- **Never mark 0.8.0 or 0.9.0 as a GitHub prerelease.** The updater resolves `releases/latest`, which excludes prereleases, so a prerelease flag silently removes the release from every installed client and makes the installed-update acceptance path untestable. Describe them as alpha or beta in the release notes instead.
- **The extension zip is not an installer.** `scripts/update-signing.mjs` signs only `.exe/.msi/.dmg/.AppImage/.deb/.rpm`, and `scripts/release-update-assets.mjs` asserts exactly the three platform installers. Upload `omera-capture.zip`, `omera-capture-<version>.zip` and their SHA-256 sums in a separate `Publish release` step.
- **The `omera-cli` archives are not installers either.** `scripts/package-cli.mjs` builds `omera-cli-<version>-windows-x64.zip`, `omera-cli-<version>-macos-aarch64.zip` and `omera-cli-<version>-linux-x64.zip` from the same workspace, signs each with the pinned update key through `signReleaseFiles`, and uploads the archive with its `.minisig` beside it from the platform build job. They never pass through `release-update-assets.mjs`; the publication gate verifies them with `package-cli.mjs --verify`.
- **Installed-update acceptance is per release.** Record 0.7.1 → 0.8.0, 0.8.0 → 0.9.0, 0.9.0 → 1.0.0 and a skipped-version transition on Windows x64, macOS aarch64 and Linux x64 before the next tag, not once before 1.0.0.

This guide describes the release process, versioning conventions, and build artifact management for **Omera**.

---

## 🏷️ Versioning Strategy

Omera adheres strictly to [Semantic Versioning 2.0.0](https://semver.org/):

$$\text{v}\langle\text{MAJOR}\rangle.\langle\text{MINOR}\rangle.\langle\text{PATCH}\rangle$$

- **MAJOR**: Breaking changes to the core architecture or SQLite database schema that require manual intervention.
- **MINOR**: New user features (e.g., new metadata format parsers, new studio layout modules, AI tagging).
- **PATCH**: Bug fixes, performance enhancements, and localization updates.

When preparing a release, update the version number consistently in:
1. `Cargo.toml` (`[workspace.package] version = "X.Y.Z"`)
2. `src-tauri/tauri.conf.json` (`"version": "X.Y.Z"`)
3. `package.json` (`"version": "X.Y.Z"`)
4. `CHANGELOG.md` (Add release date and feature summary under `## [X.Y.Z]`)
5. `src/i18n/locales/release-notes.json` (Add matching release notes in all seven languages; see [RELEASE_NOTES.md](RELEASE_NOTES.md))

Use `node scripts/bump-version.mjs patch` from a clean working tree, refresh
`Cargo.lock` with a workspace Cargo check, and run
`node scripts/bump-version.mjs --check`. Workspace crates inherit the version and
the `Apache-2.0` license; `package.json` declares the same license.
Run `node scripts/generate-release-notes.mjs --check` before integration; CI and
release preflight require a complete localized entry for the current version.

Run the required frontend and Rust checks on the candidate. Merge the preparation
PR into `main` using a merge commit — the repository is trunk-based, so `main` is
both the integration branch and the release branch. Preserve the small commits and
satisfy branch protection, including the approving review required on `main`. Tag
the merged `main` commit only after integration.

---

## 📦 Release Asset Naming Convention

All pre-compiled release assets uploaded to [GitHub Releases](https://github.com/BerryUIKI/Omera/releases) follow the unified naming convention:

$$\text{<AppName>}\_\text{<OS>}\_\text{<Architecture>}.\text{<extension>}$$

### Supported Platforms & Target Binaries

| Platform (OS) | Architecture | Target Triple | Asset File Name |
| :--- | :--- | :--- | :--- |
| **Windows** | x86_64 (64-bit) | `x86_64-pc-windows-msvc` | `Omera_<version>_x64-setup.exe` *(NSIS Setup)* |
| **Windows** | x86_64 (64-bit) | `x86_64-pc-windows-msvc` | `Omera_<version>_x64_en-US.msi` |
| **macOS** | Apple Silicon (ARM64) | `aarch64-apple-darwin` | `Omera_macOS_aarch64.dmg` |
| **Linux** | x86_64 (64-bit) | `x86_64-unknown-linux-gnu` | `Omera_<version>_amd64.AppImage` |
| **Linux** | x86_64 (64-bit) | `x86_64-unknown-linux-gnu` | `Omera_<version>_amd64.deb` |
| **Linux** | x86_64 (64-bit) | `x86_64-unknown-linux-gnu` | `Omera-<version>-1.x86_64.rpm` |
| **Windows** | x86_64 (64-bit) | `x86_64-pc-windows-msvc` | `omera-cli-<version>-windows-x64.zip` |
| **macOS** | Apple Silicon (ARM64) | `aarch64-apple-darwin` | `omera-cli-<version>-macos-aarch64.zip` |
| **Linux** | x86_64 (64-bit) | `x86_64-unknown-linux-gnu` | `omera-cli-<version>-linux-x64.zip` |

Each installer and each `omera-cli` archive has an adjacent `.minisig` signature.
macOS also publishes the versioned DMG and an application archive. The current
release matrix builds Windows x64, macOS Apple Silicon and Linux x64; Intel macOS
and a Windows portable ZIP are not current release outputs. Use the actual assets
listed on the release. The `omera-cli` archives are not bundled by the desktop
installer and are not added to `PATH`; `omera-cli --version` must match the
release tag, and `docs/CLI.md` documents the absolute-path MCP configuration for
each platform.

---

## 🤖 Automated CI/CD Release Workflow

### Windows runtime baseline

New Windows packages declare Visual C++ 2019 x64 `14.29.30157.0` in
`src-tauri/windows/runtime-requirements.json`. NSIS and MSI use this shared
minimum and the four required CRT files. Never derive the floor from the build
machine's newest installed redistributable. This follows
[ONNX Runtime's Windows requirement](https://onnxruntime.ai/docs/install/) and
[Microsoft's serviced Visual C++ 2019 version](https://learn.microsoft.com/en-us/lifecycle/faq/visual-c-faq).

Requalify the baseline when native dependencies or toolchains change. Verify
the final executable's CRT imports against the baseline DLL exports and run
`cargo build -p omera-tagger --example runtime-smoke`. Run that synthetic CPU
inference fixture in an isolated directory containing the four signed baseline
DLLs; its output must confirm those module paths. Keep all baseline DLLs in
ignored test directories and out of application packages. Do not replace a
developer's system runtime for this check. Imported symbols alone do not verify
C++ runtime behavior, which is why the inference fixture is also required.

Releases are automatically built and published across all platforms via GitHub Actions (`.github/workflows/release.yml`) whenever a version tag is pushed:

```bash
# 1. Ensure you are on the main branch with a clean working tree
git checkout main
git pull origin main

# 2. Tag the release commit
git tag v1.1.1

# 3. Push the tag to GitHub
git push origin v1.1.1
```

The workflow checks synchronized versions and requires the tag to be integrated
into `main`. It builds Windows, macOS and Linux packages into a draft, signs the
final installer bytes and the `omera-cli` archives, and verifies every installer
and CLI archive before publication. macOS must pass Developer ID signing,
notarization and Gatekeeper checks. Only after every build and signature check
passes does the workflow publish the draft with the matching changelog section.
Do not manually publish an incomplete draft or overwrite assets from an existing
published release. Confirm the published assets and the website deployment
(omera.cuevell.com, BerryUIKI/Omera-Website) before handing off.
