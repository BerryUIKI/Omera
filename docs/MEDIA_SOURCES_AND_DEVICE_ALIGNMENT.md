# Media sources, device alignment and multi-source libraries

Status: design proposal, 2026-12-28. **Not implemented.** This document settles
the direction for media-source identity, per-device root binding, offline
availability and multiple/mirrored sources so that smaller changes do not work
against it. It extends the agreed library model in
[TEAM_LIBRARIES_AND_COLLABORATION_PLAN.md](TEAM_LIBRARIES_AND_COLLABORATION_PLAN.md)
and complements the deferred concurrency design in
[MULTI_DATABASE_COLLABORATION_RFC.md](MULTI_DATABASE_COLLABORATION_RFC.md).

Related issues: #560 (local library naming), #561 (restore/backup identity
protection), #562 (backend-neutral library descriptor), #548 (remote library
roots with an on-demand cache), #550 (per-folder read-only flag).

## 1. Problem

A library may be opened on several devices (Windows workstation, macOS laptop,
Linux box, NAS-hosted CLI/MCP), and the same media may exist in more than one
place:

- **Different mounts.** The same folder is `Z:\AIGC_Vault` on Windows,
  `/Volumes/AIGC_Vault` on macOS and `/mnt/vault` on Linux.
- **Offline copies.** A device has a copy or subset of the media, possibly
  stale, while the shared index knows about the full set.
- **Mirrors.** The same bytes are stored twice (for example a local working
  copy and an NAS backup, or an S3 bucket and a local vault) so that a device
  can use whichever copy is reachable.
- **Different sources.** Different assets (or different representations of one
  asset) legitimately live in different places: originals on the NAS, exports
  in a cloud bucket, project files on a workstation, reference material in
  another folder.

Today the shared database stores each file's absolute local path
(`files.path`), keyed to the device that indexed it. `root_id`, `asset_id`,
`content_hash` and `root_mappings` already exist, and the CLI has
`folders remap` and manifest `--map`; the desktop has no root-binding UI, and
`storage_roots` is only a dormant prototype table (not linked to folders).
That is enough for one device, but not for multi-device or multi-source
libraries.

## 2. Principles

1. **The shared library stores identity, never device paths.** Curation and
   relationships hang off stable `asset_id`; location is `(source_id,
   relative_path)` or content identity (`content_sha256`). No absolute path is
   authoritative in a shared or synced library.
2. **A device binds sources locally.** Each device maps each known source to
   whatever is reachable on that machine. Binding is per device and never
   written to the shared library or to other devices.
3. **Availability is a per-device observation, not a synced fact.** Whether a
   file is local, downloadable or missing is computed against the device's own
   bindings and cache. It is never pushed to the database as shared state.
4. **Absence is not deletion.** A missing or unreachable source never deletes
   curation, never renumbers `asset_id`, and never cascades into another
   device.
5. **Sources are plural from the start.** The model supports many sources per
   library, several sources providing the same content, and several
   representations of one asset, without a later schema rewrite.
6. **One writer per shared library until concurrency exists.** Until Milestone
   27 lands, a shared library has one maintainer writer; other devices are
   read-only or work through manifests/snapshots.

## 3. Vocabulary

| Term | Meaning |
| --- | --- |
| **Asset** | A logical media item identified by `asset_id` (UUID). Curation (tags, rating, albums, stacks, notes, relations, versions) attaches here. |
| **Source** | A named, library-wide place media can come from: a folder tree (local disk, NAS/SMB/NFS mount), a cloud bucket/prefix, or a remote service. Has a stable `source_id` and a declared kind. |
| **Locator** | One concrete way to reach an asset within a source: `(source_id, relative_path)` plus optional byte facts (`size_bytes`, `content_sha256`, `modified_at`). |
| **Representation** | One stored form of an asset: the original, a derivative (WebP export, thumbnail, proxy, transcoded video), or an alternate file. A file row describes a representation; the asset is the logical item. |
| **Binding** | A device-local record that makes a source reachable: local mount path, credentials reference, or cache directory. Stored per device, never in the shared library. |
| **Availability** | The device-local state of one locator or representation: `local`, `remote_only` (reachable on demand), `unbound` (source not bound here), `missing` (bound source, file absent), `stale` (present but revision differs). |

## 4. Data model

### 4.1 Shared library (portable, synced, backend-neutral)

```
sources        (source_id PK, name, kind, descriptor, read_only, created_at, updated_at)
file_sources   (file_id/representation, source_id, relative_path, size_bytes,
                content_sha256, revision, is_primary)
assets         (asset_id PK, ...)                      -- logical item
files          (file_id PK, asset_id, representation, ...)  -- one stored representation
folders        (id PK, source_id, relative_path, ...)  -- replaces folders.path as authority
root_mappings  (root_id PK, local_path, updated_at)    -- legacy/device-local, see 4.2
```

- `sources.kind` is open-ended: `folder` (local/NAS directory tree), `object`
  (S3-compatible bucket + prefix), `webdav`, `lfs`, and future kinds such as
  `git` or a server API. `descriptor` is kind-specific JSON (bucket/prefix,
  endpoint, share name) with no secrets; credentials live in the OS credential
  store or are referenced by id.
- `file_sources` is many-to-many between representations and sources. Two rows
  for the same representation mean **mirrors**; rows for different
  representations of one asset mean **alternate forms** (original + derivative
  + proxy). `is_primary` marks the preferred source for a representation.
- `relative_path` is normalized (`/` separators, no leading slash, no `..`),
  and is case-preserving; comparisons that must work across Windows/macOS use a
  documented case-insensitive comparison only where the source kind requires
  it (for example NTFS/SMB). The original casing is always stored.
- `content_sha256` is the content identity used to match mirrors, detect stale
  copies and verify fetches. It is optional until a file is hashed; size and
  relative path are enough for a first match.
- `revision` is source-provided (mtime+size, ETag, version id, commit oid)
  and only used to detect changes; it is not identity.

**Migration path from today.** `folders.path` becomes a per-device
materialization of `folders.source_id` + `folders.relative_path`; existing
folders are backfilled as one `source` each (`kind = folder`) with
`relative_path = ""`, and existing `root_mappings` stay device-local. No
curation identity changes. New columns/tables are appended migrations.

### 4.2 Device-local state (never in the shared library)

```
device_id                 stable random id per installation (audit, not permission)
source_bindings.json      source_id -> { local_path | cache_dir | credentials_ref, state, last_seen }
device cache              bounded local copy of originals and generated thumbnails
availability              computed from bindings + cache + file facts; cacheable but disposable
```

- A **binding** is per source and per device. Binding a source to a directory
  does not move or rewrite media and does not touch the shared database
  except to rematerialize that device's local paths.
- The device cache (for `remote_only` fetch and thumbnails) is already
  per-library under `<app-data>/libraries/<library_id>/` (Milestone 25) and is
  keyed by content/asset identity so that a mirror or a second source can
  satisfy the same asset.
- `library-config.json` per-library overlay keeps device-local preferences
  such as `root_mappings` and cache limits. It must never be synced between
  devices.

### 4.3 Relationship to existing tables

- `storage_roots` (schema v13) is a prototype not wired to scanning; it is
  superseded by `sources` and kept only for compatibility until removed by an
  explicit migration.
- `cloud_sync_roots` keeps the cloud namespace identity per folder; it maps to
  a `source` for cloud mirrors and is not replaced by this design.
- `files.storage_backend` (`local`, `git_lfs`) is the first instance of
  representation/locator facts; it becomes a derived property of the primary
  locator rather than a separate concept.

## 5. Multi-source semantics

### 5.1 Mirrors (same content, several places)

- The same representation has several `file_sources` rows. Any reachable one
  satisfies the asset; the device picks by binding state, then `is_primary`,
  then a deterministic order (local over network, faster source over slower).
- A fetch from one source verifies `size_bytes` and `content_sha256` before
  the device marks the asset `local`; a mismatch is reported per item and
  leaves the cache unchanged.
- Content identity (`content_sha256`) lets the library recognize that a file
  discovered in a second source is the same representation rather than a new
  asset. If hashes are unavailable, the match is a suggestion requiring user
  confirmation, never an automatic merge of curation.

### 5.2 Different sources for different media

- Each source is registered once and can hold any subset of the library's
  assets; assets may be spread across sources. A source can be read-only
  (#550) so shared/archival locations refuse move/trash/import.
- A source can be added, bound, unbound or removed without affecting assets
  reachable from other sources. Removing a source removes its locators and
  reports assets that become unreachable; it never deletes media.

### 5.3 Alternate representations of one asset

- An asset can have an original, derivatives (exported WebP/JPEG, resized
  copies), proxies and generated thumbnails. Derivatives and proxies are
  rebuildable; originals are authoritative and are never replaced by a
  derivative automatically.
- Curation stays on the asset; a derivative inherits visibility and
  collection membership through the asset. Transform/export records which
  representation it produced (extending `file_relations`/`asset_versions`).

### 5.4 Several libraries sharing media

- Two libraries may point at the same folder or object prefix through their
  own sources. They do not share curation, indexes or locks: each library's
  database is independent, and each keeps its own source bindings and cache.
- A device-wide source binding registry may remember how to reach a known
  source, but each library still records its own `source_id` and chooses its
  own bindings.

## 6. Availability and missing media

Availability is computed per device for each locator and representation:

| State | Condition | User-visible behavior |
| --- | --- | --- |
| `local` | bound source, file present and revision matches | full browsing, thumbnails, open original |
| `remote_only` | bound source is reachable on demand, file not cached | visible with metadata and cached thumbnail; explicit fetch verifies hash/size, then `local` |
| `unbound` | no binding for the source on this device | visible if the asset has any reachable locator; otherwise listed under "source not bound here" with an action to bind |
| `missing` | bound source, file absent at the locator | only in the missing-media view; relink, rebind or restore, never auto-delete curation |
| `stale` | present but revision differs from the library's recorded revision | visible; rescan/refresh offers to update metadata and hash; never silently overwrites curation |

Rules:

- A whole source that is unbound or unreachable **must not** mark its files
  missing in bulk. The unavailable-mount guard already exists for scans; this
  design makes it explicit in the model and in the UI.
- Offline work (browse, search, tags, ratings, albums, notes) keeps working on
  `remote_only` and `unbound` assets using cached thumbnails and metadata.
- Reconnecting or rebinding a source reconciles by relative path and then
  hash: matching files become `local`; files that no longer match are `missing`
  or `stale` per the table above. Reconciliation is local and never deletes
  rows or curation.
- `missing_at` (schema v23) remains the tombstone for genuinely missing rows;
  the other states are computed and do not need destructive writes.

## 7. Device alignment workflow

1. **Register a source.** The maintainer adds a source to the library
   (`sources` row, no absolute path) and registers folders/files inside it.
2. **Bind on each device.** When a device opens the library, sources without a
   binding appear as "not bound here". The user picks a local directory,
   mount point or cache location per source. The device validates existence,
   read access, expected layout and a sample of relative paths/hashes.
3. **Materialize local paths.** The device resolves `(source_id,
   relative_path)` through its bindings; existing desktop/CLI code paths keep
   working through a resolver, and the stored `files.path` is rebuilt for this
   device when needed (the semantics of `folders remap`).
4. **Change mounts freely.** Renaming a drive letter, moving a NAS mount or
   switching from local copy to a mirror is a rebind on that device only.
5. **Stay isolated.** Bindings, caches, credentials, watcher registrations and
   pending jobs are device-local. Shared writes are governed by the
   single-writer rule (Milestone 26) or the future OCC/change-log design
   (Milestone 27).

## 8. Remote and on-demand sources

A source can be reachable without a permanent mount: SMB share path, WebDAV,
S3-compatible bucket, or a remote library service later. The same model
applies: `sources` describes the source, `file_sources` holds relative
locators, the device binds a cache directory and fetches on demand with hash
and size verification (the direction of #548 and the existing Git LFS
`remote_only` + fetch path). Thumbnails are generated and cached locally per
device; they are never stored back into a shared source unless explicitly
exported.

## 9. Concurrency and safety boundaries

- **Paths never cross devices.** A rebind or relink on one device cannot
  change another device's resolution.
- **Write operations** act only on a bound, writable source; unbound or
  read-only sources refuse move, rename, trash and import with a specific
  error.
- **Identity checks** apply on every switch, restore and backup (#561) and on
  every source registration (validate `library_id` for SQLite libraries).
- **Audit** records `device_id`/`client_id` and `updated_by` on shared
  mutations once collaborative writes exist; device identity is for audit and
  change-log filtering, not for permissions.
- **Future backend neutrality** (#562): the same source/locator model is what
  a remote database or a self-hosted service would serve; the library
  descriptor names the backend and the library identity, while sources and
  locators stay identical across SQLite, MySQL/PostgreSQL and a future service.

## 10. Phased delivery

- **Phase 1 — Local multi-source model.** Append schema for `sources`,
  `file_sources` and representation/asset linkage; migrate existing folders to
  one folder source each; resolver reads device bindings; no behavior change
  for single-device libraries.
- **Phase 2 — Desktop root binding and availability.** Per-device binding UI
  (bind/rebind/unbind), the availability states above, offline browsing, and
  reconciliation on reconnect; CLI parity (`sources`, `bind`, `availability`,
  existing `folders remap`/manifest `--map` expressed through sources).
- **Phase 3 — Mirrors, alternate representations and remote fetch.** Multiple
  locators per representation with verification and failover, derivative/proxy
  representation handling, on-demand fetch with a bounded local cache (#548),
  read-only sources (#550).
- **Phase 4 — Shared/remote backends.** Apply the same model to remote
  database backends or the team studio service behind the library descriptor
  (#562), with OCC/change-log concurrency from the team studio plan.

Each phase is independently shippable and must not regress single-device
libraries or the existing curation identity.

## 11. Open questions

- Should a source be scoped to one library or be a device-global registry that
  libraries reference? (Current direction: library records its own sources;
  device bindings may be shared.)
- How are credentials for object/remote sources stored and scoped: per device,
  per user, or per library? (Leaning per device in the OS credential store.)
- What is the conflict rule when two devices bind the same source to different
  directories that both contain matching files? (Proposed: both are valid
  local bindings; no conflict.)
- Which representations count as part of the asset for duplicate detection and
  export: originals only, or originals plus declared derivatives?
- Does a mirror ever become a separate asset, or is content identity always
  the merge key once verified?
