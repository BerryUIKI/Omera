# 🚀 Releasing & Packaging Guide

## Omera transition release gate

The target product is Omera, identifier `com.berryuiki.omera`, canonical repository [BerryUIKI/Omera](https://github.com/BerryUIKI/Omera), binary `omera`, and asset prefix `Omera_`. Historical naming examples below must be migrated in lockstep with release workflows; they are not the new release contract.

Before publishing, follow [OMERA_MIGRATION.md](OMERA_MIGRATION.md). Verify migration to `omera.db`, `omera_*` settings and the Omera credential service; platform installer replacement; signed OS/architecture-specific updates; and the subsequent Omera update. Test upgrades that skip intermediate releases. Keep legacy data until validated migration and explicit cleanup confirmation. Never reset application/schema versions or publish an unverified rename build.

Implementation branches start from and target `dev`; approved release integration reaches `main`. Signing key provisioning and actual installer upgrade tests are release gates. [v0.7.0](https://github.com/BerryUIKI/Omera/releases/tag/v0.7.0) is the latest published release (2026-12-08) with signed Windows, macOS and Linux assets, following v0.6.0 and v0.5.2. The installed-update matrix remains pending under [#256](https://github.com/BerryUIKI/Omera/issues/256); release preparation and published signed artifacts do not by themselves establish native acceptance. Record candidate package/signing results separately and retain the required approving review on `main`. A changed macOS Bundle ID requires checking provisioning and App Store distribution as a new identity.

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
PR into `dev` using a merge commit, then open the release PR from `dev` to `main`.
Preserve the small commits and satisfy branch protection, including the approving
review required on `main`. Tag the merged `main` commit only after integration.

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

Each installer has an adjacent `.minisig` signature. macOS also publishes the
versioned DMG and an application archive. The current release matrix builds
Windows x64, macOS Apple Silicon and Linux x64; Intel macOS and a Windows portable
ZIP are not current release outputs. Use the actual assets listed on the release.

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
git tag v0.6.0

# 3. Push the tag to GitHub
git push origin v0.6.0
```

The workflow checks synchronized versions and requires the tag to be integrated
into `main`. It builds Windows, macOS and Linux packages into a draft, signs the
final installer bytes, and verifies every installer before publication. macOS
must pass Developer ID signing, notarization and Gatekeeper checks. Only after
every build and signature check passes does the workflow publish the draft with
the matching changelog section. Do not manually publish an incomplete draft or
overwrite assets from an existing published release. Confirm the published assets
and GitHub Pages deployment before handing off.
