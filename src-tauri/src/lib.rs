pub mod backup_scheduler;
mod capture_ingest;
mod capture_server;
pub mod civitai;
pub mod clip_download;
pub mod cloud_backup;
pub mod cloud_sync;
pub mod coherence;
mod commands;
mod config_store;
pub mod folder_access;
pub mod legacy_migration;
mod library_continuity;
pub mod library_switching;
mod net;
#[cfg(any(target_os = "windows", test))]
mod update_installation;
mod update_metadata;
mod update_network;
pub mod update_verification;
mod watcher;

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::sync::{Arc, Mutex};

use omera_storage::Database;
use tauri::Manager;

/// Application-wide state managed by Tauri.
pub struct AppState {
    /// The migrated SQLite database, opened in the app data directory.
    pub db: Mutex<Database>,
    /// Optional active WD14 ONNX Tagger instance.
    pub tagger: Mutex<Option<omera_tagger::Wd14Tagger>>,
    /// Optional active CLIP / SigLIP text & image embedding engine.
    pub clip: Mutex<Option<omera_clip::ClipEngine>>,
    /// Optional cross-platform watcher. Failure to initialize it must not
    /// prevent the SQLite-backed library from opening.
    pub watcher: Mutex<Option<watcher::LibraryWatcher>>,
    /// Monotonic generation used to cancel stale visible and look-ahead work.
    pub thumbnail_generation: Arc<AtomicU64>,
    /// Incremental remote asset mirroring and delta sync state.
    pub cloud_sync: Arc<Mutex<cloud_sync::CloudSyncState>>,
    /// Recorded indexing failures per CLIP model ID to avoid repeated starvation.
    pub clip_failures: Arc<Mutex<HashMap<String, HashSet<i64>>>>,
    /// Cooperative cancellation flag for CLIP batch indexing.
    pub clip_cancel: Arc<AtomicBool>,
    /// Cooperative cancellation flag for the SigLIP 2 model download.
    pub clip_download_cancel: Arc<AtomicBool>,
    /// Cooperative cancellation flag for WD14 model download.
    pub tagger_cancel: Arc<AtomicBool>,
    /// Cooperative cancellation flag for WD14 batch auto-tagging.
    pub batch_tagger_cancel: Arc<AtomicBool>,
    /// Coordinator for legacy Berry data discovery, migration and cleanup.
    pub migration_coordinator: Arc<Mutex<legacy_migration::MigrationCoordinator>>,
    /// Single opt-in automatic snapshot worker; status has its own short lock.
    pub backup_worker: backup_scheduler::BackupWorker,
    /// Cooperative cancellation flag for a drop or paste in flight.
    pub capture_cancel: Arc<AtomicBool>,
    /// Pairing secrets for the loopback capture endpoint, loaded at startup.
    pub capture_pairings: Arc<capture_server::token::PairingStore>,
    /// The running loopback listener, present only while capture is enabled.
    pub capture_server: Mutex<Option<capture_server::CaptureServer>>,
    /// Explicit ComfyUI connection only; construction does not contact a server.
    pub comfy_monitor: Arc<omera_comfy::monitor::MonitorService>,
    /// External-commit monitor over a dedicated read-only SQLite connection.
    pub coherence: Arc<coherence::CoherenceMonitor>,
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.show();
                let _ = window.unminimize();
                let _ = window.set_focus();
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            // Open (and migrate) the SQLite database in the OS app data dir.
            let data_dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&data_dir)?;
            let _ = std::fs::create_dir_all(data_dir.join("updates"));
            let _ = std::fs::create_dir_all(data_dir.join("thumbnails"));
            let _ = std::fs::create_dir_all(data_dir.join("models"));
            let _ = std::fs::create_dir_all(data_dir.join("civitai"));
            omera_storage::legacy_activation::prepare_startup(&data_dir)
                .map_err(std::io::Error::other)?;
            let database_path =
                commands::active_database_path(&data_dir).map_err(std::io::Error::other)?;
            let migration_coordinator =
                Arc::new(Mutex::new(legacy_migration::MigrationCoordinator::new()));

            omera_storage::recovery::apply_pending_restore(&database_path)
                .map_err(std::io::Error::other)?;
            let db = Database::connect(&database_path)?;
            // Reconcile any operation journal left by an interrupted desktop or
            // CLI mutation before starting workers that touch files. Hold the
            // file-operation lock so startup reconciliation cannot race another
            // process mutating the same library.
            let startup_lock = omera_storage::mutation::begin_file_mutation(&db, "startup")
                .map_err(std::io::Error::other);
            match startup_lock {
                Ok(_lock) => match omera_storage::operation_journal::reconcile(&db, false) {
                    Ok(report) if report.reconciled > 0 => {
                        eprintln!(
                            "operation journal reconciled at startup: finalized {}, rolled forward {}, unresolved {}",
                            report.finalized, report.rolled_forward, report.unresolved
                        );
                    }
                    Ok(_) => {}
                    Err(error) => {
                        eprintln!("operation journal recovery failed: {error}");
                    }
                },
                Err(error) => {
                    // A single-instance app must start even if a CLI operation
                    // is mid-flight; its own mutating commands will reconcile.
                    eprintln!("operation journal reconciliation skipped at startup: {error}");
                }
            }
            let folders = db.list_folders()?;
            omera_storage::legacy_activation::finalize_startup(&data_dir, &database_path)
                .map_err(std::io::Error::other)?;
            for folder in &folders {
                let access = folder_access::restore_folder_access(&data_dir, Path::new(&folder.path));
                if access.state == folder_access::FolderAccessState::NeedsReauthorization {
                    eprintln!(
                        "folder access for {} needs reauthorization: {}",
                        folder.path,
                        access.detail.as_deref().unwrap_or("access grant expired")
                    );
                }
                app.asset_protocol_scope()
                    .allow_directory(&folder.path, true)?;
            }
            let state_root =
                omera_storage::library_location::library_state_root(&data_dir, &database_path);
            let _ = std::fs::create_dir_all(state_root.join("thumbnails"));
            let _ = app
                .asset_protocol_scope()
                .allow_directory(state_root.join("thumbnails"), true);
            let _ = app
                .asset_protocol_scope()
                .allow_directory(data_dir.join("thumbnails"), true);
            let _ = app
                .asset_protocol_scope()
                .allow_directory(data_dir.join("civitai"), true);
            let filesystem_watcher =
                match watcher::LibraryWatcher::new(app.handle().clone(), database_path.clone()) {
                    Ok(watcher) => Some(watcher),
                    Err(error) => {
                        eprintln!("filesystem watcher is unavailable: {error}");
                        None
                    }
                };
            let capture_pairings = Arc::new(capture_server::token::PairingStore::load(
                db.list_capture_pairings().unwrap_or_default(),
            ));
            let coherence = coherence::CoherenceMonitor::start(
                app.handle().clone(),
                database_path.clone(),
            );
            app.manage(AppState {
                comfy_monitor: Arc::new(omera_comfy::monitor::MonitorService::default()),
                coherence,
                db: Mutex::new(db),
                tagger: Mutex::new(None),
                clip: Mutex::new(None),
                watcher: Mutex::new(filesystem_watcher),
                thumbnail_generation: Arc::new(AtomicU64::new(0)),
                cloud_sync: Arc::new(Mutex::new(cloud_sync::CloudSyncState::default())),
                clip_failures: Arc::new(Mutex::new(HashMap::new())),
                clip_cancel: Arc::new(AtomicBool::new(false)),
                clip_download_cancel: Arc::new(AtomicBool::new(false)),
                tagger_cancel: Arc::new(AtomicBool::new(false)),
                batch_tagger_cancel: Arc::new(AtomicBool::new(false)),
                capture_cancel: Arc::new(AtomicBool::new(false)),
                capture_pairings,
                capture_server: Mutex::new(None),
                migration_coordinator: migration_coordinator.clone(),
                backup_worker: backup_scheduler::BackupWorker::start(
                    data_dir.clone(),
                    database_path.clone(),
                ),
            });
            let app_handle = app.handle().clone();
            std::thread::spawn(move || {
                if let Some(state) = app_handle.try_state::<AppState>() {
                    for folder in folders {
                        if let Ok(mut watcher) = state.watcher.lock() {
                            if let Some(watcher) = watcher.as_mut() {
                                if let Err(error) = watcher.watch_folder(&folder) {
                                    eprintln!("could not watch folder {}: {error}", folder.path);
                                }
                            }
                        }
                    }
                }
            });
            let thumbnail_data_dir = state_root.clone();
            let thumbnail_database_path = database_path.clone();
            let thumbnail_budget_mb = std::fs::read_to_string(data_dir.join("config.json"))
                .ok()
                .and_then(|content| serde_json::from_str::<commands::AppConfig>(&content).ok())
                .map(|config| config.thumbnail_cache_budget_mb);
            if let Err(error) = std::thread::Builder::new()
                .name("omera-thumbnail-manifest".to_string())
                .spawn(move || {
                    if let Err(error) = omera_scan::synchronize_thumbnail_manifest(
                        &thumbnail_data_dir,
                        &thumbnail_database_path,
                        commands::thumbnail_budget_bytes(thumbnail_budget_mb),
                    ) {
                        eprintln!("thumbnail manifest synchronization failed: {error}");
                    }
                })
            {
                eprintln!("thumbnail manifest worker could not start: {error}");
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_app_info,
            commands::add_folder,
            commands::list_folders,
            commands::list_folder_access,
            commands::reauthorize_folder,
            commands::list_subdirectories,
            commands::remove_folder,
            commands::list_files,
            commands::query_files,
            commands::set_file_rating,
            commands::set_files_rating,
            commands::get_library_counts,
            commands::scan_folder,
            commands::rebuild_metadata,
            commands::search_files,
            commands::search_files_page,
            commands::search_files_cursor_page,
            commands::get_file_details,
            commands::search_files_by_query,
            commands::search_files_by_query_page,
            commands::search_files_by_query_cursor_page,
            commands::list_filtered_stacks,
            commands::get_filtered_stack_members,
            commands::list_distinct_models,
            commands::list_distinct_samplers,
            commands::create_album,
            commands::get_album,
            commands::list_albums,
            commands::rename_album,
            commands::delete_album,
            commands::add_file_to_album,
            commands::add_files_to_album,
            commands::remove_file_from_album,
            commands::remove_files_from_album,
            commands::count_album_files,
            commands::get_album_counts,
            commands::list_album_files,
            commands::import_files_to_managed_vault,
            commands::create_tag,
            commands::list_tags,
            commands::delete_tag,
            commands::tag_file,
            commands::tag_files,
            commands::untag_file,
            commands::untag_files,
            commands::get_tag_counts,
            commands::get_file_tags,
            commands::list_files_by_tag,
            commands::set_file_favorite,
            commands::set_files_favorite,
            commands::set_file_nsfw,
            commands::set_files_nsfw,
            commands::get_prompt_stats,
            commands::get_prompt_insights,
            commands::get_checkpoint_models,
            commands::import_model_cache_file,
            commands::resolve_model_hash,
            commands::list_model_cache,
            commands::lookup_civitai_model,
            commands::get_civitai_cache,
            commands::list_civitai_cache,
            commands::fetch_civitai_preview,
            commands::apply_civitai_to_lora,
            commands::plan_file_operation,
            commands::move_files,
            commands::copy_files,
            commands::trash_files,
            commands::reveal_in_file_manager,
            commands::vacuum_database,
            commands::backup_database,
            commands::get_database_stats,
            commands::restore_database,
            commands::list_storage_roots,
            commands::get_storage_root,
            commands::create_storage_root,
            commands::update_storage_root,
            commands::delete_storage_root,
            commands::resolve_normalized_path,
            commands::relativize_local_path,
            commands::fetch_change_log,
            commands::record_change_event,
            commands::set_file_rating_occ,
            commands::test_database_connection,
            commands::export_sqlite_to_central_migration,
            commands::export_files_batch,
            commands::estimate_export_file,
            commands::transform_library_files_batch,
            commands::open_external_url,
            commands::get_or_create_thumbnail,
            commands::save_video_thumbnail,
            commands::save_video_motion_score,
            commands::list_unscored_videos,
            commands::batch_generate_thumbnails,
            commands::cancel_thumbnail_requests,
            commands::get_thumbnail_queue_diagnostics,
            commands::reset_thumbnail_queue_diagnostics,
            commands::get_watcher_status,
            commands::get_thumbnail_cache_stats,
            commands::clear_thumbnail_cache,
            commands::upsert_file_embedding,
            commands::remove_file_embedding,
            commands::get_file_embedding,
            commands::get_file_embedding_models,
            commands::search_similar_files,
            commands::find_similar_to_file,
            commands::list_tagger_models,
            commands::load_tagger_model,
            commands::unload_tagger_model,
            commands::get_loaded_tagger_model,
            commands::download_tagger_model,
            commands::cancel_tagger_download,
            commands::auto_tag_file,
            commands::batch_auto_tag_files,
            commands::cancel_batch_auto_tag,
            commands::list_downloadable_clip_models,
            commands::download_clip_model,
            commands::cancel_clip_model_download,
            commands::list_clip_models,
            commands::load_clip_model,
            commands::unload_clip_model,
            commands::get_loaded_clip_model,
            commands::get_clip_index_status,
            commands::index_clip_images_batch,
            commands::cancel_clip_indexing,
            commands::search_by_text_prompt,
            commands::list_loras,
            commands::get_lora,
            commands::save_lora,
            commands::delete_lora,
            commands::get_image_detected_loras,
            commands::import_lora_civitai_info,
            commands::scan_loras_directory,
            commands::get_app_config,
            commands::save_app_config,
            commands::get_storage_paths,
            commands::set_library_directory,
            commands::list_libraries,
            commands::create_library,
            commands::register_library,
            commands::switch_library,
            commands::remove_library,
            commands::open_storage_dir,
            commands::fetch_update_metadata,
            commands::download_update,
            commands::install_update,
            commands::check_desktop_shortcut_exists,
            commands::create_desktop_shortcut,
            commands::add_folder_with_options,
            commands::autodetect_local_ai_paths,
            commands::harvest_pipeline_folder,
            commands::process_pipeline_cleanups,
            commands::get_pipeline_cleanup_queue,
            commands::stack_images,
            commands::merge_stacks,
            commands::unstack_images,
            commands::set_stack_hero,
            commands::get_stack_members,
            commands::list_stacks,
            commands::cull_stack_drafts,
            commands::auto_stack_images,
            commands::check_generation_service,
            commands::send_to_comfyui,
            commands::comfyui_image_nodes,
            commands::send_image_to_comfyui_input,
            commands::start_comfyui_monitor,
            commands::stop_comfyui_monitor,
            commands::send_to_webui,
            commands::cloud_backup_test_connection,
            commands::cloud_backup_create_snapshot,
            commands::cloud_backup_list_snapshots,
            commands::cloud_backup_restore_snapshot,
            commands::cloud_backup_get_schedule_status,
            commands::cloud_sync_preview_namespace,
            commands::cloud_sync_start,
            commands::cloud_sync_cancel,
            commands::cloud_sync_get_progress,
            commands::cloud_sync_get_summary,
            commands::get_legacy_migration_status,
            commands::preview_legacy_migration,
            commands::start_legacy_migration,
            commands::get_legacy_migration_job,
            commands::preview_legacy_cleanup,
            commands::confirm_legacy_cleanup,
            commands::defer_legacy_cleanup,
            library_continuity::eagle_import_preview,
            library_continuity::eagle_import_run,
            library_continuity::eagle_import_reset,
            library_continuity::get_sidebar_counts,
            library_continuity::get_missing_album,
            library_continuity::remove_missing_files,
            library_continuity::relink_missing_file,
            library_continuity::create_smart_folder,
            library_continuity::list_smart_folders,
            library_continuity::update_smart_folder,
            library_continuity::duplicate_smart_folder,
            library_continuity::delete_smart_folder,
            library_continuity::smart_folder_counts,
            library_continuity::get_folder_tags,
            library_continuity::add_folder_tag,
            library_continuity::remove_folder_tag,
            library_continuity::set_folder_inherit_tags,
            library_continuity::get_file_tag_breakdown,
            library_continuity::file_inbox_items,
            capture_ingest::capture_clipboard_image,
            capture_ingest::capture_drop_files,
            capture_ingest::cancel_capture_ingest,
            capture_ingest::find_dropped_duplicates,
            capture_ingest::backfill_content_hashes,
            capture_ingest::get_capture_status,
            capture_ingest::apply_capture_settings,
            capture_ingest::create_capture_pairing,
            capture_ingest::revoke_capture_pairing,
            commands::get_coherence_status,
            commands::check_library_coherence,
            commands::reconnect_library_coherence,
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|app, event| match event {
            tauri::RunEvent::WindowEvent {
                event: tauri::WindowEvent::Focused(true),
                ..
            } => {
                if let Some(state) = app.try_state::<AppState>() {
                    state.coherence.check_now();
                }
            }
            tauri::RunEvent::Exit => {
                if let Some(state) = app.try_state::<AppState>() {
                    state.backup_worker.stop();
                    state.comfy_monitor.shutdown();
                }
            }
            _ => {}
        });
}
