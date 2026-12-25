//! SQLite persistence with schema versioning for Omera.
//!
//! Owns the SQLite connection and applies an ordered list of embedded
//! migrations tracked by SQLite's `PRAGMA user_version`. All schema changes
//! go through `migrations`, never through ad-hoc DDL.

#![allow(unknown_lints)]
#![allow(clippy::chunks_exact_to_as_chunks)]

mod cloud_sync_roots;
pub mod coherence;
mod db;
mod engine;
pub mod jobs;
pub mod legacy_activation;
pub mod legacy_migration;
pub mod library_location;
pub mod library_registry;
pub mod locks;
mod migration_export;
pub mod migration_fingerprint;
pub mod migration_paths;
mod migrations;
pub mod mutation;
pub mod operation_journal;
pub mod plans;
pub mod projects;
pub mod recovery;
pub mod relations;
pub mod taxonomy;
pub mod versions;

pub use db::{
    Database, DatabaseError, FileAssetIdentity, FileHashState, RootRemapOutcome,
    ThumbnailCacheEntry,
};
pub use engine::{DatabaseDialect, StorageEngine};
pub use migrations::LATEST_VERSION as SCHEMA_VERSION;
pub use omera_domain::CapturePairing;
pub use rusqlite;
