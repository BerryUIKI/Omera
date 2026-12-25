//! Core domain types shared across Omera crates.
//!
//! These types describe the *problem domain* — AI-generated image files and
//! their embedded metadata — independent of any storage or extraction concern.
//! Crates may depend on `omera-domain`, but it depends on nothing else.

mod album;
mod backup_schedule;
mod capture_pairing;
mod checkpoint;
mod civitai;
mod cloud_backup;
mod cloud_sync;
mod collaboration;
mod database_stats;
mod export;
mod extracted_metadata;
mod filesystem_change;
mod folder;
mod image_file;
mod lora;
mod metadata_format;
mod migration;
mod pipeline;
mod prompt_stacking;
mod prompt_stat;
mod relation;
mod search;
mod search_parser;
mod similarity;
mod smart_folder;
mod stack;
mod storage_root;
mod tag;
pub mod taxonomy;
pub mod transform;

pub use album::Album;
pub use backup_schedule::{AutomaticBackupStatus, BackupSchedule};
pub use capture_pairing::CapturePairing;
pub use checkpoint::{CheckpointModelStat, ModelCacheEntry};
pub use civitai::CivitaiModelInfo;
pub use cloud_backup::{
    CloudBackupConfig, CloudBackupResult, CloudPingResult, CloudRestoreResult, CloudSnapshotMeta,
    CloudStorageProvider,
};
pub use cloud_sync::{
    CloudSyncDirection, CloudSyncNamespaceManifest, CloudSyncNamespacePreview, CloudSyncOptions,
    CloudSyncPhase, CloudSyncProgress, CloudSyncResult, CloudSyncRootIdentity,
    CloudSyncRootMapping, CloudSyncStrategy,
};
pub use collaboration::{
    ChangeLogEntry, ChangeLogSyncQuery, DatabasePingResult, MigrationOptions, MigrationSummary,
    MutationResult,
};
pub use database_stats::DatabaseStats;
pub use export::{
    ExportEstimateResult, ExportFormat, ExportOptions, ExportProgressEvent, ExportSidecar,
    ExportSummary, MetadataPrivacyMode,
};
pub use extracted_metadata::ExtractedMetadata;
pub use filesystem_change::FilesystemChange;
pub use folder::Folder;
pub use image_file::{Container, FileSortField, ImageFile, SortDirection};
pub use lora::{DetectedLora, LoraModel};
pub use metadata_format::MetadataFormat;
pub use migration::{
    CleanupItem, DiscoveredSource, LegacyCleanupPreview, LegacyCleanupResult, LegacyMigrationJob,
    LegacyMigrationPreview, LegacyMigrationStatus, MigratedArtifact, MigrationError,
    MigrationReceipt,
};
pub use pipeline::{CleanupQueueItem, PipelineDetectedPath};
pub use prompt_stacking::{plan_prompt_stacks, PromptStackCandidate, PromptStackPlan};
pub use prompt_stat::{PromptInsights, PromptKeywordStat, PromptStat};
pub use relation::{FileRelation, RelationKind};
pub use search::{CursorFilePage, FilePage, PageCursor, SearchCriteria};
pub use search_parser::parse_query;
pub use similarity::{SimilarFilePage, SimilarityMatch};
pub use smart_folder::{SmartFolder, SMART_FOLDER_GRAMMAR_VERSION};
pub use stack::StackSummary;
pub use storage_root::{NormalizedPath, PathResolver, StorageRoot};
pub use tag::Tag;
pub use taxonomy::{AssetTaxonomy, TaxonomyDimension, TaxonomyValue};
pub use transform::*;
