# Team libraries and collaboration plan

Status: direction agreed 2026-12-27. **Phase A (Milestone 25) is implemented**
and merged to `main` in [#556](https://github.com/BerryUIKI/Omera/pull/556)
(unreleased); Phases B and C are planned and not implemented. This document
records the agreed model for multiple teams and for future multi-user
collaboration so that smaller changes do not work against it.

Related: [ROADMAP.md](ROADMAP.md) Milestones 25–27, [CLI.md](CLI.md) multi-library
section, [MULTI_DATABASE_COLLABORATION_RFC.md](MULTI_DATABASE_COLLABORATION_RFC.md)
(deferred remote database proposal), [STORAGE_EVOLUTION.md](STORAGE_EVOLUTION.md).

## Agreed model: one library per team, personal library separate

- **One `omera.db` per team/workspace**, and a **separate personal library**.
  A user who belongs to several teams registers several libraries and switches
  between them in the desktop app.
- **Libraries are the isolation boundary.** Backups and snapshots, manifest
  export/import and MCP `--allow-libraries` authorisation are all per library. A
  personal library is never included in a team export, and team tags, albums
  and taxonomy do not leak into the personal library.
- **Do not model personal and team resources in one database.** A single library
  has one global namespace per table (`tags.name UNIQUE`, `albums.name UNIQUE`,
  `smart_folders.name UNIQUE`) and has no owner, visibility or permission
  columns. Separating personal and team material by folder would be a
  convention only, not enforced isolation, and would leak on share or export.
- If browsing personal and team items together becomes necessary, add a
  cross-library aggregate view later; do not merge the databases or introduce
  owner/ACL columns into a local single-writer library.

## What exists today (2026-12-27)

| Capability | State |
| --- | --- |
| Library identity | `meta.library_id` (UUID) is written on creation (`crates/omera-storage/src/migrations.rs`). |
| Active library | `library-location.json` in app data selects one `omera.db` (`crates/omera-storage/src/library_location.rs`). |
| Library registry | `libraries.json` in app data: desktop `list_libraries` / `create_library` / `register_library` / `switch_library` / `remove_library` (`src-tauri/src/library_switching.rs`) and CLI `libraries add/list/switch/remove`, `--library <name\|id>`, MCP `--allow-libraries` (`crates/omera-cli/src/library_ops.rs`, `library_registry.rs`). **Shared by desktop and CLI/MCP.** |
| Desktop switching | Database & Storage modal lists libraries with active/default/missing/unregistered badges and Switch/Remove actions, and creates or registers libraries; onboarding offers "Create a new library" or "Open an existing library" (register + switch, no database copy); the status bar shows the active library name. Switching writes `library-location.json` atomically and restarts. Removing a registration never deletes a database or media. |
| Per-library state | Non-default libraries use `<app-data>/libraries/<library_id>/` as their state root: thumbnail cache, `library-config.json` (`root_mappings`, `cloud_backup`), automatic backup state and cloud sync namespace manifests. The default `<app-data>/omera.db` library keeps the historical `<app-data>` root. Global preferences (theme, locale, thumbnail budget, updates) stay in the shared `config.json`. |
| Single-writer assumption | SQLite is the authoritative store on local storage; media may live on a NAS. SMB/NFS are not supported for concurrent writes to one `omera.db`. |

## Phased plan

### Phase A — Desktop multi-library switching (Milestone 25, implemented in #556, unreleased)

Goal: a user with several teams can keep one library per team plus a personal
library and switch between them in the desktop app.

1. **Desktop library management IPC and UI**: list registered libraries, register
   an existing `omera.db`, create an empty library, switch the active library
   (atomic `library-location.json` update plus restart or hot switch with
   coherence-monitor reconnect), remove a registration without deleting data.
   Reuse `library_registry` and `library_location`; no new schema.
2. **Per-library cache isolation**: namespace the thumbnail cache by
   `library_id` (or per-library cache directory) before switching is enabled, so
   `file_id` collisions, `clear_thumbnail_cache` and LRU eviction cannot affect
   another library.
3. **Per-library configuration**: keep truly global preferences (theme, locale,
   thumbnail budget) in `config.json`; move `root_mappings`, the cloud sync
   namespace manifest and automatic backup settings to per-library state.
4. **Onboarding**: distinguish "open existing library" from "create new library";
   show the active library name in the title bar or sidebar.
5. **CLI parity**: the registry and the active selection stay the same files the
   CLI reads, so `omera-cli --library` and the desktop agree.

### Phase B — Team workflow without concurrent writes (Milestone 26)

Goal: a team can share one library on a NAS with one writer and several readers.

- Remote library roots with an on-demand local cache ([#548](https://github.com/BerryUIKI/Omera/issues/548)).
- Per-folder read-only flag for linked roots ([#550](https://github.com/BerryUIKI/Omera/issues/550)).
- `omera-cli` shipped as a release asset ([#549](https://github.com/BerryUIKI/Omera/issues/549)).
- Curation fields in portable manifests ([#551](https://github.com/BerryUIKI/Omera/issues/551)).
- Read-only access from other machines through the CLI/MCP (`--read-only`,
  `--allow-libraries`) and, later, the read-only path of the LAN web companion
  (Milestone 18).
- Single-writer collaboration: one maintainer owns the library; others work
  read-only, or receive a snapshot/manifest import. Document this as the
  supported mode until Phase C exists.

### Phase C — Team studio: accounts, permissions and concurrent editing (Milestone 27, long-term)

Goal: several people edit the same team library at the same time, with accounts
and permission isolation. This is a separate service architecture, not a
connection-string toggle, and it is not committed to a release.

- **Accounts and roles**: local accounts first (offline-capable), then optional
  server-backed identity. Roles such as owner, admin, editor and viewer.
- **Permission isolation**: at least per library; consider per folder, and
  read-only curation roles. A viewer cannot mutate tags, ratings, albums or
  files; an editor cannot delete a library or change its sharing.
- **Concurrent editing**: optimistic concurrency with per-row versions, a change
  journal for propagation, and explicit conflict policies — additive merge for
  tags and album membership, last-write-wins for ratings and hero covers, soft
  delete for trash (see `MULTI_DATABASE_COLLABORATION_RFC.md` §5–6).
- **Attribution and audit**: record who changed what and when; surface it in
  history views and exports.
- **Server component**: a self-hosted service (for example on the NAS) or a
  remote database backend behind the existing storage abstraction. Media stays
  on shared storage; metadata goes through the service. The MySQL/PostgreSQL
  RFC is a reference for concurrency and notification design, not a commitment
  to those engines.
- **Offline behaviour**: desktop clients keep a local cache and reconcile on
  reconnect; this needs a sync protocol that does not exist today.

## Open questions for Phase C

- Identity: local accounts only, or SSO/OIDC from a team directory?
- Deployment: bundled container on the NAS, or external managed database?
- Permission granularity: library, folder, album/tag, or a mix?
- Which fields are shareable between personal and team views, if any?
- How do audit records and backups interact with the existing signed-update and
  snapshot backup contracts?

## Non-goals for now

- No SMB/NFS shared write of `omera.db`.
- No owner/ACL columns inside a local single-writer library.
- No remote database backend before Phase C has a product decision and a
  service design.
