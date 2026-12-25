# M2 Preview field acceptance — Huayuqi library

Recorded: 2026-12-25.
Issues: [#506](https://github.com/BerryUIKI/Omera/issues/506),
[#501](https://github.com/BerryUIKI/Omera/issues/501) (D23).

The M2 Preview scenarios were run against the real Huayuqi asset set in
Berry Workspace
(`03-assets/exports/huayuqi` in the `berry-ai-visual-studio` workspace) using
`omera-cli` on a temporary library copy, so the user's active Omera library
was not modified. The temporary library was registered with `folders add
--mode link` and scanned with `scan`; no source media was changed.

## Environment

- Library: Huayuqi exports (`Huayuqi-Avatars`, `Huayuqi-Programmer-HD-v2-Final`,
  `Huayuqi-Pixel-Smile-02`, `Huayuqi-Looks-v2`, `Huayuqi-Pixel-Sailor-01`,
  `Huayuqi-Selected-Sources`, `Huayuqi-Transparent-v1.0`, `Huayuqi-Turnaround-v1.4-Final`,
  plus the rest of the export tree for the full pass).
- Build: local `omera-cli` from `main` at `825533a` plus the field-acceptance
  fixes in PR #542 (`fix/cli-hash-backfill-and-dotfiles`).
- Full export tree: 1,519 real media files after the dot-file fix (previously
  2,527 indexed rows because macOS `._*` AppleDouble files were treated as
  images).

## Scenarios

| # | Scenario | Result | Evidence |
| --- | --- | --- | --- |
| 1 | Find all programmer-style avatars | Passed | `search programmer` returned the 22 programmer assets (18 `Huayuqi-Programmer-HD-v2-Final` views across 6 outfits plus 4 `Programmer-concepts`), and 44 when including dot-prefixed files before the fix; after the fix only real media remain. |
| 2 | Generate a 25-image numbered contact sheet | Passed | `contact-sheet <25 ids> --out sheet25.png --columns 5 --max-edge 1024` produced a 1022×1022 JPEG sheet (1,995,998 bytes) with numbered tiles 1–25 and the index → `file_id`/`asset_id` mapping. A 2044×2044 sheet exceeded the 6 MiB cap and returned `payload_too_large` as designed; lowering `max_edge` succeeded. |
| 3 | Locate the first draft of the pixel smile avatar | Passed with a documented source limitation | `search HYQ-Pixel-Smile-02` / `search pixel` located the retained second draft (`Huayuqi-Pixel-Smile-02/HYQ-Pixel-Smile-02.png`, 80×80) and its 16× preview and source; `thumbnail` and `contact-sheet` render it. The Berry Workspace notes (`HYQ-Sailor.md`, `HYQ-AI-v2.md`, `Huayuqi-Avatars/index.html`) state the first draft was selected but its original file is not located in the repository (“第一稿原文件待定位”), so the agent correctly reports the second draft as the only retained pixel smile draft rather than substituting another asset. |
| 4 | Compare different generated versions of the same character | Passed | `compare 180 182` (two selected-source character versions) returned `all_equal: false` with `differences: [size_bytes]` and equal `container`/`content_sha256`/`is_nsfw`/`rating`; `compare 2378 907` (duplicate classic/transparent smile) returned `all_equal: true`; `compare 2381 2222` (two copies of the pixel smile) returned `all_equal: true`. |
| 5 | Inspect duplicate assets | Passed after fix | Before the field-acceptance fix, scans stored no `content_sha256`, so `find-duplicates` reported every row as unhashed. `assets hash` (new resumable `hash` job) hashed the 2,527 pre-fix rows and `find-duplicates` then reported 263 groups, including the expected classic/transparent smile copies (`4` copies each for the transparent avatars) and pixel smile copies; on the fixed fresh scan, `assets hash` + `find-duplicates` group the same files and `._*` AppleDouble files are no longer indexed or hashed. |
| 6 | Confirm the agent can identify and select the standard reference image | Passed | `search B-Square` returned the GitHub `hd`/`upload` `B-Square.png` and `B-Square-Pixel.png` variants; `thumbnail 2333`/`2334` rendered the standard square avatar and its pixel variant; `search Turnaround` located `Huayuqi-Turnaround-v1.4-Final/front.png` whose SHA-256 matches the documented baseline `3f4abc15…d77631` in `HUAYUQI.md`. `compare` confirmed the duplicate copies are byte-identical (`all_equal: true`). |

## MCP checks

The MCP server was exercised with `--allow preview` against the same temporary
library:

- `tools/list` returned the read-only tool set plus `get_thumbnail`,
  `get_contact_sheet` (preview).
- `search_files` returned the programmer results with stable `asset_id`,
  `library_id`, `root_id`, `relative_path`, `availability` and
  `storage_backend`.
- `find_duplicates` reported groups after `assets hash` (and `unhashed` before).
- `get_thumbnail` returned a text metadata block plus an MCP image content
  block (`image/png`, 80×80).
- `compare_files` returned the same comparison semantics as the CLI.

## Fixes made from field acceptance

Two defects were found by running the scenarios against real assets:

1. **AppleDouble files were indexed as images.** The scanner pruned hidden
   directories but not dot-prefixed files; macOS `._*` resource forks with a
   `.png`/`.jpg` extension were indexed as images. Scan now skips any
   dot-prefixed file, and the fresh Huayuqi scan indexed 1,519 real media files
   with zero `._*` rows (previously 2,527 including 1,008 AppleDouble rows).
2. **Duplicate inspection needed content hashes.** Scans leave
   `content_sha256` null, so `find-duplicates` reported every row as unhashed
   and the RFC-listed CLI `find-duplicates` command was missing. Added
   `assets hash [IDs...] [--limit N] [--detach]` (persisted, resumable `hash`
   job, permission `ingest`), shared `hashing` helpers, CLI
   `find-duplicates [--include-nsfw] [--limit N]` and routed MCP
   `find_duplicates` through the same implementation.

Both fixes are in PR #542 with end-to-end tests.

## Notes and limits

- The Preview build was not published as a separate GitHub release for this
  record; the scenarios were run with the local `omera-cli` build from the
  repository. Publishing a Preview installer remains a release-manager step
  (the 1.0 train rules in [RELEASING.md](RELEASING.md) apply).
- The Huayuqi first pixel-smile draft is missing from the Berry Workspace
  export; the record documents the finding instead of claiming the draft was
  located.
- The temporary acceptance libraries live under the OS temp directory and are
  not part of the user's library.
