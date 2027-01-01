<div align="center">

<a href="docs/brand/assets/logos/omera-primary-on-dark.svg#gh-dark-mode-only"><img alt="Omera" src="docs/brand/assets/logos/omera-primary-on-dark.svg" width="320"></a>
<a href="docs/brand/assets/logos/omera-primary.svg#gh-light-mode-only"><img alt="Omera" src="docs/brand/assets/logos/omera-primary.svg" width="320"></a>

**A local asset manager and prompt studio for AI-generated images.**

Omera indexes 100,000+ generated images on your own disk, reads the prompt and parameters out of every file, and hands the workflow back to ComfyUI or WebUI. Offline by default. Apache-2.0.

**[English](README.md)** | **[简体中文](README.zh-CN.md)** | **[繁體中文](README.zh-TW.md)** | **[日本語](README.ja.md)** | **[Website](https://omera.cuevell.com/)**

<br/>

<a href="https://github.com/BerryUIKI/Omera/stargazers"><img src="https://img.shields.io/github/stars/BerryUIKI/Omera?style=social" alt="GitHub Stars"></a>&nbsp;&nbsp;
<a href="https://github.com/BerryUIKI/Omera/network/members"><img src="https://img.shields.io/github/forks/BerryUIKI/Omera?style=social" alt="GitHub Forks"></a>&nbsp;&nbsp;
<a href="https://github.com/BerryUIKI/Omera/issues"><img src="https://img.shields.io/github/issues/BerryUIKI/Omera?style=social&logo=github" alt="GitHub Issues"></a>

<br/>

[![Release](https://img.shields.io/github/v/release/BerryUIKI/Omera?display_name=tag&style=flat-square&labelColor=18181D&color=33333D&label=release)](https://github.com/BerryUIKI/Omera/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/BerryUIKI/Omera/total?style=flat-square&labelColor=18181D&color=33333D&label=downloads)](https://github.com/BerryUIKI/Omera/releases)
[![License](https://img.shields.io/badge/license-Apache--2.0-33333D?style=flat-square&labelColor=18181D)](LICENSE)
[![Platform](https://img.shields.io/badge/platform-Windows%20%7C%20macOS%20%7C%20Linux-33333D?style=flat-square&labelColor=18181D)](#downloads)

[![Tauri 2](https://img.shields.io/badge/Tauri-2-33333D?style=flat-square&labelColor=18181D)](https://tauri.app)
[![Rust](https://img.shields.io/badge/Rust-1.75%2B-33333D?style=flat-square&labelColor=18181D)](https://www.rust-lang.org)
[![Vue 3](https://img.shields.io/badge/Vue-3-33333D?style=flat-square&labelColor=18181D)](https://vuejs.org)
[![SQLite](https://img.shields.io/badge/SQLite-WAL-33333D?style=flat-square&labelColor=18181D)](https://sqlite.org)

</div>

<a href="docs/screenshots/studio_dark.svg#gh-dark-mode-only"><img alt="The Omera window: a library sidebar, a virtualised gallery with one tile selected by a cyan ring, and the inspector showing that image's prompt, model, sampler, steps, CFG and seed." src="docs/screenshots/studio_dark.svg" width="100%"></a>
<a href="docs/screenshots/studio_light.svg#gh-light-mode-only"><img alt="The Omera window: a library sidebar, a virtualised gallery with one tile selected by a cyan ring, and the inspector showing that image's prompt, model, sampler, steps, CFG and seed." src="docs/screenshots/studio_light.svg" width="100%"></a>

<sub>Screenshot of the running application, captured with `node scripts/capture-site-shots.mjs`. One tile selected, one prompt open.</sub>

---

## Quick start

1. **Download** the [latest release](https://github.com/BerryUIKI/Omera/releases/latest) for your platform and run the signed installer.
2. **Choose a library.** Point Omera at your WebUI, ComfyUI or NovelAI output folder as an *External Link* — referenced in place, zero copy — or as an *AIGC Pipeline* folder that harvests new output in the background.
3. **Browse.** The gallery is indexed and searchable within seconds of the first scan. Rate, tag, stack, compare and export with the metadata intact.

If Omera finds a legacy Berry library it shows a preview and waits for your review before importing anything. Cleanup of the old data is a separate, explicit confirmation.

---

## What 1.1.0 is

Omera 1.1 is the CLI and MCP release: the full CLI/MCP RFC ships as a separate `omera-cli` binary and stdio MCP server that open the same library as the desktop app, alongside desktop coherence and recovery, the missing-media album and the SigLIP 2 semantic search path.

- **CLI and MCP for agents.** `omera-cli` opens `omera.db` directly for scripts (`--json`, stable exit codes) and `omera-cli mcp` serves the library over the Model Context Protocol with least-privilege permissions. See [docs/CLI.md](docs/CLI.md).
- **Desktop coherence and recovery.** The app sees external CLI/MCP writes without a restart, and file operations are journaled so an interrupted move, copy or trash can be recovered.
- **Missing-media album.** A file that disappears from disk keeps its ratings, tags, albums and notes in a reserved album and restores when it returns.
- **SigLIP 2 semantic search.** Download and verify SigLIP 2 in the app; semantic results follow the active folder, album, tag or Inbox and page with real totals.

The 1.0 identity — one token layer, one drawn icon set, cyan acts and amber keeps, signed installers for Windows x64, macOS Apple Silicon and Linux x64 — is unchanged. The database upgrades from v21 to v30 automatically on first launch. [Full changelog →](CHANGELOG.md)

---

## Features

### A gallery for large libraries

- **Virtual grid over SQLite.** 143.55 ms to a usable gallery at 50,000 images, and no main-thread long tasks during a rapid scrollbar drag.
- **Stable density.** Cards keep their width while you resize; the grid adds or removes columns instead of stretching images.
- **Grid, masonry, table.** Waterfall layout for mixed aspect ratios, square grid for a contact sheet, table for metadata columns. Thumbnails zoom 130–360 px.
- **Lightbox.** Full-screen viewer on `Space` or `Enter`, with wheel zoom, pan and keyboard navigation.
- **Mobile-style filtering.** Facets for rating, colour tags, albums, folders, media type, duration, frame rate and motion score.

### Prompt and parameter recovery

Positive and negative prompts, model, hash, sampler, steps, CFG, seed, dimensions and the full workflow JSON are read from the file itself.

| Platform | Source |
|:---|:---|
| **AUTOMATIC1111 / SD.Next / Forge** | PNG `tEXt`/`iTXt` parameters, WebP EXIF |
| **ComfyUI** | Prompt and workflow graph JSON, LoRA loader detection |
| **NovelAI** | Comment and description signature |
| **Fooocus / Fooocus-MRE** | Parameter parsing and model resolution |
| **InvokeAI / EasyDiffusion** | Embedded metadata and JSON sidecars |
| **Flux.1 / SD3.5** | A1111/Forge guidance fields, ComfyUI dual-encoder prompts |
| **Sidecar files** | `.txt` companion metadata |

Containers: PNG · JPG/JPEG · WebP · AVIF · MP4 · WebM.

### Workflow back to ComfyUI

- **Drag to ComfyUI.** Drop a card on the ComfyUI canvas and the node graph is rebuilt from that image's own metadata.
- **Drag to WebUI.** Drop it on PNG Info and every generation parameter comes back the same way.
- **Send from the inspector.** One button on the open image does the same without leaving the keyboard.

### Stacks, tags and Smart Folders

- **Burst stacking.** Sequential generations with similar prompts collapse into poker-deck stacks with a chosen cover, range selection and one-click flattening.
- **Compare.** Synchronized pan and zoom across several images, with a parameter diff at the pixel level.
- **Folder tags.** Tags attach to folders with opt-in inheritance, so a tag on a nested path applies exactly once.
- **Smart Folders.** Saved queries with live sidebar counts and a per-folder error state rather than a silently empty result.
- **Inbox.** Anything imported, dropped or captured without a destination is filed rather than refused.

### Search that runs on the machine

- **CLIP and SigLIP.** Semantic search through local ONNX embeddings, no service in the loop.
- **WD14 auto-tagging.** Danbooru-style tags with confidence thresholds, on-device.
- **Similarity search.** Start from any image and find compositionally similar work.
- **LoRA catalog.** Scan local weights, read training tags and trigger words, merge Civitai trained words, insert the right weight syntax.
- **Prompt insights.** Token frequency with average rating correlation.
- **Model manager.** Civitai lookup by hash, cached preview cards and update badges.

<a href="docs/screenshots/models_dark.svg#gh-dark-mode-only"><img alt="The Model Manager dialog over the studio: checkpoint rows with hashes, cached Civitai titles and an update badge." src="docs/screenshots/models_dark.svg" width="100%"></a>
<a href="docs/screenshots/models_light.svg#gh-light-mode-only"><img alt="The Model Manager dialog over the studio: checkpoint rows with hashes, cached Civitai titles and an update badge." src="docs/screenshots/models_light.svg" width="100%"></a>

<sub>Checkpoint catalogue. Hash badges are read-only facts; a newer published version is the one amber mark on the screen.</sub>

### Backup and export

- **S3 / WebDAV snapshot backup.** Hot `VACUUM INTO` snapshots to AWS S3, Cloudflare R2, MinIO, Backblaze B2 and WebDAV, with schema verification and rollback safety.
- **Incremental Remote Media Mirroring (Upload-Only).** One-way library media upload mirroring to S3, WebDAV and network paths, with file-size and SHA-256 change detection, token-bucket throttling, dry-run simulation and cancelable multi-threading. Remote-to-local pull, ETag delta reconciliation and bidirectional sync planned; this release remains upload-only.
- **Batch export.** Multi-threaded WebP/JPEG/PNG conversion with four tiers of privacy metadata stripping and filename templates.
- **HTML showcase.** A standalone zero-dependency `index.html` with a responsive gallery, lightbox, prompt inspector and instant filter.

### Internationalization and updates

- **Seven locales.** English · 简体中文 · 繁體中文 · 日本語 · Deutsch · Français · Español, following the system language by default.
- **Signed updater.** `Help → Check for Updates…` downloads an installer whose signature is verified before it runs.

---

## Performance

The gallery renders from the indexed database before any filesystem reconciliation begins.

| Metric | 1 k images | 10 k images | 50 k images |
|:---|:---:|:---:|:---:|
| Time to first usable gallery (warm DB) | **4.48 ms** | **23.65 ms** | **143.55 ms** |
| Main-thread long tasks (> 50 ms) during rapid scrollbar drag | **0** | **0** | **0** |
| Thumbnail manifest adoption | — | — | **3.26 s** (15,300 files/sec) |

- **O(1) keyset pagination.** Under 1 ms per page at 500 k+ assets, 84× faster than `OFFSET`.
- **Frame-coalesced scrolling.** At most one reactive update per `requestAnimationFrame`.
- **Per-column binary search.** Waterfall visibility is computed by binary search, not a full-library scan.
- **Demand-driven thumbnails.** Visible images decode first; look-ahead starts only after scrolling settles.
- **Directory fingerprint gating.** A parent `mtime` check gives 2.5× local and 5.6× network speedup on re-scans.

[Performance architecture and benchmarks →](docs/PERFORMANCE.md)

---

## Architecture

<a href="docs/screenshots/architecture_dark.svg#gh-dark-mode-only"><img alt="Omera architecture: Vue 3 frontend over Tauri IPC, the omera app shell of thin adapters, six Rust crates, and external SQLite, asset, watcher, Civitai, release and cloud services." src="docs/screenshots/architecture_dark.svg" width="100%"></a>
<a href="docs/screenshots/architecture_light.svg#gh-light-mode-only"><img alt="Omera architecture: Vue 3 frontend over Tauri IPC, the omera app shell of thin adapters, six Rust crates, and external SQLite, asset, watcher, Civitai, release and cloud services." src="docs/screenshots/architecture_light.svg" width="100%"></a>

Tauri 2 · Rust (2021) · Vue 3.5 · TypeScript 5.6 · Vite 6 · SQLite (WAL) · Rayon · ONNX Runtime.

The shell holds adapters only: validate the input, lock the state that is needed, call a crate, return a Serde value. Business logic lives in the six crates; no shared lock is held across network, decode or inference work.

---

## Keyboard

| Shortcut | Action | Shortcut | Action |
|:---|:---|:---|:---|
| `Space` / `Enter` | Open or close the lightbox | `0` – `5` | Set rating (0 clears) |
| `F` | Toggle favourite | `B` | Toggle sidebar |
| `I` | Toggle inspector | `/` or `Ctrl+F` | Focus search |
| `Ctrl+A` | Select loaded items | `Esc` | Clear selection or close modal |
| `Ctrl+O` | Folder wizard | `Ctrl+,` | Settings |
| `Ctrl+G` | Merge stacks | `Ctrl+Shift+G` | Unstack |
| `Alt+S` | Set stack cover | `C` | Side-by-side compare |
| `Delete` | Move to trash | `?` | Shortcut guide |

Every action is reachable from the keyboard; nothing is drag-only.

---

<a id="downloads"></a>

## Downloads

Get them from **[GitHub Releases](https://github.com/BerryUIKI/Omera/releases/latest)**. Every installer has a `.minisig` signature beside it.

| Platform | Architecture | Format | File name |
|:---|:---|:---|:---|
| **Windows** | x86_64 | MSI | `Omera_<version>_x64_en-US.msi` |
| **Windows** | x86_64 | NSIS installer | `Omera_<version>_x64-setup.exe` |
| **macOS** | Apple Silicon (arm64) | DMG | `Omera_<version>_aarch64.dmg` |
| **macOS** | Apple Silicon (arm64) | App bundle | `Omera_aarch64.app.tar.gz` |
| **Linux** | x86_64 | AppImage | `Omera_<version>_amd64.AppImage` |
| **Linux** | x86_64 | Debian | `Omera_<version>_amd64.deb` |
| **Linux** | x86_64 | RPM | `Omera-<version>-1.x86_64.rpm` |
| **Browser** | Chrome / Edge | Extension | `omera-capture-<version>.zip` |
| **Windows** | x86_64 | CLI | `omera-cli-<version>-windows-x64.zip` |
| **macOS** | Apple Silicon (arm64) | CLI | `omera-cli-<version>-macos-aarch64.zip` |
| **Linux** | x86_64 | CLI | `omera-cli-<version>-linux-x64.zip` |

The matrix covers Windows x64, macOS Apple Silicon and Linux x64. Intel macOS and a portable ZIP are not published. The capture extension is packaged separately from the installer and keeps its own manifest version. The `omera-cli` archives carry the CLI binary and `LICENSE`, are signed with the same `.minisig` key as the installers, and are not bundled by the desktop installer; see [docs/CLI.md](docs/CLI.md#release-archives) for the MCP configuration path on each platform.

---

## Building from source

**Prerequisites:** Node.js 18+ with pnpm, Rust 1.75+ through [rustup](https://rustup.rs/), and the platform toolchain — MSVC Build Tools on Windows, the Xcode command-line tools on macOS, `libwebkit2gtk-4.1-dev` on Linux.

```bash
git clone https://github.com/BerryUIKI/Omera.git
cd Omera

pnpm install          # frontend dependencies
pnpm dev:desktop      # development, hot reload
pnpm tauri build      # release bundle → src-tauri/target/release/bundle/
```

`dist/` must exist before any command that compiles `src-tauri`: `tauri::generate_context!` embeds `frontendDist` at compile time.

<details>
<summary>Site and screenshot tooling</summary>

```bash
pnpm dev                                  # Vite on http://localhost:1420
node scripts/capture-site-shots.mjs       # screenshots for this README
node scripts/generate-readme-diagrams.mjs # the two diagrams below
```

The website lives in [BerryUIKI/Omera-Website](https://github.com/BerryUIKI/Omera-Website) and is served at <https://omera.cuevell.com/>. It is plain HTML and CSS on the same token layer as the application: its `assets/tokens.css` is a verbatim copy of `src/design-tokens/tokens.css`, and its `assets/site.css` holds every rule, expressed only through `--om-*` variables. Fonts are self-hosted WOFF2 — there is no CDN request, which would contradict the offline claim.

</details>

---

## Roadmap

<a href="docs/screenshots/roadmap_status_dark.svg#gh-dark-mode-only"><img alt="Omera roadmap after 1.1.1: twenty milestones complete, two in progress. Milestone 25 added desktop multi-library switching on main; reference to generation was deferred past 1.0.0." src="docs/screenshots/roadmap_status_dark.svg" width="100%"></a>
<a href="docs/screenshots/roadmap_status_light.svg#gh-light-mode-only"><img alt="Omera roadmap after 1.1.1: twenty milestones complete, two in progress. Milestone 25 added desktop multi-library switching on main; reference to generation was deferred past 1.0.0." src="docs/screenshots/roadmap_status_light.svg" width="100%"></a>

**Shipped.** 1.1.1 on 2026-12-26 (native macOS window chrome). 1.1.0 shipped on 2026-12-25 with CLI and MCP access (Milestone 24), and 1.0.0 shipped on 2026-12-13.

**On `main`, unreleased.** Milestone 25, desktop multi-library switching: list, create, register, switch and remove libraries, with per-library thumbnail, backup and cloud state.

**Open.** Milestone 15 (video) is code complete and waits on real-media validation. Milestone 17 (ComfyUI studio) has pipeline depth left.

**Next.** Milestone 26 is the single-writer team workflow (remote roots, read-only linked folders, `omera-cli` release assets, curation in portable manifests); Milestone 27 is long-term team studio collaboration with accounts and permissions. Milestones 18 and 19 — the LAN web companion and colour analytics — and *reference to generation* follow; see [TEAM_LIBRARIES_AND_COLLABORATION_PLAN.md](docs/TEAM_LIBRARIES_AND_COLLABORATION_PLAN.md).

[Full checklist →](docs/ROADMAP.md)

---

## Contributing

Bug reports, feature requests, new metadata parsers and translations are all welcome.

1. Branch from an up-to-date `main` and open the pull request against `main`.
2. Read [CONTRIBUTING.md](CONTRIBUTING.md) and [AGENTS.md](AGENTS.md).
3. Match CI before you hand off:

```bash
pnpm run build
pnpm run test:stack
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

---

## License

**[Apache-2.0](LICENSE)**, copyright © 2026 BerryUIKI.

Omera is not affiliated with any generator it reads. "Works with ComfyUI" describes a file format reader, not a partnership.

## Author

Created by [BerryUIKI](https://berryuiki.com/). Project overview and research notes: [berryuiki.com/en/research/omera/](https://berryuiki.com/en/research/omera/).

---

## Acknowledgments

Omera is built on the shoulders of these projects:

- [Tauri](https://tauri.app) — lightweight cross-platform application shell
- [Vue.js](https://vuejs.org) — progressive JavaScript framework
- [Rust](https://www.rust-lang.org) and [Rayon](https://github.com/rayon-rs/rayon) — safe concurrency
- [rusqlite](https://github.com/rusqlite/rusqlite) — SQLite bindings
- [ONNX Runtime](https://onnxruntime.ai) — cross-platform inference
- [CLIP](https://github.com/openai/CLIP) and [SigLIP](https://arxiv.org/abs/2303.15343) — vision-language models
- [WD14 Tagger](https://huggingface.co/SmilingWolf) — anime image classification
- [Inter](https://rsms.me/inter/) and [JetBrains Mono](https://www.jetbrains.com/lp/mono/) — the interface typefaces, SIL OFL 1.1

---

<div align="center">

**[Back to top](#omera)**

<a href="https://api.star-history.com/svg?repos=BerryUIKI/Omera&type=Date&theme=dark#gh-dark-mode-only"><img alt="Star history" src="https://api.star-history.com/svg?repos=BerryUIKI/Omera&type=Date&theme=dark" width="600"></a>
<a href="https://api.star-history.com/svg?repos=BerryUIKI/Omera&type=Date#gh-light-mode-only"><img alt="Star history" src="https://api.star-history.com/svg?repos=BerryUIKI/Omera&type=Date" width="600"></a>

<sub>Local-first · Lossless metadata · Apache-2.0.</sub>

</div>
