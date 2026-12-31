//! M1 read commands. Every command opens the library read-only.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use omera_domain::{
    Album, CheckpointModelStat, FileSortField, Folder, ImageFile, PageCursor, PromptInsights,
    SearchCriteria, Tag,
};
use omera_storage::operation_journal::{self, RecoveryReport};
use omera_storage::{Database, FileAssetIdentity};
use serde::Serialize;
use serde_json::{json, Value};

use crate::args::{
    Command, ContactSheetArgs, GlobalOptions, RecoverArgs, ResolveArgs, SearchArgs, ShowArgs,
    StatsArgs, ThumbnailArgs, MAX_ITEMS_PER_CALL,
};
use crate::error::CliError;
use crate::library::{library_id, resolve, ResolvedLibrary};
use crate::preview::{self, PreviewFormat};

#[derive(Debug, Serialize)]
pub struct FileDto {
    #[serde(flatten)]
    pub file: ImageFile,
    pub asset_id: Option<String>,
    pub library_id: String,
    pub root_id: Option<String>,
    pub relative_path: Option<String>,
    pub content_sha256: Option<String>,
    pub availability: String,
    pub storage_backend: &'static str,
    pub remote_size_bytes: Option<i64>,
    /// Version group membership and final marker, when the asset is in a group.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<VersionDto>,
    /// Multi-file project this media file belongs to, when it is a member.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<ProjectDto>,
    /// Structured character taxonomy attributes, when any are set.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub taxonomy: Option<TaxonomyDto>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TaxonomyDto {
    pub character: Option<String>,
    pub costume: Option<String>,
    pub expression: Option<String>,
    pub action: Option<String>,
    pub style: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProjectDto {
    pub project_id: String,
    pub asset_id: String,
    pub kind: String,
    pub name: String,
    pub manifest_path: String,
    pub relative_dir: String,
    pub member_count: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct VersionDto {
    pub group_id: String,
    pub label: Option<String>,
    pub is_final: bool,
}

#[derive(Debug, Serialize)]
struct SearchOutput {
    items: Vec<FileDto>,
    total: usize,
    nsfw_excluded: usize,
    offset: Option<usize>,
    next_cursor: Option<PageCursor>,
    prev_cursor: Option<PageCursor>,
    has_more: bool,
}

#[derive(Debug, Serialize)]
struct ShowOutput {
    files: Vec<FileDto>,
}

#[derive(Debug, Serialize)]
struct ResolveOutput {
    query: String,
    matches: Vec<FileDto>,
}

#[derive(Debug, Serialize)]
struct FolderDto {
    #[serde(flatten)]
    folder: Folder,
    root_id: Option<String>,
    count: i64,
}

#[derive(Debug, Serialize)]
struct FoldersOutput {
    folders: Vec<FolderDto>,
}

#[derive(Debug, Serialize)]
struct TagDto {
    #[serde(flatten)]
    tag: Tag,
    count: i64,
}

#[derive(Debug, Serialize)]
struct TagsOutput {
    tags: Vec<TagDto>,
}

#[derive(Debug, Serialize)]
struct AlbumDto {
    #[serde(flatten)]
    album: Album,
    count: i64,
}

#[derive(Debug, Serialize)]
struct AlbumsOutput {
    albums: Vec<AlbumDto>,
}

#[derive(Debug, Serialize)]
struct InferenceModel {
    kind: &'static str,
    name: String,
    path: String,
}

#[derive(Debug, Serialize)]
struct ModelsOutput {
    checkpoint_models: Vec<CheckpointModelStat>,
    inference_models: Vec<InferenceModel>,
    default_clip_model: String,
    default_tagger_model: Option<String>,
    clip_models: Vec<omera_clip::InstalledClipModel>,
    tagger_models: Vec<omera_tagger::InstalledTaggerModel>,
    downloadable_clip_models: Vec<omera_clip::DownloadableModel>,
    downloadable_tagger_models: Vec<crate::inference::DownloadableTaggerModel>,
}

#[derive(Debug, Serialize)]
struct LibraryCounts {
    total: i64,
    favorites: i64,
    nsfw_total: i64,
    folders: HashMap<i64, i64>,
}

#[derive(Debug, Serialize)]
struct ModelDirInfo {
    path: String,
    exists: bool,
}

#[derive(Debug, Serialize)]
struct ModelDirs {
    wd14: ModelDirInfo,
    clip: ModelDirInfo,
}

#[derive(Debug, Serialize)]
struct InfoOutput {
    library_id: String,
    database_path: String,
    data_dir: String,
    data_dir_source: &'static str,
    warnings: Vec<String>,
    schema_version: i64,
    cli_version: &'static str,
    app_version: &'static str,
    read_only: bool,
    counts: LibraryCounts,
    model_dirs: ModelDirs,
    app_running_hint: Option<bool>,
}

#[derive(Debug, Serialize)]
struct StatsOutput {
    counts: LibraryCounts,
    missing_total: i64,
    prompt_insights: PromptInsights,
}

#[derive(Debug, Serialize)]
struct LibraryEntry {
    name: String,
    library_id: String,
    database_path: String,
    active: bool,
    exists: bool,
    registered: bool,
}

#[derive(Debug, Serialize)]
struct LibrariesOutput {
    libraries: Vec<LibraryEntry>,
    data_dir: String,
    data_dir_source: &'static str,
    warnings: Vec<String>,
}

pub fn execute(global: &GlobalOptions, command: &Command) -> Result<Value, CliError> {
    match command {
        Command::Info => {
            let resolved = resolve(global)?;
            let db = resolved.open_read_only()?;
            to_value(info(&resolved, &db)?)
        }
        Command::Search(args) => {
            let resolved = resolve(global)?;
            let db = resolved.open_read_only()?;
            if args.semantic.is_some() {
                crate::inference::run_semantic_search(&resolved, &db, args)
            } else {
                to_value(search(&db, args)?)
            }
        }
        Command::Show(args) => {
            let resolved = resolve(global)?;
            let db = resolved.open_read_only()?;
            to_value(show(&db, args)?)
        }
        Command::Resolve(args) => {
            let resolved = resolve(global)?;
            let db = resolved.open_read_only()?;
            to_value(resolve_file(&db, args)?)
        }
        Command::Folders => {
            let resolved = resolve(global)?;
            let db = resolved.open_read_only()?;
            to_value(folders(&db)?)
        }
        Command::Tags => {
            let resolved = resolve(global)?;
            let db = resolved.open_read_only()?;
            to_value(tags(&db)?)
        }
        Command::Albums => {
            let resolved = resolve(global)?;
            let db = resolved.open_read_only()?;
            to_value(albums(&db)?)
        }
        Command::Models => {
            let resolved = resolve(global)?;
            let db = resolved.open_read_only()?;
            to_value(models(&db, &resolved.data_dir)?)
        }
        Command::Stats(args) => {
            let resolved = resolve(global)?;
            let db = resolved.open_read_only()?;
            to_value(stats(&db, args)?)
        }
        Command::LibrariesList => {
            let resolved = resolve(global)?;
            let db = resolved.open_read_only()?;
            to_value(libraries(&resolved, &db)?)
        }
        Command::LibrariesCreate(args) => crate::library_ops::libraries_create(global, args),
        Command::LibrariesAdd(args) => crate::library_ops::libraries_add(global, args),
        Command::LibrariesRemove(args) => crate::library_ops::libraries_remove(global, args),
        Command::LibrariesSwitch(args) => crate::library_ops::libraries_switch(global, args),
        Command::LibrariesExportManifest(args) => {
            crate::library_ops::libraries_export_manifest(global, args)
        }
        Command::LibrariesImportManifest(args) => {
            crate::library_ops::libraries_import_manifest(global, args)
        }
        Command::AssetsAvailability(args) => crate::library_ops::assets_availability(global, args),
        Command::AssetsFetch(args) => crate::library_ops::assets_fetch(global, args),
        Command::AssetsHash(args) => crate::hashing::run_assets_hash(global, args),
        Command::FindDuplicates(args) => {
            let resolved = resolve(global)?;
            let db = resolved.open_read_only()?;
            crate::hashing::find_duplicates_value(&db, args.include_nsfw, args.limit)
        }
        Command::FoldersRemap(args) => crate::library_ops::folders_remap(global, args),
        Command::Related(_)
        | Command::RelationsAdd(_)
        | Command::RelationsRemove(_)
        | Command::RelationsList(_)
        | Command::Compare(_) => crate::relations::execute(global, command),
        Command::VersionsList(_)
        | Command::VersionsAdd(_)
        | Command::VersionsFinal(_)
        | Command::VersionsUnmark(_)
        | Command::VersionsRemove(_)
        | Command::VersionsCompare(_) => crate::versions::execute(global, command),
        Command::MetadataImport(_) => crate::metadata_import::execute(global, command),
        Command::ProjectsList | Command::ProjectShow(_) => {
            crate::projects::execute(global, command)
        }
        Command::TaxonomyList(_)
        | Command::TaxonomyValues(_)
        | Command::TaxonomySet(_)
        | Command::TaxonomyClear(_) => crate::taxonomy::execute(global, command),
        Command::Thumbnail(args) => preview_thumbnail(global, args),
        Command::ContactSheet(args) => preview_contact_sheet(global, args),
        Command::Recover(args) => recover(global, args),
        Command::TagsCreate(_)
        | Command::TagsDelete(_)
        | Command::FilesTag(_)
        | Command::FilesUntag(_)
        | Command::AlbumsCreate(_)
        | Command::AlbumsRename(_)
        | Command::AlbumsDelete(_)
        | Command::AlbumsAdd(_)
        | Command::AlbumsRemove(_)
        | Command::Rate(_)
        | Command::Favorite(_)
        | Command::Nsfw(_) => crate::organize::execute(global, command),
        Command::JobsList(_)
        | Command::JobsStatus(_)
        | Command::JobsCancel(_)
        | Command::JobsResume(_)
        | Command::JobWorker(_) => crate::jobs::execute(global, command),
        Command::FoldersAdd(_)
        | Command::Scan(_)
        | Command::Import(_)
        | Command::Move(_)
        | Command::Trash(_)
        | Command::Cull(_) => crate::file_ops::execute(global, command),
        Command::Transform(_)
        | Command::Export(_)
        | Command::EstimateExport(_)
        | Command::ExportManifest(_) => crate::output_ops::execute(global, command),
        Command::Similar(args) => crate::inference::run_similar(global, args),
        Command::EmbeddingsStatus(args) => crate::inference::run_embeddings_status(global, args),
        Command::EmbeddingsIndex(args) => {
            let mode = if args.detach {
                crate::output_ops::RunMode::Detached
            } else {
                crate::output_ops::RunMode::Inline
            };
            crate::inference::run_embeddings_index(global, args, mode)
        }
        Command::Autotag(args) => {
            let mode = if args.detach {
                crate::output_ops::RunMode::Detached
            } else {
                crate::output_ops::RunMode::Inline
            };
            crate::inference::run_autotag(global, args, mode)
        }
        Command::ModelsDownload(args) => crate::inference::run_models_download(global, args),
        Command::Help | Command::Version | Command::Mcp(_) => {
            Err(CliError::usage("not a data command"))
        }
    }
}

fn to_value<T: Serialize>(value: T) -> Result<Value, CliError> {
    serde_json::to_value(value)
        .map_err(|error| CliError::domain("serialization_error", error.to_string()))
}

fn summary_counts(db: &Database) -> Result<LibraryCounts, CliError> {
    let (total, favorites, nsfw_total) = db.get_library_summary_counts()?;
    let folders = db.get_folder_file_counts()?;
    Ok(LibraryCounts {
        total,
        favorites,
        nsfw_total,
        folders,
    })
}

fn desktop_app_running() -> Option<bool> {
    let mut command = if cfg!(windows) {
        let mut command = std::process::Command::new("tasklist");
        command.args(["/FI", "IMAGENAME eq omera.exe", "/FO", "CSV", "/NH"]);
        command
    } else {
        let mut command = std::process::Command::new("pgrep");
        command.args(["-x", "omera"]);
        command
    };
    let output = command.output().ok()?;
    if cfg!(windows) {
        let stdout = String::from_utf8_lossy(&output.stdout).to_ascii_lowercase();
        Some(stdout.contains("omera.exe"))
    } else {
        match output.status.code() {
            Some(0) => Some(true),
            Some(1) => Some(false),
            _ => None,
        }
    }
}

fn info(resolved: &ResolvedLibrary, db: &Database) -> Result<InfoOutput, CliError> {
    let model_dir = |name: &str| {
        let path = resolved.data_dir.join("models").join(name);
        ModelDirInfo {
            exists: path.is_dir(),
            path: path.to_string_lossy().to_string(),
        }
    };
    Ok(InfoOutput {
        library_id: library_id(db),
        database_path: resolved.db_path.to_string_lossy().to_string(),
        data_dir: resolved.data_dir.to_string_lossy().to_string(),
        data_dir_source: resolved.data_dir_source.as_str(),
        warnings: resolved.warnings.clone(),
        schema_version: db.user_version()?,
        cli_version: env!("CARGO_PKG_VERSION"),
        app_version: env!("CARGO_PKG_VERSION"),
        read_only: true,
        counts: summary_counts(db)?,
        model_dirs: ModelDirs {
            wd14: model_dir("wd14"),
            clip: model_dir("clip"),
        },
        app_running_hint: desktop_app_running(),
    })
}

pub(crate) fn relative_path(file_path: &str, folder_path: Option<&str>) -> Option<String> {
    let folder = folder_path?;
    let normalized_file = file_path.replace('\\', "/");
    let normalized_folder = folder.replace('\\', "/").trim_end_matches('/').to_string();
    if normalized_folder.is_empty() {
        return None;
    }
    let prefix = format!("{normalized_folder}/");
    let file_lower = normalized_file.to_ascii_lowercase();
    let prefix_lower = prefix.to_ascii_lowercase();
    if file_lower.starts_with(&prefix_lower) && normalized_file.len() > prefix.len() {
        Some(normalized_file[prefix.len()..].to_string())
    } else {
        None
    }
}

pub(crate) fn build_dtos(
    db: &Database,
    mut files: Vec<ImageFile>,
    include_raw: bool,
) -> Result<Vec<FileDto>, CliError> {
    if !include_raw {
        for file in &mut files {
            if let Some(metadata) = file.metadata.as_mut() {
                metadata.parameters = None;
                metadata.raw = None;
            }
        }
    }
    let ids: Vec<i64> = files.iter().filter_map(|file| file.id).collect();
    let mut identities = db.file_asset_identities(&ids)?;
    let asset_ids: Vec<String> = identities
        .values()
        .filter_map(|identity| identity.asset_id.clone())
        .collect();
    let versions = db.asset_versions_for(&asset_ids)?;
    let projects = db.project_refs_for_files(&ids)?;
    let taxonomies = db.taxonomies_for(&asset_ids)?;
    let library_id = library_id(db);
    let mut dtos = Vec::with_capacity(files.len());
    for file in files {
        let id = file.id.unwrap_or_default();
        let identity = identities.remove(&id).unwrap_or(FileAssetIdentity {
            asset_id: None,
            root_id: None,
            folder_path: None,
            content_hash: file.content_hash.clone(),
            missing_at: file.missing_at.clone(),
            storage_backend: "local".to_string(),
            remote_size_bytes: None,
        });
        let rel = relative_path(&file.path, identity.folder_path.as_deref());
        let storage_backend = if identity.storage_backend == "git_lfs" {
            "git_lfs"
        } else {
            "local"
        };
        let availability = if identity.missing_at.is_some() || file.missing_at.as_deref().is_some()
        {
            "missing"
        } else if storage_backend == "git_lfs" {
            "remote_only"
        } else {
            "local"
        };
        let version = identity
            .asset_id
            .as_deref()
            .and_then(|asset_id| versions.get(asset_id))
            .map(|version| VersionDto {
                group_id: version.group_id.clone(),
                label: version.label.clone(),
                is_final: version.is_final,
            });
        let taxonomy = identity
            .asset_id
            .as_deref()
            .and_then(|asset_id| taxonomies.get(asset_id))
            .filter(|taxonomy| !taxonomy.is_empty())
            .map(|taxonomy| TaxonomyDto {
                character: taxonomy.character.clone(),
                costume: taxonomy.costume.clone(),
                expression: taxonomy.expression.clone(),
                action: taxonomy.action.clone(),
                style: taxonomy.style.clone(),
            });
        let project = projects.get(&id).map(|reference| ProjectDto {
            project_id: reference.project_id.clone(),
            asset_id: reference.asset_id.clone(),
            kind: reference.kind.clone(),
            name: reference.name.clone(),
            manifest_path: reference.manifest_path.clone(),
            relative_dir: reference.relative_dir.clone(),
            member_count: reference.member_count,
        });
        dtos.push(FileDto {
            asset_id: identity.asset_id,
            library_id: library_id.clone(),
            root_id: identity.root_id,
            relative_path: rel,
            content_sha256: identity.content_hash,
            availability: availability.to_string(),
            storage_backend,
            remote_size_bytes: identity.remote_size_bytes,
            version,
            project,
            taxonomy,
            file,
        });
    }
    Ok(dtos)
}

fn search(db: &Database, args: &SearchArgs) -> Result<SearchOutput, CliError> {
    let mut criteria = omera_domain::parse_query(&args.query);
    if let Some(folder_id) = args.folder_id {
        criteria.folder_id = Some(folder_id);
    }
    if let Some(album_id) = args.album_id {
        criteria.album_id = Some(album_id);
    }
    if let Some(tag) = &args.tag {
        match tag.parse::<i64>() {
            Ok(id) => criteria.tag_id = Some(id),
            Err(_) => criteria.tag_name = Some(tag.clone()),
        }
    }
    if args.favorite {
        criteria.is_favorite = Some(true);
    }
    if let Some(nsfw) = args.nsfw {
        criteria.is_nsfw = Some(nsfw);
    }
    if let Some(stack_id) = &args.stack_id {
        criteria.stack_id = Some(stack_id.clone());
    }

    if criteria.is_nsfw == Some(true) && !args.include_nsfw {
        return Err(CliError::refused(
            "nsfw_opt_in_required",
            "an explicit NSFW filter requires --include-nsfw; NSFW items are excluded by default",
        ));
    }

    let nsfw_excluded = if args.include_nsfw {
        0
    } else {
        criteria.is_nsfw = Some(false);
        let mut count_criteria = criteria.clone();
        count_criteria.is_nsfw = Some(true);
        count_criteria.limit = Some(1);
        count_criteria.offset = Some(0);
        count_criteria.cursor = None;
        db.search_gallery_files_page(&count_criteria)?.total
    };

    criteria.limit = Some(args.limit);
    criteria.sort = args.sort.or(Some(FileSortField::ModifiedAt));
    criteria.direction = args.direction;

    if let Some(offset) = args.offset {
        criteria.cursor = None;
        criteria.offset = Some(offset);
        let page = db.search_gallery_files_page(&criteria)?;
        let items = build_dtos(db, page.items, false)?;
        Ok(SearchOutput {
            items,
            total: page.total,
            nsfw_excluded,
            offset: Some(page.offset),
            next_cursor: None,
            prev_cursor: None,
            has_more: page.has_more,
        })
    } else {
        criteria.cursor = args.cursor.clone();
        criteria.offset = None;
        let page = db.search_gallery_files_cursor_page(&criteria)?;
        let items = build_dtos(db, page.items, false)?;
        Ok(SearchOutput {
            items,
            total: page.total,
            nsfw_excluded,
            offset: None,
            next_cursor: page.next_cursor,
            prev_cursor: page.prev_cursor,
            has_more: page.has_more,
        })
    }
}

fn show(db: &Database, args: &ShowArgs) -> Result<ShowOutput, CliError> {
    if args.ids.len() > MAX_ITEMS_PER_CALL {
        return Err(CliError::payload_too_large(format!(
            "at most {MAX_ITEMS_PER_CALL} ids are accepted per call"
        )));
    }
    let mut files = Vec::with_capacity(args.ids.len());
    for id in &args.ids {
        let file = db.get_file_by_id(*id)?.ok_or_else(|| {
            CliError::not_found("file_not_found", format!("no file with id {id}"))
        })?;
        files.push(file);
    }
    Ok(ShowOutput {
        files: build_dtos(db, files, args.raw)?,
    })
}

fn resolve_file(db: &Database, args: &ResolveArgs) -> Result<ResolveOutput, CliError> {
    let mut files = Vec::new();
    if let Ok(id) = args.query.parse::<i64>() {
        let file = db.get_file_by_id(id)?.ok_or_else(|| {
            CliError::not_found("file_not_found", format!("no file with id {id}"))
        })?;
        files.push(file);
    } else if let Some(file) = db.get_file_by_path(&args.query)? {
        files.push(file);
    } else if let Some(file) = db.get_file_by_asset_id(&args.query)? {
        files.push(file);
    } else {
        let criteria = SearchCriteria {
            text: Some(args.query.clone()),
            is_nsfw: Some(false),
            limit: Some(50),
            ..Default::default()
        };
        files = db.search_gallery_files_page(&criteria)?.items;
    }
    Ok(ResolveOutput {
        query: args.query.clone(),
        matches: build_dtos(db, files, false)?,
    })
}

fn folders(db: &Database) -> Result<FoldersOutput, CliError> {
    let counts = db.get_folder_file_counts()?;
    let roots = db.folder_root_ids()?;
    let folders = db
        .list_folders()?
        .into_iter()
        .map(|folder| FolderDto {
            root_id: roots.get(&folder.id).cloned(),
            count: counts.get(&folder.id).copied().unwrap_or(0),
            folder,
        })
        .collect();
    Ok(FoldersOutput { folders })
}

fn tags(db: &Database) -> Result<TagsOutput, CliError> {
    let counts = db.tag_counts()?;
    let tags = db
        .list_tags()?
        .into_iter()
        .map(|tag| TagDto {
            count: counts.get(&tag.id).copied().unwrap_or(0),
            tag,
        })
        .collect();
    Ok(TagsOutput { tags })
}

fn albums(db: &Database) -> Result<AlbumsOutput, CliError> {
    let counts = db.album_counts()?;
    let albums = db
        .list_albums()?
        .into_iter()
        .map(|album| AlbumDto {
            count: counts.get(&album.id).copied().unwrap_or(0),
            album,
        })
        .collect();
    Ok(AlbumsOutput { albums })
}

fn list_inference_models(data_dir: &Path) -> Vec<InferenceModel> {
    let mut models = Vec::new();
    for (kind, dir_name) in [("wd14", "wd14"), ("clip", "clip")] {
        let dir = data_dir.join("models").join(dir_name);
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut names: Vec<_> = entries
            .filter_map(|entry| entry.ok())
            .filter(|entry| entry.path().is_dir())
            .map(|entry| entry.path())
            .collect();
        names.sort();
        for path in names {
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().to_string())
                .unwrap_or_default();
            models.push(InferenceModel {
                kind,
                name,
                path: path.to_string_lossy().to_string(),
            });
        }
    }
    models
}

fn models(db: &Database, data_dir: &Path) -> Result<ModelsOutput, CliError> {
    Ok(ModelsOutput {
        checkpoint_models: db.get_checkpoint_models()?,
        inference_models: list_inference_models(data_dir),
        default_clip_model: crate::inference::default_clip_model_id(),
        default_tagger_model: crate::inference::default_tagger_model_id(data_dir),
        clip_models: crate::inference::installed_clip_models(data_dir),
        tagger_models: crate::inference::installed_tagger_models(data_dir),
        downloadable_clip_models: crate::inference::downloadable_clip_models(data_dir),
        downloadable_tagger_models: crate::inference::downloadable_tagger_models(data_dir),
    })
}

fn stats(db: &Database, args: &StatsArgs) -> Result<StatsOutput, CliError> {
    Ok(StatsOutput {
        counts: summary_counts(db)?,
        missing_total: db.count_missing_files()?,
        prompt_insights: db.get_prompt_insights(args.limit)?,
    })
}

fn same_library_path(left: &str, right: &str) -> bool {
    let normalize = |value: &str| {
        let value = value.strip_prefix(r"\\?\").unwrap_or(value);
        value.replace('\\', "/").trim_end_matches('/').to_string()
    };
    normalize(left).eq_ignore_ascii_case(&normalize(right))
}

fn libraries(resolved: &ResolvedLibrary, db: &Database) -> Result<LibrariesOutput, CliError> {
    let active_path = resolved.db_path.to_string_lossy().to_string();
    let mut entries = vec![LibraryEntry {
        name: "active".to_string(),
        library_id: library_id(db),
        database_path: active_path.clone(),
        active: true,
        exists: true,
        registered: false,
    }];
    let registered = omera_storage::library_registry::list(&resolved.data_dir)
        .map_err(|error| CliError::domain("registry_error", error.to_string()))?;
    for entry in registered {
        let path_text = entry.database_path.to_string_lossy().to_string();
        entries.push(LibraryEntry {
            active: same_library_path(&path_text, &active_path),
            exists: entry.database_path.is_file(),
            name: entry.name,
            library_id: entry.library_id,
            database_path: path_text,
            registered: true,
        });
    }
    Ok(LibrariesOutput {
        libraries: entries,
        data_dir: resolved.data_dir.to_string_lossy().to_string(),
        data_dir_source: resolved.data_dir_source.as_str(),
        warnings: resolved.warnings.clone(),
    })
}

fn recover(global: &GlobalOptions, args: &RecoverArgs) -> Result<Value, CliError> {
    if global.read_only && !args.dry_run {
        return Err(CliError::refused(
            "read_only",
            "--read-only refuses journal reconciliation; pass --dry-run to inspect only",
        ));
    }
    let resolved = resolve(global)?;
    if let Some(reason) =
        operation_journal::pending_recovery_reason(&resolved.db_path, Some(&resolved.data_dir))
    {
        return Err(CliError::refused("recovery_pending", reason));
    }
    // Reconcile under the exclusive schema/recovery lock so concurrent CLI or
    // desktop file operations cannot race the recovery pass.
    let wait = std::time::Duration::from_secs(global.wait_seconds.unwrap_or(0));
    let _lock = omera_storage::locks::acquire(
        &resolved.db_path,
        omera_storage::locks::LockClass::SchemaRecovery,
        "recover",
        &omera_storage::locks::library_identity_hash(&resolved.db_path).unwrap_or_default(),
        wait,
    )?;
    let db = if args.dry_run {
        Database::open_read_only(&resolved.db_path)?
    } else {
        Database::open_read_write(&resolved.db_path)?
    };
    resolved.check_library_name(&db)?;
    let report: RecoveryReport = if args.dry_run {
        operation_journal::reconcile(&db, true)?
    } else {
        operation_journal::reconcile(&db, false)?
    };
    to_value(report)
}

fn preview_thumbnail(global: &GlobalOptions, args: &ThumbnailArgs) -> Result<Value, CliError> {
    let resolved = resolve(global)?;
    let db = resolved.open_read_only()?;
    let file = preview::require_file(&db, args.file_id)?;
    preview::ensure_preview_nsfw_allowed(std::slice::from_ref(&file), args.include_nsfw)?;
    let format = PreviewFormat::from_path(&args.out)?;
    let rendered = preview::render_thumbnail(&resolved.state_root(), &file, args.max_edge, format)?;
    let source_path = Path::new(&file.path);
    let out = preview::write_preview_output(
        &args.out,
        &rendered,
        &[source_path, resolved.db_path.as_path()],
    )?;
    let dto = build_dtos(&db, vec![file], false)?
        .into_iter()
        .next()
        .ok_or_else(|| CliError::domain("serialization_error", "thumbnail file DTO missing"))?;
    Ok(json!({
        "out": out.to_string_lossy().to_string(),
        "format": format.name(),
        "mime_type": rendered.mime_type(),
        "width": rendered.width,
        "height": rendered.height,
        "bytes": rendered.bytes.len(),
        "max_edge": args.max_edge,
        "file_id": dto.file.id,
        "asset_id": dto.asset_id,
        "file": dto,
    }))
}

fn preview_contact_sheet(
    global: &GlobalOptions,
    args: &ContactSheetArgs,
) -> Result<Value, CliError> {
    let resolved = resolve(global)?;
    let db = resolved.open_read_only()?;
    let mut files = Vec::with_capacity(args.ids.len());
    for id in &args.ids {
        files.push(preview::require_file(&db, *id)?);
    }
    preview::ensure_preview_nsfw_allowed(&files, args.include_nsfw)?;
    let format = PreviewFormat::from_path(&args.out)?;
    let sheet = preview::render_contact_sheet(
        &resolved.state_root(),
        &files,
        args.columns,
        args.max_edge,
        format,
    )?;

    let mut protected: Vec<PathBuf> = files.iter().map(|file| PathBuf::from(&file.path)).collect();
    protected.push(resolved.db_path.clone());
    let protected_refs: Vec<&Path> = protected.iter().map(PathBuf::as_path).collect();
    let out = preview::write_preview_output(&args.out, &sheet.image, &protected_refs)?;

    let dtos = build_dtos(&db, files.clone(), false)?;
    let mut items = Vec::with_capacity(files.len());
    for ((file, dto), tile) in files.iter().zip(dtos).zip(sheet.tiles.iter()) {
        let metadata = file.metadata.as_ref();
        let model = metadata.and_then(|metadata| metadata.model_name.clone());
        let prompt = preview::preview_prompt(file);
        let label = preview::preview_label(file);
        items.push(json!({
            "index": tile.index,
            "file_id": file.id,
            "asset_id": dto.asset_id,
            "library_id": dto.library_id,
            "root_id": dto.root_id,
            "relative_path": dto.relative_path,
            "is_nsfw": file.is_nsfw,
            "model": model,
            "prompt": prompt,
            "label": label,
            "x": tile.x,
            "y": tile.y,
            "width": tile.width,
            "height": tile.height,
        }));
    }

    Ok(json!({
        "out": out.to_string_lossy().to_string(),
        "format": format.name(),
        "mime_type": sheet.image.mime_type(),
        "width": sheet.image.width,
        "height": sheet.image.height,
        "bytes": sheet.image.bytes.len(),
        "columns": sheet.columns,
        "rows": sheet.rows,
        "cell_size": sheet.cell_size,
        "margin": sheet.margin,
        "gap": sheet.gap,
        "max_edge": args.max_edge,
        "items": items,
    }))
}
