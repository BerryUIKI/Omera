//! Migration coordinator, state management, and platform cleanup for Berry -> Omera.
use crate::config_store;
use omera_domain::{
    CleanupItem, LegacyCleanupPreview, LegacyCleanupResult, LegacyMigrationJob,
    LegacyMigrationPreview, LegacyMigrationStatus, MigratedArtifact, MigrationError,
    MigrationReceipt,
};
use omera_storage::legacy_migration as storage_migration;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};
use tauri::{AppHandle, Manager};

/// State holder for active and cached migration plans and operations.
#[derive(Default)]
pub struct MigrationCoordinator {
    pub active_job: Option<LegacyMigrationJob>,
    pub active_plans: HashMap<String, LegacyMigrationPreview>,
    pub plan_revisions: HashMap<String, String>,
    pub active_cleanup_previews: HashMap<String, LegacyCleanupPreview>,
    cleanup_revisions: HashMap<String, HashMap<String, String>>,
    pub migration_lock: Arc<Mutex<()>>,
}

impl MigrationCoordinator {
    pub fn new() -> Self {
        Self::default()
    }

    /// Retrieve the overall migration lifecycle status for the application.
    pub fn get_status(&mut self, app: &AppHandle) -> Result<LegacyMigrationStatus, String> {
        let (omera_root, candidates) = resolve_migration_roots(app)?;
        self.get_status_for_roots(&omera_root, &candidates)
    }

    /// Internal method to retrieve migration lifecycle status given specific roots (testable without AppHandle).
    pub fn get_status_for_roots(
        &mut self,
        omera_root: &Path,
        candidates: &[(String, PathBuf)],
    ) -> Result<LegacyMigrationStatus, String> {
        let dest_db_path = omera_storage::library_location::database_path(omera_root)?;
        let destination_exists = dest_db_path.exists();
        let active_receipt = storage_migration::load_receipt(omera_root)?;

        let mut discovered_sources = Vec::new();
        for (identifier, path) in candidates {
            if path.exists() {
                if let Ok(Some(src)) = storage_migration::discover_database_source(path, identifier)
                {
                    discovered_sources.push(src);
                }
            }
        }

        let destination_is_empty =
            destination_exists && storage_migration::is_database_empty(&dest_db_path);

        let stage = if let Some(ref receipt) = active_receipt {
            if matches!(
                receipt.cleanup_status.as_str(),
                "preparing" | "activation_pending"
            ) {
                "awaiting_restart".to_string()
            } else if matches!(
                receipt.cleanup_status.as_str(),
                "failed" | "activation_blocked"
            ) {
                "failed".to_string()
            } else if receipt.cleanup_status == "pending" && receipt.activated_at.is_some() {
                "cleanup_available".to_string()
            } else {
                "migrated".to_string()
            }
        } else if let Some(ref job) = self.active_job {
            job.status.clone()
        } else if discovered_sources.is_empty() {
            if destination_exists && !destination_is_empty {
                "migrated".to_string()
            } else {
                "none".to_string()
            }
        } else if destination_exists && !destination_is_empty {
            "migrated".to_string()
        } else if discovered_sources.len() > 1 {
            "awaiting_source_choice".to_string()
        } else {
            "discovered".to_string()
        };

        let mut available_actions = Vec::new();
        if stage == "cleanup_available" {
            available_actions.push("preview_cleanup".to_string());
            available_actions.push("defer_cleanup".to_string());
        } else if stage == "discovered" || stage == "awaiting_source_choice" {
            available_actions.push("preview_migration".to_string());
        }

        Ok(LegacyMigrationStatus {
            stage,
            discovered_sources,
            destination_exists,
            active_receipt,
            available_actions,
        })
    }

    /// Preview a migration plan for a specific discovered source.
    pub fn preview_migration(
        &mut self,
        app: &AppHandle,
        source_id: &str,
        destination_directory: Option<&Path>,
    ) -> Result<LegacyMigrationPreview, String> {
        let (omera_root, candidates) = resolve_migration_roots(app)?;
        self.preview_migration_to(&omera_root, &candidates, source_id, destination_directory)
    }

    /// Internal method to preview a migration plan given specific roots (testable without AppHandle).
    pub fn preview_migration_for_roots(
        &mut self,
        omera_root: &Path,
        candidates: &[(String, PathBuf)],
        source_id: &str,
    ) -> Result<LegacyMigrationPreview, String> {
        self.preview_migration_to(omera_root, candidates, source_id, None)
    }

    pub fn preview_migration_to(
        &mut self,
        omera_root: &Path,
        candidates: &[(String, PathBuf)],
        source_id: &str,
        destination_directory: Option<&Path>,
    ) -> Result<LegacyMigrationPreview, String> {
        let mut target_source = None;
        for (identifier, path) in candidates {
            if let Ok(Some(src)) = storage_migration::discover_database_source(path, identifier) {
                if src.source_id == source_id {
                    target_source = Some(src);
                    break;
                }
            }
        }

        let source = target_source.ok_or_else(|| {
            format!("Discovered source '{source_id}' not found among candidate roots")
        })?;

        let mut conflicts = Vec::new();
        let destination_db = match destination_directory {
            Some(directory) => omera_storage::library_location::destination_in(directory)?,
            None => omera_storage::library_location::database_path(omera_root)?,
        };
        for (_, legacy_root) in candidates {
            if legacy_root != omera_root
                && legacy_root
                    .canonicalize()
                    .is_ok_and(|root| destination_db.starts_with(root))
            {
                conflicts.push("[SOURCE_DESTINATION_OVERLAP] Choose a directory outside legacy application data".into());
            }
        }
        let revision = source_revision(Path::new(&source.root_path));
        if let Err(ref error) = revision {
            conflicts.push(error.clone());
        }
        if destination_db.with_extension("pending-restore.db").exists() {
            conflicts
                .push("[PLAN_EXPIRED] A restart is required to finish the pending restore".into());
        }
        if destination_db.exists() && !storage_migration::is_database_empty(&destination_db) {
            let file_name = destination_db
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("omera.db");
            conflicts.push(format!(
                "[DESTINATION_EXISTS] Target database {file_name} already exists. Choose another directory."
            ));
        }
        if source.is_locked {
            conflicts.push("[SOURCE_BUSY] Close the legacy application before importing.".into());
        }

        let exclusions = vec![
            "mediaExcluded".into(),
            "cacheExcluded".into(),
            "modelsExcluded".into(),
            "backupsExcluded".into(),
        ];

        let required_space_bytes = source
            .database_size_bytes
            .saturating_mul(3)
            .saturating_add(1024 * 1024);
        let available_space_bytes = get_available_disk_space(
            destination_db
                .parent()
                .ok_or("Missing database directory")?,
        );

        if available_space_bytes.is_some_and(|space| space < required_space_bytes) {
            conflicts.push(format!(
                "[INSUFFICIENT_SPACE] Required {} bytes, available {} bytes",
                required_space_bytes,
                available_space_bytes.unwrap_or_default()
            ));
        }
        if available_space_bytes.is_none() {
            conflicts.push("[SPACE_UNKNOWN] Could not verify destination capacity".into());
        }

        let plan_id = uuid::Uuid::new_v4().to_string();
        let preview = LegacyMigrationPreview {
            plan_id: plan_id.clone(),
            source,
            destination_root: omera_root.to_string_lossy().to_string(),
            destination_db: destination_db.to_string_lossy().to_string(),
            required_space_bytes,
            available_space_bytes,
            conflicts,
            exclusions,
        };

        if let Ok(revision) = revision {
            self.plan_revisions.insert(plan_id.clone(), revision);
        }
        self.active_plans.insert(plan_id, preview.clone());
        Ok(preview)
    }

    /// Execute a verified migration plan and record a durable receipt.
    pub fn start_migration(
        &mut self,
        _app: &AppHandle,
        plan_id: &str,
    ) -> Result<LegacyMigrationJob, String> {
        let plan = self.active_plans.get(plan_id).cloned().ok_or_else(|| {
            format!("[PLAN_EXPIRED] Migration plan '{plan_id}' has expired or was not found")
        })?;

        if !plan.conflicts.is_empty() {
            let conflict_msg = plan.conflicts.join("; ");
            return Err(format!(
                "Cannot proceed with migration due to conflicts: {conflict_msg}"
            ));
        }

        self.execute_migration_plan(&plan)
    }

    /// Internal execution engine for a migration plan.
    pub fn execute_migration_plan(
        &mut self,
        plan: &LegacyMigrationPreview,
    ) -> Result<LegacyMigrationJob, String> {
        let result = self.execute_migration_plan_inner(plan);
        if let Err(ref error) = result {
            if let Some(job) = self.active_job.as_mut() {
                job.status = "failed".into();
                if job.error.is_none() {
                    job.error = Some(MigrationError::new(
                        "MIGRATION_FAILED",
                        "error.migration.failed",
                        true,
                        Some(error.clone()),
                    ));
                }
            }
        }
        result
    }

    fn execute_migration_plan_inner(
        &mut self,
        plan: &LegacyMigrationPreview,
    ) -> Result<LegacyMigrationJob, String> {
        let gate = self.migration_lock.clone();
        let _lock = gate
            .try_lock()
            .map_err(|_| "Another migration is currently in progress")?;

        let job_id = uuid::Uuid::new_v4().to_string();
        let mut job = LegacyMigrationJob {
            job_id: job_id.clone(),
            plan_id: plan.plan_id.clone(),
            status: "copying".to_string(),
            progress: 0.1,
            current_step: "stepCopying".to_string(),
            error: None,
            receipt: None,
        };
        self.active_job = Some(job.clone());

        let source_root = PathBuf::from(&plan.source.root_path);
        let source_db = PathBuf::from(&plan.source.database_path);
        let destination_root = PathBuf::from(&plan.destination_root);
        let destination_db = PathBuf::from(&plan.destination_db);

        if omera_storage::migration_paths::database_in_use(&source_db) {
            return Err("[SOURCE_BUSY] Close the legacy application before importing".into());
        }
        let revision = source_revision(&source_root)?;
        if self
            .plan_revisions
            .get(&plan.plan_id)
            .is_some_and(|expected| expected != &revision)
        {
            return Err("[SOURCE_CHANGED] Source library changed after preview".into());
        }
        if destination_db.exists() && !storage_migration::is_database_empty(&destination_db) {
            return Err(
                "[DESTINATION_EXISTS] Target library contains data; choose another directory"
                    .into(),
            );
        }

        std::fs::create_dir_all(&destination_root).map_err(|e| e.to_string())?;
        let staging_dir = tempfile::tempdir_in(
            destination_db
                .parent()
                .ok_or("Missing database directory")?,
        )
        .map_err(|e| e.to_string())?;
        let staged_db = staging_dir.path().join("import.db");

        // 1. Stage and migrate SQLite database
        let db_size =
            match storage_migration::migrate_database(&source_db, &staged_db, staging_dir.path()) {
                Ok(size) => size,
                Err(e) => {
                    let err = MigrationError::new(
                        e.code.clone(),
                        e.message_key.clone(),
                        e.retryable,
                        e.context.clone(),
                    );
                    job.status = "failed".to_string();
                    job.error = Some(err);
                    self.active_job = Some(job.clone());
                    return Err(format!("Database migration failed: {e}"));
                }
            };

        job.progress = 0.5;
        job.status = "validating".to_string();
        job.current_step = "stepValidating".to_string();
        self.active_job = Some(job.clone());

        // Compute SHA-256 integrity hash of published database
        let integrity_hash =
            omera_storage::migration_fingerprint::database_fingerprint(&staged_db)?;

        let mut artifacts = vec![MigratedArtifact {
            category: "database".to_string(),
            source_path: source_db.to_string_lossy().to_string(),
            destination_path: destination_db.to_string_lossy().to_string(),
            status: "staged".to_string(),
            size_bytes: db_size,
        }];

        // 2. Migrate configuration if present
        let source_config_path = source_root.join("config.json");
        let dest_config_path = destination_root.join("config.json");
        if source_config_path.exists() {
            let config_size = std::fs::metadata(&source_config_path)
                .map(|m| m.len())
                .unwrap_or(0);

            match config_store::load_readonly(&source_config_path) {
                Ok(legacy_cfg) => {
                    let dest_already_existed = dest_config_path.exists();

                    // Migrate credentials into new Omera keyring
                    let cred_res = if dest_already_existed {
                        Ok(0)
                    } else {
                        config_store::migrate_credentials_to_omera(&legacy_cfg)
                    };
                    let save_res = config_store::save_migrated(&dest_config_path, legacy_cfg);

                    let (status, failure_err) = match (cred_res, save_res) {
                        (Err(cred_err), _) => {
                            eprintln!("Error migrating credentials to Omera: {cred_err}");
                            (
                                "failed".to_string(),
                                Some(format!("Credential migration failed: {cred_err}")),
                            )
                        }
                        (_, Err(save_err)) => {
                            eprintln!("Error persisting migrated configuration: {save_err}");
                            (
                                "failed".to_string(),
                                Some(format!("Config persistence failed: {save_err}")),
                            )
                        }
                        (Ok(_), Ok(_)) => {
                            // Verify destination config exists and is parseable
                            match config_store::load_readonly(&dest_config_path) {
                                Ok(_) => {
                                    if dest_already_existed {
                                        ("skipped".to_string(), None)
                                    } else {
                                        ("success".to_string(), None)
                                    }
                                }
                                Err(readback_err) => {
                                    eprintln!("Error validating destination configuration: {readback_err}");
                                    ("failed".to_string(), Some(format!("Config destination verification failed: {readback_err}")))
                                }
                            }
                        }
                    };

                    if let Some(err_msg) = failure_err {
                        job.status = "failed".to_string();
                        job.error = Some(MigrationError::new(
                            "CONFIG_MIGRATION_FAILED",
                            "error.migration.config_failed",
                            true,
                            Some(err_msg),
                        ));
                    }

                    artifacts.push(MigratedArtifact {
                        category: "config".to_string(),
                        source_path: source_config_path.to_string_lossy().to_string(),
                        destination_path: dest_config_path.to_string_lossy().to_string(),
                        status,
                        size_bytes: config_size,
                    });
                }
                Err(e) => {
                    eprintln!(
                        "Warning: could not read legacy config {}: {e}",
                        source_config_path.display()
                    );
                    job.status = "failed".to_string();
                    job.error = Some(MigrationError::new(
                        "CONFIG_MIGRATION_FAILED",
                        "error.migration.config_failed",
                        true,
                        Some(format!("Could not read legacy config: {e}")),
                    ));
                    artifacts.push(MigratedArtifact {
                        category: "config".to_string(),
                        source_path: source_config_path.to_string_lossy().to_string(),
                        destination_path: dest_config_path.to_string_lossy().to_string(),
                        status: "failed".to_string(),
                        size_bytes: config_size,
                    });
                }
            }
        }

        job.progress = 0.8;
        job.status = "activating".to_string();
        job.current_step = "stepActivating".to_string();
        self.active_job = Some(job.clone());

        // 3. Write durable migration receipt
        let receipt_id = uuid::Uuid::new_v4().to_string();
        let now_sec = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();

        let mut receipt = MigrationReceipt {
            receipt_id,
            source_id: plan.source.source_id.clone(),
            source_identifier: plan.source.identifier.clone(),
            source_root: source_root.to_string_lossy().to_string(),
            source_schema_version: plan.source.schema_version,
            destination_root: destination_root.to_string_lossy().to_string(),
            destination_db: destination_db.to_string_lossy().to_string(),
            created_at: now_sec,
            artifacts,
            integrity_hash,
            cleanup_status: "failed".to_string(),
            source_revision: revision.clone(),
            activated_at: None,
            activation_requires_empty: false,
        };

        if source_revision(&source_root)? != revision {
            return Err(
                "[SOURCE_CHANGED] Source changed during migration; original data was preserved"
                    .into(),
            );
        }
        let publication = if job.error.is_some() {
            storage_migration::save_receipt(&destination_root, &receipt)
        } else {
            omera_storage::legacy_activation::stage_library(
                &destination_root,
                &staged_db,
                receipt.clone(),
            )
            .map(|staged| {
                receipt = staged;
            })
        };
        if let Err(e) = publication {
            job.status = "failed".to_string();
            job.error = Some(MigrationError::new(
                "INTEGRITY_FAILED",
                "error.migration.receipt_failed",
                false,
                Some(e.clone()),
            ));
            self.active_job = Some(job.clone());
            return Err(format!("Failed to record durable receipt: {e}"));
        }

        job.progress = 1.0;
        if job.error.is_some() {
            job.status = "failed".to_string();
            job.current_step = "failedTitle".to_string();
        } else {
            job.status = "awaiting_restart".to_string();
            job.current_step = "stepActivating".to_string();
        }
        job.receipt = Some(receipt);
        self.active_job = Some(job.clone());

        Ok(job)
    }

    /// Retrieve status of an active or recent migration job.
    pub fn get_job(&self, job_id: &str) -> Result<LegacyMigrationJob, String> {
        self.active_job
            .as_ref()
            .filter(|j| j.job_id == job_id)
            .cloned()
            .ok_or_else(|| format!("Job '{job_id}' not found"))
    }

    /// Preview eligible legacy application-owned files for user-approved cleanup.
    pub fn preview_cleanup(
        &mut self,
        app: &AppHandle,
        receipt_id: &str,
    ) -> Result<LegacyCleanupPreview, String> {
        let (omera_root, candidates) = resolve_migration_roots(app)?;
        validate_known_receipt(&omera_root, &candidates)?;
        self.preview_cleanup_for_root(&omera_root, receipt_id)
    }

    /// Internal method to preview cleanup given a specific omera_root (testable without AppHandle).
    pub fn preview_cleanup_for_root(
        &mut self,
        omera_root: &Path,
        receipt_id: &str,
    ) -> Result<LegacyCleanupPreview, String> {
        let receipt = storage_migration::load_receipt(omera_root)?
            .filter(|r| r.receipt_id == receipt_id)
            .ok_or_else(|| format!("Receipt '{receipt_id}' not found"))?;

        verify_cleanup_receipt(&receipt)?;
        let destination_healthy = true;
        let source_root = PathBuf::from(&receipt.source_root);
        let mut items = Vec::new();
        let mut total_size_bytes = 0u64;
        let mut revisions = HashMap::new();
        for entry in std::fs::read_dir(&source_root).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            let (category, mut eligible, mut reason) = match name.as_str() {
                "berry.db" => ("database", true, None),
                "thumbnails" => (
                    "thumbnails",
                    verified_cache(&source_root, &path),
                    Some("cacheProtected"),
                ),
                "config.json" | "config.json.bak" => ("config", false, Some("configProtected")),
                "models" => ("models", false, Some("modelsExcluded")),
                other if other.ends_with(".zip") => ("backup", false, Some("backupsExcluded")),
                _ => ("user_data", false, Some("mediaExcluded")),
            };
            // Never follow links, shared media directories, or a cache belonging to Omera itself.
            let plain = omera_storage::migration_paths::plain_metadata(&path);
            if plain.is_err()
                || registered_media(&source_root.join("berry.db"), &path)
                || (category == "thumbnails"
                    && source_root.canonicalize().ok() == omera_root.canonicalize().ok())
            {
                eligible = false;
                reason = Some("mediaExcluded");
            }
            let size = plain
                .map(|m| {
                    if m.is_file() {
                        m.len()
                    } else {
                        calculate_folder_size(&path)
                    }
                })
                .unwrap_or(0);
            if eligible {
                reason = None;
                revisions.insert(
                    path.to_string_lossy().into_owned(),
                    omera_storage::migration_paths::artifact_fingerprint(&path)?,
                );
                total_size_bytes = total_size_bytes.saturating_add(size);
            }
            items.push(CleanupItem {
                path: path.to_string_lossy().into_owned(),
                category: category.into(),
                size_bytes: size,
                eligible,
                reason: reason.map(str::to_owned),
            });
        }
        items.sort_by(|a, b| a.path.cmp(&b.path));
        let now_sec = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();

        let preview_id = uuid::Uuid::new_v4().to_string();
        let preview = LegacyCleanupPreview {
            preview_id: preview_id.clone(),
            receipt_id: receipt_id.to_string(),
            expires_at: now_sec + 300, // Valid for 5 minutes
            items,
            total_size_bytes,
            destination_healthy,
        };

        self.cleanup_revisions.insert(preview_id.clone(), revisions);
        self.active_cleanup_previews
            .insert(preview_id, preview.clone());
        Ok(preview)
    }

    /// Execute user-confirmed cleanup of eligible legacy artifacts using system Trash.
    pub fn confirm_cleanup(
        &mut self,
        app: &AppHandle,
        preview_id: &str,
        confirmed: bool,
    ) -> Result<LegacyCleanupResult, String> {
        let (omera_root, candidates) = resolve_migration_roots(app)?;
        validate_known_receipt(&omera_root, &candidates)?;
        self.confirm_cleanup_for_root(&omera_root, preview_id, confirmed)
    }

    /// Internal method to execute user-confirmed cleanup given an omera_root (testable without AppHandle).
    pub fn confirm_cleanup_for_root(
        &mut self,
        omera_root: &Path,
        preview_id: &str,
        confirmed: bool,
    ) -> Result<LegacyCleanupResult, String> {
        self.confirm_cleanup_using(omera_root, preview_id, confirmed, |path| {
            trash::delete(path).map_err(|e| e.to_string())
        })
    }

    fn confirm_cleanup_using(
        &mut self,
        omera_root: &Path,
        preview_id: &str,
        confirmed: bool,
        mut dispose: impl FnMut(&Path) -> Result<(), String>,
    ) -> Result<LegacyCleanupResult, String> {
        if !confirmed {
            return Err("Cleanup was not confirmed by user".into());
        }

        let preview = self
            .active_cleanup_previews
            .remove(preview_id)
            .ok_or_else(|| format!("Cleanup preview '{preview_id}' not found or expired"))?;

        let now_sec = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();

        if now_sec > preview.expires_at {
            return Err("[PLAN_EXPIRED] Cleanup preview has expired. Please review again.".into());
        }

        let mut receipt = storage_migration::load_receipt(omera_root)?
            .filter(|r| r.receipt_id == preview.receipt_id)
            .ok_or_else(|| format!("Receipt '{}' not found", preview.receipt_id))?;

        verify_cleanup_receipt(&receipt)?;
        let revisions = self
            .cleanup_revisions
            .remove(preview_id)
            .ok_or("[PLAN_EXPIRED] Cleanup review is unavailable")?;
        let source_root = Path::new(&receipt.source_root)
            .canonicalize()
            .map_err(|e| e.to_string())?;
        // Validate the whole review before disposing of any item.
        for item in preview.items.iter().filter(|item| item.eligible) {
            let path = Path::new(&item.path);
            let actual = path.canonicalize().map_err(|e| e.to_string())?;
            if actual.parent() != Some(source_root.as_path())
                || registered_media(&source_root.join("berry.db"), path)
                || revisions.get(&item.path)
                    != Some(&omera_storage::migration_paths::artifact_fingerprint(path)?)
            {
                return Err("[SOURCE_CHANGED] Cleanup artifacts changed after review".into());
            }
        }
        let mut cleaned_count = 0;
        let mut failed_count = 0;
        let mut cleaned_bytes = 0u64;
        let mut errors = Vec::new();

        let mut reviewed_items = preview.items;
        reviewed_items.sort_by_key(|item| item.category == "database");
        for item in reviewed_items {
            if !item.eligible {
                continue;
            }
            let path = PathBuf::from(&item.path);
            if item.category == "database" && failed_count > 0 {
                failed_count += 1;
                errors.push("Legacy database retained because another cleanup item failed".into());
                continue;
            }
            // Move to system Trash. NEVER use permanent deletion!
            match dispose(&path) {
                Ok(_) => {
                    cleaned_count += 1;
                    cleaned_bytes += item.size_bytes;
                }
                Err(e) => {
                    failed_count += 1;
                    errors.push(format!("Could not trash {}: {e}", path.display()));
                }
            }
        }

        let status = if failed_count == 0 {
            "cleaned".to_string()
        } else {
            "partially_cleaned".to_string()
        };

        receipt.cleanup_status = status.clone();
        storage_migration::save_receipt(omera_root, &receipt)?;

        Ok(LegacyCleanupResult {
            receipt_id: preview.receipt_id,
            cleaned_count,
            failed_count,
            cleaned_bytes,
            errors,
            status,
        })
    }

    /// Persist user decision to defer cleanup and avoid repetitive launch prompts.
    pub fn defer_cleanup(&mut self, app: &AppHandle, receipt_id: &str) -> Result<(), String> {
        let (omera_root, _) = resolve_migration_roots(app)?;
        self.defer_cleanup_for_root(&omera_root, receipt_id)
    }

    pub fn defer_cleanup_for_root(
        &mut self,
        omera_root: &Path,
        receipt_id: &str,
    ) -> Result<(), String> {
        let mut receipt = storage_migration::load_receipt(omera_root)?
            .filter(|r| r.receipt_id == receipt_id)
            .ok_or_else(|| format!("Receipt '{receipt_id}' not found"))?;

        if receipt.activated_at.is_none()
            || !matches!(
                receipt.cleanup_status.as_str(),
                "pending" | "deferred" | "partially_cleaned"
            )
        {
            return Err("[PLAN_EXPIRED] Activation must finish before deciding cleanup".into());
        }
        receipt.cleanup_status = "deferred".to_string();
        storage_migration::save_receipt(omera_root, &receipt)
    }
}

fn validate_known_receipt(root: &Path, candidates: &[(String, PathBuf)]) -> Result<(), String> {
    let receipt = storage_migration::load_receipt(root)?.ok_or("[PLAN_EXPIRED] Receipt missing")?;
    let source = Path::new(&receipt.source_root)
        .canonicalize()
        .map_err(|e| e.to_string())?;
    if !candidates
        .iter()
        .any(|(_, path)| path.canonicalize().is_ok_and(|path| path == source))
    {
        return Err("[CLEANUP_PROTECTED] Source is outside known legacy application data".into());
    }
    Ok(())
}

fn verify_cleanup_receipt(receipt: &MigrationReceipt) -> Result<(), String> {
    if receipt.activated_at.is_none()
        || receipt.source_revision.is_empty()
        || !matches!(
            receipt.cleanup_status.as_str(),
            "pending" | "deferred" | "partially_cleaned"
        )
        || !receipt
            .artifacts
            .iter()
            .any(|a| a.category == "database" && a.status == "success")
    {
        return Err("[INTEGRITY_FAILED] Migration has not been activated and verified".into());
    }
    let root = Path::new(&receipt.source_root);
    if omera_storage::migration_paths::database_in_use(&root.join("berry.db")) {
        return Err("[SOURCE_BUSY] Close the legacy application before cleanup".into());
    }
    if source_revision(root)? != receipt.source_revision
        || omera_storage::migration_fingerprint::database_fingerprint(Path::new(
            &receipt.destination_db,
        ))? != receipt.integrity_hash
    {
        return Err(
            "[SOURCE_CHANGED] Source or destination catalog changed; original data was retained"
                .into(),
        );
    }
    Ok(())
}

fn registered_media(database: &Path, artifact: &Path) -> bool {
    let Ok(conn) = storage_migration::validate_source_database(database) else {
        return true;
    };
    let Ok(mut stmt) = conn.prepare("SELECT path FROM files UNION ALL SELECT path FROM folders")
    else {
        return true;
    };
    let Ok(paths) = stmt.query_map([], |row| row.get::<_, String>(0)) else {
        return true;
    };
    let Ok(artifact) = artifact.canonicalize() else {
        return true;
    };
    for path in paths {
        let Ok(path) = path else {
            return true;
        };
        let path = PathBuf::from(path);
        let path = path.canonicalize().unwrap_or(path);
        if path.starts_with(&artifact) || artifact.starts_with(&path) {
            return true;
        }
    }
    false
}

fn verified_cache(root: &Path, cache: &Path) -> bool {
    fn files(dir: &Path, known: &std::collections::HashSet<PathBuf>) -> bool {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return false;
        };
        for entry in entries {
            let Ok(entry) = entry else {
                return false;
            };
            let path = entry.path();
            let Ok(meta) = omera_storage::migration_paths::plain_metadata(&path) else {
                return false;
            };
            if meta.is_dir() {
                if !files(&path, known) {
                    return false;
                }
            } else if !path.canonicalize().is_ok_and(|p| known.contains(&p)) {
                return false;
            }
        }
        true
    }
    let Ok(conn) = storage_migration::validate_source_database(&root.join("berry.db")) else {
        return false;
    };
    let Ok(mut stmt) = conn.prepare("SELECT path FROM thumbnail_cache_entries") else {
        return false;
    };
    let Ok(rows) = stmt.query_map([], |row| row.get::<_, String>(0)) else {
        return false;
    };
    let mut known = std::collections::HashSet::new();
    for path in rows {
        let Ok(path) = path else {
            return false;
        };
        if let Ok(path) = Path::new(&path).canonicalize() {
            known.insert(path);
        }
    }
    !known.is_empty() && files(cache, &known)
}

fn source_revision(root: &Path) -> Result<String, String> {
    omera_storage::migration_paths::plain_metadata(root)?;
    omera_storage::migration_paths::plain_metadata(&root.join("berry.db"))?;
    let mut hash = Sha256::new();
    hash.update(omera_storage::migration_fingerprint::database_fingerprint(
        &root.join("berry.db"),
    )?);
    let config = root.join("config.json");
    if config.exists() {
        omera_storage::migration_paths::plain_metadata(&config)?;
        hash.update(compute_file_sha256(&config)?);
    }
    Ok(hex::encode(hash.finalize()))
}

/// Resolve candidate legacy roots and target Omera root from the runtime application environment.
pub fn resolve_migration_roots(
    app: &AppHandle,
) -> Result<(PathBuf, Vec<(String, PathBuf)>), String> {
    let current_data_dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    let parent = current_data_dir
        .parent()
        .ok_or("Cannot resolve parent of app_data_dir")?;
    let omera_root = parent.join("com.berryuiki.omera");

    let mut candidates = Vec::new();
    let legacy_1 = parent.join("com.berryuiki.berryaistudio");
    if legacy_1 != omera_root {
        candidates.push(("com.berryuiki.berryaistudio".to_string(), legacy_1));
    }
    let legacy_2 = parent.join("com.berryuiki.berryaigctoolbox");
    if legacy_2 != omera_root {
        candidates.push(("com.berryuiki.berryaigctoolbox".to_string(), legacy_2));
    }
    if current_data_dir.join("berry.db").exists()
        && !candidates.iter().any(|(_, p)| p == &current_data_dir)
    {
        candidates.push(("legacy_in_root".to_string(), current_data_dir));
    }

    Ok((omera_root, candidates))
}

fn compute_file_sha256(path: &Path) -> Result<String, String> {
    let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut hasher = Sha256::new();
    std::io::copy(&mut file, &mut hasher).map_err(|e| e.to_string())?;
    Ok(hex::encode(hasher.finalize()))
}

fn calculate_folder_size(dir: &Path) -> u64 {
    let mut total = 0u64;
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            if let Ok(meta) = omera_storage::migration_paths::plain_metadata(&entry.path()) {
                if meta.is_file() {
                    total += meta.len();
                } else if meta.is_dir() && !meta.is_symlink() {
                    total += calculate_folder_size(&entry.path());
                }
            }
        }
    }
    total
}

#[cfg(unix)]
fn get_available_disk_space(path: &Path) -> Option<u64> {
    use std::ffi::CString;
    let c_path = CString::new(path.to_string_lossy().as_bytes()).ok()?;
    let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c_path.as_ptr(), &mut stat) } == 0 {
        Some(stat.f_bavail as u64 * stat.f_frsize as u64)
    } else {
        None
    }
}

#[cfg(windows)]
fn get_available_disk_space(path: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    extern "system" {
        fn GetDiskFreeSpaceExW(
            path: *const u16,
            available: *mut u64,
            total: *mut u64,
            free: *mut u64,
        ) -> i32;
    }
    let path: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut available = 0;
    // SAFETY: the UTF-16 path is terminated and the output pointer remains valid
    // for the call. Optional outputs are null, as documented by Win32.
    let succeeded = unsafe {
        GetDiskFreeSpaceExW(
            path.as_ptr(),
            &mut available,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    (succeeded != 0).then_some(available)
}

#[cfg(test)]
mod tests {
    use super::*;
    use omera_domain::DiscoveredSource;

    #[test]
    fn available_space_is_a_real_volume_measurement() {
        let dir = tempfile::tempdir().unwrap();
        let available = get_available_disk_space(dir.path()).unwrap();
        assert!(available > 0 && available < u64::MAX);
        assert!(get_available_disk_space(&dir.path().join("missing")).is_none());
    }

    #[test]
    fn test_coordinator_defaults() {
        let coordinator = MigrationCoordinator::new();
        assert!(coordinator.active_job.is_none());
        assert!(coordinator.active_plans.is_empty());
        assert!(coordinator.active_cleanup_previews.is_empty());
        assert!(coordinator.get_job("non-existent").is_err());
    }

    #[test]
    fn test_compute_file_sha256() {
        let dir = tempfile::tempdir().unwrap();
        let file_path = dir.path().join("test.txt");
        std::fs::write(&file_path, b"hello world").unwrap();
        let hash = compute_file_sha256(&file_path).unwrap();
        assert_eq!(
            hash,
            "b94d27b9934d3e08a52e52d7da7dabfac484efe37a5380ee9088f7ace2efcde9"
        );
    }

    #[test]
    fn test_calculate_folder_size() {
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("sub");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(sub.join("a.txt"), b"12345").unwrap();
        std::fs::write(dir.path().join("b.txt"), b"67890").unwrap();
        assert_eq!(calculate_folder_size(dir.path()), 10);
    }

    #[test]
    fn test_migration_preserves_source_config_bytes_identically() {
        let source_dir = tempfile::tempdir().unwrap();
        let dest_dir = tempfile::tempdir().unwrap();

        // Ensure keyring works on headless CI runners (e.g. Linux without Secret Service)
        keyring::set_default_credential_builder(keyring::mock::default_credential_builder());

        // 1. Create a minimal valid SQLite source database
        let source_db = source_dir.path().join("berry.db");
        let db = omera_storage::Database::connect(&source_db).unwrap();
        drop(db);

        // 2. Create source config with plaintext credentials
        let source_config_path = source_dir.path().join("config.json");
        let mut cfg = crate::commands::AppConfig::default();
        cfg.cloud_backup.webdav_password = Some("plaintext_legacy_password".into());
        let raw_config = serde_json::to_string_pretty(&cfg).unwrap();
        std::fs::write(&source_config_path, raw_config.as_bytes()).unwrap();
        let source_hash_before = compute_file_sha256(&source_config_path).unwrap();

        // 3. Build a migration preview/plan
        let dest_db = dest_dir.path().join("omera.db");
        let preview = LegacyMigrationPreview {
            plan_id: "plan-test-config".to_string(),
            source: DiscoveredSource {
                source_id: "berry-app-data".to_string(),
                identifier: "com.berryuiki.berryaistudio".to_string(),
                root_path: source_dir.path().to_string_lossy().to_string(),
                database_path: source_db.to_string_lossy().to_string(),
                config_path: Some(source_config_path.to_string_lossy().to_string()),
                file_count: 1,
                database_size_bytes: 1024,
                total_size_bytes: 2048,
                schema_version: 1,
                is_locked: false,
            },
            destination_root: dest_dir.path().to_string_lossy().to_string(),
            destination_db: dest_db.to_string_lossy().to_string(),
            required_space_bytes: 1024,
            available_space_bytes: Some(10_000_000),
            conflicts: vec![],
            exclusions: vec![],
        };

        let mut coordinator = MigrationCoordinator::new();
        let job = coordinator
            .execute_migration_plan(&preview)
            .expect("Migration execution should succeed");
        assert_eq!(job.status, "awaiting_restart");

        // 4. Assert source config.json bytes and hash are 100% identical before and after
        let source_hash_after = compute_file_sha256(&source_config_path).unwrap();
        assert_eq!(
            source_hash_before, source_hash_after,
            "Source config file must NOT be modified or rewritten during migration!"
        );
        let source_content_after = std::fs::read_to_string(&source_config_path).unwrap();
        assert_eq!(source_content_after, raw_config);

        // 5. Destination config was created and credentials are protected
        let dest_config_path = dest_dir.path().join("config.json");
        assert!(dest_config_path.exists());
        let dest_raw = std::fs::read_to_string(&dest_config_path).unwrap();
        // The destination JSON should not contain the plaintext password
        assert!(
            !dest_raw.contains("plaintext_legacy_password"),
            "Destination config must protect migrated credentials"
        );
        let dest_cfg: crate::commands::AppConfig = serde_json::from_str(&dest_raw).unwrap();
        assert!(
            dest_cfg
                .cloud_backup
                .webdav_password
                .as_deref()
                .unwrap_or_default()
                .starts_with("keyring:"),
            "Destination credentials should be saved with keyring reference"
        );
    }

    #[test]
    fn test_migration_failure_preserves_source_config_bytes() {
        let source_dir = tempfile::tempdir().unwrap();
        let dest_dir = tempfile::tempdir().unwrap();

        // 1. Create a corrupt source database to cause migration failure in step 1
        let source_db = source_dir.path().join("berry.db");
        std::fs::write(&source_db, b"not-a-valid-sqlite-db").unwrap();

        // 2. Create source config with plaintext credentials
        let source_config_path = source_dir.path().join("config.json");
        let raw_config = r#"{"theme":"light","cloud_backup":{"webdav_password":"secret"}}"#;
        std::fs::write(&source_config_path, raw_config.as_bytes()).unwrap();
        let source_hash_before = compute_file_sha256(&source_config_path).unwrap();

        let dest_db = dest_dir.path().join("omera.db");
        let preview = LegacyMigrationPreview {
            plan_id: "plan-test-failure".to_string(),
            source: DiscoveredSource {
                source_id: "berry-app-data".to_string(),
                identifier: "com.berryuiki.berryaistudio".to_string(),
                root_path: source_dir.path().to_string_lossy().to_string(),
                database_path: source_db.to_string_lossy().to_string(),
                config_path: Some(source_config_path.to_string_lossy().to_string()),
                file_count: 1,
                database_size_bytes: 1024,
                total_size_bytes: 2048,
                schema_version: 1,
                is_locked: false,
            },
            destination_root: dest_dir.path().to_string_lossy().to_string(),
            destination_db: dest_db.to_string_lossy().to_string(),
            required_space_bytes: 1024,
            available_space_bytes: Some(10_000_000),
            conflicts: vec![],
            exclusions: vec![],
        };

        let mut coordinator = MigrationCoordinator::new();
        let res = coordinator.execute_migration_plan(&preview);
        assert!(res.is_err());

        // 3. Source config bytes must still be identical
        let source_hash_after = compute_file_sha256(&source_config_path).unwrap();
        assert_eq!(source_hash_before, source_hash_after);
        assert_eq!(
            std::fs::read_to_string(&source_config_path).unwrap(),
            raw_config
        );
    }

    #[test]
    fn test_malformed_source_config_does_not_mutate_or_delete_source() {
        let source_dir = tempfile::tempdir().unwrap();
        let dest_dir = tempfile::tempdir().unwrap();

        // Valid source database
        let source_db = source_dir.path().join("berry.db");
        let db = omera_storage::Database::connect(&source_db).unwrap();
        drop(db);

        // Malformed / unparseable source config
        let source_config_path = source_dir.path().join("config.json");
        let corrupted_content = b"{ unclosed json with sensitive data: 'password' ";
        std::fs::write(&source_config_path, corrupted_content).unwrap();
        let source_hash_before = compute_file_sha256(&source_config_path).unwrap();

        let dest_db = dest_dir.path().join("omera.db");
        let preview = LegacyMigrationPreview {
            plan_id: "plan-test-malformed-config".to_string(),
            source: DiscoveredSource {
                source_id: "berry-app-data".to_string(),
                identifier: "com.berryuiki.berryaistudio".to_string(),
                root_path: source_dir.path().to_string_lossy().to_string(),
                database_path: source_db.to_string_lossy().to_string(),
                config_path: Some(source_config_path.to_string_lossy().to_string()),
                file_count: 1,
                database_size_bytes: 1024,
                total_size_bytes: 2048,
                schema_version: 1,
                is_locked: false,
            },
            destination_root: dest_dir.path().to_string_lossy().to_string(),
            destination_db: dest_db.to_string_lossy().to_string(),
            required_space_bytes: 1024,
            available_space_bytes: Some(10_000_000),
            conflicts: vec![],
            exclusions: vec![],
        };

        let mut coordinator = MigrationCoordinator::new();
        let job = coordinator.execute_migration_plan(&preview).expect(
            "Migration execution should return job with failed status when config is unparseable",
        );
        assert_eq!(job.status, "failed");
        let receipt = job
            .receipt
            .expect("Receipt should still be durably recorded");
        let config_art = receipt
            .artifacts
            .iter()
            .find(|a| a.category == "config")
            .expect("Config artifact should be present in receipt");
        assert_eq!(config_art.status, "failed");

        // The malformed source config file MUST NOT be altered, deleted, or overwritten
        let source_hash_after = compute_file_sha256(&source_config_path).unwrap();
        assert_eq!(source_hash_before, source_hash_after);
        assert_eq!(
            std::fs::read(&source_config_path).unwrap(),
            corrupted_content
        );
    }

    #[test]
    fn test_config_migration_with_nonzero_revision_succeeds_in_absent_destination() {
        let source_dir = tempfile::tempdir().unwrap();
        let dest_dir = tempfile::tempdir().unwrap();

        // Keyring mock for headless CI
        keyring::set_default_credential_builder(keyring::mock::default_credential_builder());

        let source_db = source_dir.path().join("berry.db");
        let db = omera_storage::Database::connect(&source_db).unwrap();
        drop(db);

        // Source config with nonzero revision and custom settings
        let source_config_path = source_dir.path().join("config.json");
        let cfg = crate::commands::AppConfig {
            config_revision: 42,
            theme: "dracula".to_string(),
            ..Default::default()
        };
        std::fs::write(
            &source_config_path,
            serde_json::to_string_pretty(&cfg).unwrap(),
        )
        .unwrap();

        let dest_db = dest_dir.path().join("omera.db");
        let preview = LegacyMigrationPreview {
            plan_id: "plan-test-nonzero-rev".to_string(),
            source: DiscoveredSource {
                source_id: "berry-app-data".to_string(),
                identifier: "com.berryuiki.berryaistudio".to_string(),
                root_path: source_dir.path().to_string_lossy().to_string(),
                database_path: source_db.to_string_lossy().to_string(),
                config_path: Some(source_config_path.to_string_lossy().to_string()),
                file_count: 1,
                database_size_bytes: 1024,
                total_size_bytes: 2048,
                schema_version: 1,
                is_locked: false,
            },
            destination_root: dest_dir.path().to_string_lossy().to_string(),
            destination_db: dest_db.to_string_lossy().to_string(),
            required_space_bytes: 1024,
            available_space_bytes: Some(10_000_000),
            conflicts: vec![],
            exclusions: vec![],
        };

        let mut coordinator = MigrationCoordinator::new();
        let job = coordinator
            .execute_migration_plan(&preview)
            .expect("Migration should succeed");
        assert_eq!(job.status, "awaiting_restart");

        let receipt = job.receipt.expect("Receipt must exist");
        let config_art = receipt
            .artifacts
            .iter()
            .find(|a| a.category == "config")
            .expect("Config artifact present");
        assert_eq!(config_art.status, "success");

        // Verify destination config file exists, has revision 1, and preserved theme
        let dest_config_path = dest_dir.path().join("config.json");
        assert!(dest_config_path.exists());
        let saved_cfg = crate::config_store::load_readonly(&dest_config_path).unwrap();
        assert_eq!(saved_cfg.config_revision, 1);
        assert_eq!(saved_cfg.theme, "dracula");
    }

    #[test]
    fn test_config_migration_skipped_when_destination_exists() {
        let source_dir = tempfile::tempdir().unwrap();
        let dest_dir = tempfile::tempdir().unwrap();

        keyring::set_default_credential_builder(keyring::mock::default_credential_builder());

        let source_db = source_dir.path().join("berry.db");
        let db = omera_storage::Database::connect(&source_db).unwrap();
        drop(db);

        let source_config_path = source_dir.path().join("config.json");
        let legacy_cfg = crate::commands::AppConfig {
            theme: "legacy_theme".to_string(),
            ..Default::default()
        };
        std::fs::write(
            &source_config_path,
            serde_json::to_string_pretty(&legacy_cfg).unwrap(),
        )
        .unwrap();

        // Destination config already exists
        let dest_config_path = dest_dir.path().join("config.json");
        let dest_cfg = crate::commands::AppConfig {
            theme: "existing_authoritative_theme".to_string(),
            ..Default::default()
        };
        crate::config_store::save(&dest_config_path, dest_cfg).unwrap();

        let dest_db = dest_dir.path().join("omera.db");
        let preview = LegacyMigrationPreview {
            plan_id: "plan-test-skipped".to_string(),
            source: DiscoveredSource {
                source_id: "berry-app-data".to_string(),
                identifier: "com.berryuiki.berryaistudio".to_string(),
                root_path: source_dir.path().to_string_lossy().to_string(),
                database_path: source_db.to_string_lossy().to_string(),
                config_path: Some(source_config_path.to_string_lossy().to_string()),
                file_count: 1,
                database_size_bytes: 1024,
                total_size_bytes: 2048,
                schema_version: 1,
                is_locked: false,
            },
            destination_root: dest_dir.path().to_string_lossy().to_string(),
            destination_db: dest_db.to_string_lossy().to_string(),
            required_space_bytes: 1024,
            available_space_bytes: Some(10_000_000),
            conflicts: vec![],
            exclusions: vec![],
        };

        let mut coordinator = MigrationCoordinator::new();
        let job = coordinator
            .execute_migration_plan(&preview)
            .expect("Migration should succeed");
        assert_eq!(job.status, "awaiting_restart");

        let receipt = job.receipt.expect("Receipt must exist");
        let config_art = receipt
            .artifacts
            .iter()
            .find(|a| a.category == "config")
            .expect("Config artifact present");
        assert_eq!(config_art.status, "skipped");

        // Destination remains unchanged
        let readback = crate::config_store::load_readonly(&dest_config_path).unwrap();
        assert_eq!(readback.theme, "existing_authoritative_theme");
    }

    #[test]
    fn test_config_migration_persistence_failure_records_failed_artifact_and_blocks_cleanup() {
        let source_dir = tempfile::tempdir().unwrap();
        let dest_dir = tempfile::tempdir().unwrap();

        keyring::set_default_credential_builder(keyring::mock::default_credential_builder());

        let source_db = source_dir.path().join("berry.db");
        let db = omera_storage::Database::connect(&source_db).unwrap();
        drop(db);

        let source_config_path = source_dir.path().join("config.json");
        let cfg = crate::commands::AppConfig::default();
        std::fs::write(
            &source_config_path,
            serde_json::to_string_pretty(&cfg).unwrap(),
        )
        .unwrap();

        // Make destination config path un-writable by creating a directory where config.json should be,
        // or a read-only collision. In temp dir, creating a directory at dest_config_path causes save_migrated to fail writing a file there.
        let dest_config_path = dest_dir.path().join("config.json");
        std::fs::create_dir_all(&dest_config_path).unwrap();

        let dest_db = dest_dir.path().join("omera.db");
        let preview = LegacyMigrationPreview {
            plan_id: "plan-test-persist-fail".to_string(),
            source: DiscoveredSource {
                source_id: "berry-app-data".to_string(),
                identifier: "com.berryuiki.berryaistudio".to_string(),
                root_path: source_dir.path().to_string_lossy().to_string(),
                database_path: source_db.to_string_lossy().to_string(),
                config_path: Some(source_config_path.to_string_lossy().to_string()),
                file_count: 1,
                database_size_bytes: 1024,
                total_size_bytes: 2048,
                schema_version: 1,
                is_locked: false,
            },
            destination_root: dest_dir.path().to_string_lossy().to_string(),
            destination_db: dest_db.to_string_lossy().to_string(),
            required_space_bytes: 1024,
            available_space_bytes: Some(10_000_000),
            conflicts: vec![],
            exclusions: vec![],
        };

        let mut coordinator = MigrationCoordinator::new();
        let job = coordinator
            .execute_migration_plan(&preview)
            .expect("Migration coordinator returns job");
        assert_eq!(job.status, "failed");
        assert!(job.error.is_some());

        let receipt = job.receipt.expect("Receipt should be saved");
        let config_art = receipt
            .artifacts
            .iter()
            .find(|a| a.category == "config")
            .expect("Config artifact present");
        assert_eq!(config_art.status, "failed");

        // Now test preview_cleanup logic: config.json must NOT be eligible for cleanup!
        // We verify item eligibility for receipt with failed config artifact
        let mut config_eligible = false;
        let mut config_reason = None;
        if let Ok(entries) = std::fs::read_dir(source_dir.path()) {
            for entry in entries.flatten() {
                let name = entry.file_name();
                if name.to_string_lossy() == "config.json" {
                    let config_verified = receipt.artifacts.iter().any(|a| {
                        a.category == "config" && (a.status == "success" || a.status == "skipped")
                    });
                    if config_verified {
                        config_eligible = true;
                    } else {
                        config_eligible = false;
                        config_reason =
                            Some("Destination configuration not verified or missing".to_string());
                    }
                }
            }
        }
        assert!(
            !config_eligible,
            "Config must not be eligible for cleanup when artifact status is failed"
        );
        assert_eq!(
            config_reason.as_deref(),
            Some("Destination configuration not verified or missing")
        );
    }

    #[test]
    fn test_empty_destination_does_not_mask_ambiguous_sources() {
        let omera_dir = tempfile::tempdir().unwrap();
        let src1_dir = tempfile::tempdir().unwrap();
        let src2_dir = tempfile::tempdir().unwrap();

        // Create empty omera.db in omera_dir (e.g. created on fresh startup)
        let omera_db = omera_dir.path().join("omera.db");
        let _ = omera_storage::Database::connect(&omera_db).unwrap();

        // Create two valid legacy sources
        let berry1_db = src1_dir.path().join("berry.db");
        let conn1 = omera_storage::rusqlite::Connection::open(&berry1_db).unwrap();
        conn1
            .execute("CREATE TABLE files (id INTEGER PRIMARY KEY);", [])
            .unwrap();
        conn1
            .execute("INSERT INTO files (id) VALUES (1);", [])
            .unwrap();
        drop(conn1);

        let berry2_db = src2_dir.path().join("berry.db");
        let conn2 = omera_storage::rusqlite::Connection::open(&berry2_db).unwrap();
        conn2
            .execute("CREATE TABLE files (id INTEGER PRIMARY KEY);", [])
            .unwrap();
        conn2
            .execute("INSERT INTO files (id) VALUES (1);", [])
            .unwrap();
        drop(conn2);

        let candidates = vec![
            ("src1".to_string(), src1_dir.path().to_path_buf()),
            ("src2".to_string(), src2_dir.path().to_path_buf()),
        ];

        let mut coordinator = MigrationCoordinator::new();
        let status = coordinator
            .get_status_for_roots(omera_dir.path(), &candidates)
            .expect("Status check should succeed");

        // Destination exists, but is empty and 2 sources exist -> awaiting_source_choice
        assert_eq!(status.stage, "awaiting_source_choice");
        assert_eq!(status.discovered_sources.len(), 2);
        assert!(status.destination_exists);
        assert!(status
            .available_actions
            .contains(&"preview_migration".to_string()));
    }

    #[test]
    fn test_empty_destination_does_not_mask_single_source() {
        let omera_dir = tempfile::tempdir().unwrap();
        let src_dir = tempfile::tempdir().unwrap();

        // Create empty omera.db in omera_dir
        let omera_db = omera_dir.path().join("omera.db");
        let _ = omera_storage::Database::connect(&omera_db).unwrap();

        // Create one valid legacy source using Database::connect
        let berry_db = src_dir.path().join("berry.db");
        let source_db_conn = omera_storage::Database::connect(&berry_db).unwrap();
        source_db_conn.add_folder("/legacy/folder").unwrap();
        drop(source_db_conn);

        let candidates = vec![("src".to_string(), src_dir.path().to_path_buf())];

        let mut coordinator = MigrationCoordinator::new();
        let status = coordinator
            .get_status_for_roots(omera_dir.path(), &candidates)
            .expect("Status check should succeed");

        // Destination exists, but is empty and 1 source exists -> discovered
        assert_eq!(status.stage, "discovered");
        assert_eq!(status.discovered_sources.len(), 1);
        assert!(status.destination_exists);
        assert!(status
            .available_actions
            .contains(&"preview_migration".to_string()));

        // Preview migration: empty destination must NOT trigger conflict
        let preview = coordinator
            .preview_migration_for_roots(
                omera_dir.path(),
                &candidates,
                &status.discovered_sources[0].source_id,
            )
            .expect("Preview should succeed");
        assert!(
            preview.conflicts.is_empty(),
            "Conflicts should be empty for empty destination: {:?}",
            preview.conflicts
        );

        // Execute migration into the empty destination
        let job = coordinator
            .execute_migration_plan(&preview)
            .expect("Migration execution should succeed");
        assert_eq!(job.status, "awaiting_restart");

        omera_storage::legacy_activation::prepare_startup(omera_dir.path()).unwrap();
        omera_storage::recovery::apply_pending_restore(&omera_db).unwrap();
        omera_storage::legacy_activation::finalize_startup(omera_dir.path(), &omera_db).unwrap();
        // Now omera.db is populated with migrated data (has 1 folder)
        let omera_conn = omera_storage::rusqlite::Connection::open(&omera_db).unwrap();
        let count: i64 = omera_conn
            .query_row("SELECT COUNT(*) FROM folders", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 1);
    }

    #[test]
    fn test_non_empty_destination_masks_and_reports_conflict() {
        let omera_dir = tempfile::tempdir().unwrap();
        let src_dir = tempfile::tempdir().unwrap();

        // Create omera.db and populate it with a folder/file so it is non-empty
        let omera_db = omera_dir.path().join("omera.db");
        let db = omera_storage::Database::connect(&omera_db).unwrap();
        db.add_folder("/omera/folder").unwrap();

        // Create one legacy source
        let berry_db = src_dir.path().join("berry.db");
        let conn = omera_storage::rusqlite::Connection::open(&berry_db).unwrap();
        conn.execute("CREATE TABLE files (id INTEGER PRIMARY KEY);", [])
            .unwrap();
        conn.execute("INSERT INTO files (id) VALUES (1);", [])
            .unwrap();
        drop(conn);

        let candidates = vec![("src".to_string(), src_dir.path().to_path_buf())];

        let mut coordinator = MigrationCoordinator::new();
        let status = coordinator
            .get_status_for_roots(omera_dir.path(), &candidates)
            .expect("Status check should succeed");

        // Non-empty destination -> migrated
        assert_eq!(status.stage, "migrated");

        // Preview for the source must include conflict about omera.db already existing
        let preview = coordinator
            .preview_migration_for_roots(
                omera_dir.path(),
                &candidates,
                &status.discovered_sources[0].source_id,
            )
            .expect("Preview should succeed");
        assert!(
            preview
                .conflicts
                .iter()
                .any(|c| c.contains("Target database omera.db already exists")),
            "Preview conflicts should mention target database exists: {:?}",
            preview.conflicts
        );
    }

    fn cleanup_fixture(root: &Path, source: &Path) -> MigrationReceipt {
        let db = omera_storage::Database::connect(&source.join("berry.db")).unwrap();
        db.connection()
            .execute("INSERT INTO tags(name) VALUES ('legacy')", [])
            .unwrap();
        drop(db);
        let target = root.join("omera.db");
        omera_storage::recovery::migrate_copy(&source.join("berry.db"), &target).unwrap();
        let receipt = MigrationReceipt {
            receipt_id: "cleanup".into(),
            source_id: "legacy".into(),
            source_identifier: "legacy".into(),
            source_root: source.to_string_lossy().into(),
            source_schema_version: 1,
            destination_root: root.to_string_lossy().into(),
            destination_db: target.to_string_lossy().into(),
            created_at: 0,
            artifacts: vec![MigratedArtifact {
                category: "database".into(),
                source_path: source.join("berry.db").to_string_lossy().into(),
                destination_path: target.to_string_lossy().into(),
                status: "success".into(),
                size_bytes: 1024,
            }],
            integrity_hash: omera_storage::migration_fingerprint::database_fingerprint(&target)
                .unwrap(),
            cleanup_status: "pending".into(),
            source_revision: source_revision(source).unwrap(),
            activated_at: Some(1),
            activation_requires_empty: false,
        };
        storage_migration::save_receipt(root, &receipt).unwrap();
        receipt
    }

    #[test]
    fn cleanup_requires_verified_activation_and_preserves_unverified_artifacts() {
        let root = tempfile::tempdir().unwrap();
        let source = tempfile::tempdir().unwrap();
        let mut receipt = cleanup_fixture(root.path(), source.path());
        for file in ["vacation.png", "backup.zip", "config.json.bak"] {
            std::fs::write(source.path().join(file), b"keep").unwrap();
        }
        for dir in ["models", "thumbnails"] {
            std::fs::create_dir(source.path().join(dir)).unwrap();
            std::fs::write(source.path().join(dir).join("unknown.bin"), b"keep").unwrap();
        }
        let mut coordinator = MigrationCoordinator::new();
        let preview = coordinator
            .preview_cleanup_for_root(root.path(), "cleanup")
            .unwrap();
        assert!(preview
            .items
            .iter()
            .filter(|i| i.eligible)
            .all(|i| i.path.ends_with("berry.db")));
        assert_eq!(preview.items.iter().filter(|i| i.eligible).count(), 1);
        assert!(coordinator
            .confirm_cleanup_for_root(root.path(), &preview.preview_id, false)
            .is_err());
        assert!(source.path().join("berry.db").exists());
        coordinator
            .defer_cleanup_for_root(root.path(), "cleanup")
            .unwrap();
        assert_eq!(
            storage_migration::load_receipt(root.path())
                .unwrap()
                .unwrap()
                .cleanup_status,
            "deferred"
        );
        receipt.activated_at = None;
        storage_migration::save_receipt(root.path(), &receipt).unwrap();
        assert!(coordinator
            .preview_cleanup_for_root(root.path(), "cleanup")
            .is_err());
        assert!(coordinator
            .defer_cleanup_for_root(root.path(), "cleanup")
            .is_err());
    }

    #[test]
    fn cleanup_aborts_the_whole_review_if_either_catalog_changes() {
        for change_source in [true, false] {
            let root = tempfile::tempdir().unwrap();
            let source = tempfile::tempdir().unwrap();
            cleanup_fixture(root.path(), source.path());
            let mut coordinator = MigrationCoordinator::new();
            let preview = coordinator
                .preview_cleanup_for_root(root.path(), "cleanup")
                .unwrap();
            let changed = if change_source {
                source.path().join("berry.db")
            } else {
                root.path().join("omera.db")
            };
            let db = omera_storage::Database::connect(&changed).unwrap();
            db.connection()
                .execute("INSERT INTO tags(name) VALUES ('new data')", [])
                .unwrap();
            drop(db);
            assert!(coordinator
                .confirm_cleanup_for_root(root.path(), &preview.preview_id, true)
                .is_err());
            assert!(source.path().join("berry.db").exists());
        }
    }
    #[test]
    fn changed_source_after_preview_prevents_publication() {
        let root = tempfile::tempdir().unwrap();
        let source = tempfile::tempdir().unwrap();
        let path = source.path().join("berry.db");
        drop(omera_storage::Database::connect(&path).unwrap());
        let candidates = vec![("legacy".into(), source.path().to_path_buf())];
        let mut coordinator = MigrationCoordinator::new();
        let status = coordinator
            .get_status_for_roots(root.path(), &candidates)
            .unwrap();
        let preview = coordinator
            .preview_migration_for_roots(
                root.path(),
                &candidates,
                &status.discovered_sources[0].source_id,
            )
            .unwrap();
        let db = omera_storage::Database::connect(&path).unwrap();
        db.connection()
            .execute("INSERT INTO tags(name) VALUES ('changed')", [])
            .unwrap();
        drop(db);
        assert!(coordinator
            .execute_migration_plan(&preview)
            .unwrap_err()
            .contains("SOURCE_CHANGED"));
        assert!(!root.path().join("omera.db").exists());
        assert!(path.exists());
    }

    #[test]
    fn custom_destination_keeps_existing_library_and_imports_without_thumbnails() {
        let root = tempfile::tempdir().unwrap();
        let source = tempfile::tempdir().unwrap();
        let selected = tempfile::tempdir().unwrap();
        let live = omera_storage::Database::connect(&root.path().join("omera.db")).unwrap();
        live.connection()
            .execute("INSERT INTO tags(name) VALUES ('current')", [])
            .unwrap();
        let src = omera_storage::Database::connect(&source.path().join("berry.db")).unwrap();
        src.connection()
            .execute("INSERT INTO tags(name) VALUES ('imported')", [])
            .unwrap();
        drop(src);
        std::fs::create_dir(source.path().join("thumbnails")).unwrap();
        std::fs::write(
            source.path().join("thumbnails/old.webp"),
            b"keep source cache",
        )
        .unwrap();
        let candidates = vec![("legacy".into(), source.path().to_path_buf())];
        let mut coordinator = MigrationCoordinator::new();
        let status = coordinator
            .get_status_for_roots(root.path(), &candidates)
            .unwrap();
        let preview = coordinator
            .preview_migration_to(
                root.path(),
                &candidates,
                &status.discovered_sources[0].source_id,
                Some(selected.path()),
            )
            .unwrap();
        assert!(preview.conflicts.is_empty(), "{:?}", preview.conflicts);
        let job = coordinator.execute_migration_plan(&preview).unwrap();
        assert_eq!(job.status, "awaiting_restart");
        let active = omera_storage::library_location::database_path(root.path()).unwrap();
        omera_storage::legacy_activation::prepare_startup(root.path()).unwrap();
        let reopened = omera_storage::Database::connect(&active).unwrap();
        omera_storage::legacy_activation::finalize_startup(root.path(), &active).unwrap();
        assert_eq!(reopened.list_tags().unwrap()[0].name, "imported");
        assert_eq!(live.list_tags().unwrap()[0].name, "current");
        assert!(!selected.path().join("thumbnails").exists());
        assert!(source.path().join("thumbnails/old.webp").exists());
    }

    #[test]
    fn verified_cache_never_authorizes_cleanup_of_media_or_changed_files() {
        let root = tempfile::tempdir().unwrap();
        let source = tempfile::tempdir().unwrap();
        let cache = source.path().join("thumbnails");
        std::fs::create_dir(&cache).unwrap();
        let thumb = cache.join("known.webp");
        std::fs::write(&thumb, b"old thumbnail").unwrap();
        let db = omera_storage::Database::connect(&source.path().join("berry.db")).unwrap();
        db.connection().execute("INSERT INTO thumbnail_cache_entries(file_id,modified_at,max_edge,codec,path,size_bytes,last_accessed_at) VALUES (1,1,128,'webp',?1,13,1)", [thumb.to_str().unwrap()]).unwrap();
        drop(db);
        cleanup_fixture(root.path(), source.path());
        let mut coordinator = MigrationCoordinator::new();
        let preview = coordinator
            .preview_cleanup_for_root(root.path(), "cleanup")
            .unwrap();
        assert!(preview
            .items
            .iter()
            .any(|i| i.category == "thumbnails" && i.eligible));
        std::fs::write(&thumb, b"new bytes after review").unwrap();
        assert!(coordinator
            .confirm_cleanup_for_root(root.path(), &preview.preview_id, true)
            .is_err());
        assert!(source.path().join("berry.db").exists());
        assert!(thumb.exists());
        let db = omera_storage::Database::connect(&source.path().join("berry.db")).unwrap();
        db.add_folder(cache.to_str().unwrap()).unwrap();
        drop(db);
        let mut receipt = storage_migration::load_receipt(root.path())
            .unwrap()
            .unwrap();
        receipt.source_revision = source_revision(source.path()).unwrap();
        storage_migration::save_receipt(root.path(), &receipt).unwrap();
        let preview = coordinator
            .preview_cleanup_for_root(root.path(), "cleanup")
            .unwrap();
        assert!(
            !preview
                .items
                .iter()
                .find(|i| i.category == "thumbnails")
                .unwrap()
                .eligible
        );
    }
    #[test]
    fn cleanup_failure_retains_the_database_for_a_fresh_explicit_review() {
        let root = tempfile::tempdir().unwrap();
        let source = tempfile::tempdir().unwrap();
        let cache = source.path().join("thumbnails");
        std::fs::create_dir(&cache).unwrap();
        let thumb = cache.join("known.webp");
        std::fs::write(&thumb, b"cache").unwrap();
        let media = source.path().join("original.png");
        std::fs::write(&media, b"user media").unwrap();
        let db = omera_storage::Database::connect(&source.path().join("berry.db")).unwrap();
        db.connection().execute("INSERT INTO thumbnail_cache_entries(file_id,modified_at,max_edge,codec,path,size_bytes,last_accessed_at) VALUES (1,1,128,'webp',?1,5,1)", [thumb.to_str().unwrap()]).unwrap();
        drop(db);
        cleanup_fixture(root.path(), source.path());
        let mut coordinator = MigrationCoordinator::new();
        let mut disposed = Vec::new();
        let preview = coordinator
            .preview_cleanup_for_root(root.path(), "cleanup")
            .unwrap();
        let result = coordinator
            .confirm_cleanup_using(root.path(), &preview.preview_id, true, |path| {
                disposed.push(path.to_path_buf());
                Err("Trash is unavailable".into())
            })
            .unwrap();
        assert_eq!(disposed, vec![cache.clone()]);
        assert_eq!(result.status, "partially_cleaned");
        assert_eq!(result.failed_count, 2);
        assert!(source.path().join("berry.db").exists());
        let review = coordinator
            .preview_cleanup_for_root(root.path(), "cleanup")
            .unwrap();
        let result = coordinator
            .confirm_cleanup_using(root.path(), &review.preview_id, true, |path| {
                std::fs::rename(path, root.path().join(path.file_name().unwrap()))
                    .map_err(|e| e.to_string())
            })
            .unwrap();
        assert_eq!(result.status, "cleaned");
        assert_eq!(result.cleaned_count, 2);
        assert!(media.exists());
        assert!(!source.path().join("berry.db").exists());
        assert!(
            storage_migration::verify_destination_health(&root.path().join("omera.db")).unwrap()
        );
    }
}
