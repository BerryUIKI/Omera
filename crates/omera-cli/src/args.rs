//! Minimal, dependency-free argument parsing for the M1 command set.

use std::collections::BTreeSet;
use std::path::PathBuf;

use omera_domain::{
    ExportFormat, ExportSidecar, FileSortField, MetadataPrivacyMode, PageCursor, RelationKind,
    SortDirection, TaxonomyDimension, TransformFormat, TransformMetadataPolicy, TransformSpec,
};

use crate::error::CliError;
use crate::permissions::{parse_allow_values, Permission};
use crate::preview::{
    validate_contact_sheet_columns, validate_contact_sheet_edge, validate_thumbnail_edge,
    DEFAULT_CONTACT_SHEET_COLUMNS, DEFAULT_CONTACT_SHEET_EDGE, DEFAULT_THUMBNAIL_EDGE,
    MAX_CONTACT_SHEET_IMAGES,
};
use omera_storage::locks::MAX_WAIT_SECONDS;

pub const DEFAULT_LIMIT: usize = 50;
pub const MAX_LIMIT: usize = 200;
pub const MAX_ITEMS_PER_CALL: usize = 10_000;
pub const MAX_MANIFEST_IDS: usize = 100;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GlobalOptions {
    pub json: bool,
    pub compact: bool,
    pub quiet: bool,
    pub read_only: bool,
    pub db: Option<PathBuf>,
    pub data_dir: Option<PathBuf>,
    pub library: Option<String>,
    /// Optional wait before reporting a lock conflict (RFC `--wait <s>`).
    pub wait_seconds: Option<u64>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    Help,
    Version,
    Info,
    Search(SearchArgs),
    Show(ShowArgs),
    Resolve(ResolveArgs),
    Folders,
    Tags,
    Albums,
    Models,
    Stats(StatsArgs),
    LibrariesList,
    LibrariesCreate(LibraryAddArgs),
    LibrariesAdd(LibraryAddArgs),
    LibrariesRemove(LibrarySelectorArgs),
    LibrariesSwitch(LibrarySelectorArgs),
    LibrariesExportManifest(LibraryExportManifestArgs),
    LibrariesImportManifest(LibraryImportManifestArgs),
    AssetsAvailability(AssetsIdArgs),
    AssetsFetch(AssetsIdArgs),
    AssetsHash(AssetsHashArgs),
    FindDuplicates(FindDuplicatesArgs),
    FoldersRemap(FoldersRemapArgs),
    Related(RelatedArgs),
    RelationsAdd(RelationAddArgs),
    RelationsRemove(RelationRemoveArgs),
    RelationsList(RelationsListArgs),
    Compare(CompareArgs),
    VersionsList(VersionsListArgs),
    VersionsAdd(VersionAddArgs),
    VersionsFinal(VersionTargetArgs),
    VersionsUnmark(VersionTargetArgs),
    VersionsRemove(VersionTargetArgs),
    VersionsCompare(CompareArgs),
    MetadataImport(MetadataImportArgs),
    ProjectsList,
    ProjectShow(ProjectShowArgs),
    TaxonomyList(TaxonomyListArgs),
    TaxonomyValues(TaxonomyValuesArgs),
    TaxonomySet(TaxonomySetArgs),
    TaxonomyClear(TaxonomyClearArgs),
    Thumbnail(ThumbnailArgs),
    ContactSheet(ContactSheetArgs),
    Mcp(McpArgs),
    Recover(RecoverArgs),
    TagsCreate(TagCreateArgs),
    TagsDelete(TagDeleteArgs),
    FilesTag(TagFilesArgs),
    FilesUntag(TagFilesArgs),
    AlbumsCreate(AlbumCreateArgs),
    AlbumsRename(AlbumRenameArgs),
    AlbumsDelete(AlbumDeleteArgs),
    AlbumsAdd(AlbumFilesArgs),
    AlbumsRemove(AlbumFilesArgs),
    Rate(RateArgs),
    Favorite(FlagArgs),
    Nsfw(FlagArgs),
    JobsList(JobsListArgs),
    JobsStatus(JobsStatusArgs),
    JobsCancel(JobIdArgs),
    JobsResume(JobsResumeArgs),
    /// Hidden detached-worker entry point (`__job-worker <id>`).
    JobWorker(JobWorkerArgs),
    FoldersAdd(AddFolderArgs),
    Scan(ScanArgs),
    Import(ImportArgs),
    Move(MoveArgs),
    Trash(TrashArgs),
    Cull(CullArgs),
    Transform(TransformArgs),
    Export(ExportArgs),
    EstimateExport(EstimateExportArgs),
    ExportManifest(ExportManifestArgs),
    Similar(SimilarArgs),
    EmbeddingsIndex(EmbeddingsIndexArgs),
    EmbeddingsStatus(EmbeddingsStatusArgs),
    Autotag(AutotagArgs),
    ModelsDownload(ModelsDownloadArgs),
}

#[derive(Debug, Clone, PartialEq)]
pub struct SimilarArgs {
    pub file_id: i64,
    pub model: Option<String>,
    pub limit: usize,
    pub threshold: Option<f32>,
    pub include_nsfw: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmbeddingsIndexArgs {
    pub folder_id: Option<i64>,
    pub model: Option<String>,
    pub detach: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmbeddingsStatusArgs {
    pub model: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AutotagArgs {
    pub ids: Vec<i64>,
    pub model: Option<String>,
    pub threshold: Option<f32>,
    pub character_threshold: Option<f32>,
    pub write: bool,
    pub detach: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelsDownloadArgs {
    pub id: String,
    pub mirror: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransformArgs {
    pub ids: Vec<i64>,
    pub format: TransformFormat,
    pub out: PathBuf,
    pub quality: Option<u8>,
    pub max_edge: Option<u32>,
    pub scale_percent: Option<u32>,
    pub align_multiple: Option<u32>,
    pub target_size_kb: Option<u32>,
    pub metadata_policy: TransformMetadataPolicy,
    pub overwrite: bool,
    pub dry_run: bool,
    pub plan_id: Option<String>,
    pub detach: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportArgs {
    pub ids: Vec<i64>,
    pub format: ExportFormat,
    pub out: PathBuf,
    pub quality: u8,
    pub privacy: MetadataPrivacyMode,
    pub sidecar: ExportSidecar,
    pub filename_template: String,
    pub max_edge: Option<u32>,
    pub overwrite: bool,
    pub dry_run: bool,
    pub plan_id: Option<String>,
    pub detach: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EstimateExportArgs {
    pub ids: Vec<i64>,
    pub format: ExportFormat,
    pub quality: u8,
    pub privacy: MetadataPrivacyMode,
    pub sidecar: ExportSidecar,
    pub filename_template: String,
    pub max_edge: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportManifestArgs {
    pub ids: Vec<i64>,
    pub out: PathBuf,
    pub format: Option<String>,
    pub overwrite: bool,
}

pub const DEFAULT_EXPORT_QUALITY: u8 = 85;
pub const DEFAULT_EXPORT_TEMPLATE: &str = "{name}";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddFolderArgs {
    pub path: String,
    /// `link`, `managed` or `pipeline`.
    pub mode: String,
    pub source: Option<String>,
    pub ingest_action: Option<String>,
    pub grace_period_hours: Option<i32>,
    pub auto_harvest: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanArgs {
    pub folder_id: Option<i64>,
    pub wait: bool,
    pub detach: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportArgs {
    pub paths: Vec<String>,
    pub folder_id: i64,
    pub move_files: bool,
    pub transform_spec: Option<TransformSpec>,
    pub dry_run: bool,
    pub plan_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MoveArgs {
    pub ids: Vec<i64>,
    pub to: i64,
    pub dry_run: bool,
    pub plan_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrashArgs {
    pub ids: Vec<i64>,
    pub dry_run: bool,
    pub plan_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CullArgs {
    pub stack_id: String,
    pub min_rating: u8,
    pub dry_run: bool,
    pub plan_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobsListArgs {
    pub limit: usize,
    pub job_type: Option<String>,
    pub state: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobsStatusArgs {
    pub id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobIdArgs {
    pub id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobsResumeArgs {
    pub id: String,
    pub detach: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobWorkerArgs {
    pub id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TagCreateArgs {
    pub name: String,
    pub color: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TagDeleteArgs {
    pub target: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TagFilesArgs {
    /// Tag name or numeric id.
    pub tag: String,
    pub ids: Vec<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlbumCreateArgs {
    pub name: String,
    pub description: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlbumRenameArgs {
    pub id: i64,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlbumDeleteArgs {
    pub id: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlbumFilesArgs {
    pub album_id: i64,
    pub ids: Vec<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RateArgs {
    pub ids: Vec<i64>,
    /// 0 clears the rating; 1–10 sets it.
    pub rating: u8,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlagArgs {
    pub ids: Vec<i64>,
    pub on: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThumbnailArgs {
    pub file_id: i64,
    pub out: PathBuf,
    pub max_edge: u32,
    pub include_nsfw: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContactSheetArgs {
    pub ids: Vec<i64>,
    pub out: PathBuf,
    pub columns: usize,
    pub max_edge: u32,
    pub include_nsfw: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryAddArgs {
    pub name: String,
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibrarySelectorArgs {
    pub selector: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryExportManifestArgs {
    pub out: String,
    pub overwrite: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryImportManifestArgs {
    pub path: String,
    pub mappings: Vec<(String, String)>,
    pub dry_run: bool,
    pub adopt_library_id: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetsIdArgs {
    pub ids: Vec<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetsHashArgs {
    pub ids: Vec<i64>,
    pub limit: Option<usize>,
    pub detach: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FindDuplicatesArgs {
    pub include_nsfw: bool,
    pub limit: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoldersRemapArgs {
    pub root_id: String,
    pub new_path: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelatedArgs {
    pub file_id: i64,
    pub include_nsfw: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelationAddArgs {
    pub from_id: i64,
    pub to_id: i64,
    pub kind: RelationKind,
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelationRemoveArgs {
    pub relation_id: Option<i64>,
    pub from_id: Option<i64>,
    pub to_id: Option<i64>,
    pub kind: Option<RelationKind>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelationsListArgs {
    pub file_id: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompareArgs {
    pub ids: Vec<i64>,
    pub include_raw: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaxonomyListArgs {
    pub file_id: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaxonomyValuesArgs {
    pub dimension: Option<TaxonomyDimension>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaxonomySetArgs {
    pub ids: Vec<i64>,
    pub character: Option<String>,
    pub costume: Option<String>,
    pub expression: Option<String>,
    pub action: Option<String>,
    pub style: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaxonomyClearArgs {
    pub ids: Vec<i64>,
    pub dimension: Option<TaxonomyDimension>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectShowArgs {
    pub selector: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetadataImportArgs {
    pub path: String,
    pub overwrite: bool,
    pub dry_run: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VersionsListArgs {
    pub file_id: i64,
    pub include_nsfw: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VersionAddArgs {
    pub anchor_id: i64,
    pub file_id: i64,
    pub label: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VersionTargetArgs {
    pub file_id: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpArgs {
    pub requested_permissions: BTreeSet<Permission>,
    /// Optional explicit allowed-library selectors for multi-library MCP.
    pub allowed_libraries: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoverArgs {
    pub dry_run: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchArgs {
    pub query: String,
    pub folder_id: Option<i64>,
    pub album_id: Option<i64>,
    pub tag: Option<String>,
    pub favorite: bool,
    pub nsfw: Option<bool>,
    pub include_nsfw: bool,
    pub stack_id: Option<String>,
    pub limit: usize,
    pub offset: Option<usize>,
    pub cursor: Option<PageCursor>,
    pub sort: Option<FileSortField>,
    pub direction: Option<SortDirection>,
    /// Semantic text query (`--semantic`); empty for structured search.
    pub semantic: Option<String>,
    /// Optional embedding model id/path used with `--semantic`.
    pub model: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShowArgs {
    pub ids: Vec<i64>,
    pub raw: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolveArgs {
    pub query: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatsArgs {
    pub limit: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Parsed {
    pub global: GlobalOptions,
    pub command: Command,
}

pub fn parse(args: &[String]) -> Result<Parsed, CliError> {
    let mut global = GlobalOptions::default();
    let mut rest = Vec::new();
    let mut help = false;
    let mut version = false;
    let mut index = 0;

    while index < args.len() {
        let arg = args[index].as_str();
        match arg {
            "--json" => global.json = true,
            "--compact" => global.compact = true,
            "--quiet" => global.quiet = true,
            "--read-only" => global.read_only = true,
            "-h" | "--help" => help = true,
            "-V" | "--version" => version = true,
            "--db" => global.db = Some(PathBuf::from(value_after(args, &mut index, "--db")?)),
            "--data-dir" => {
                global.data_dir = Some(PathBuf::from(value_after(args, &mut index, "--data-dir")?))
            }
            "--library" => global.library = Some(value_after(args, &mut index, "--library")?),
            "--wait" => {
                // `--wait <seconds>` is a global lock-wait bound; a bare
                // `--wait` (for example on `scan`) is left for the subcommand.
                let has_numeric_value = args
                    .get(index + 1)
                    .is_some_and(|value| value.parse::<u64>().is_ok());
                if has_numeric_value {
                    let value = value_after(args, &mut index, "--wait")?;
                    global.wait_seconds = Some(parse_wait_seconds(&value)?);
                } else {
                    rest.push("--wait".to_string());
                }
            }
            other if other.starts_with("--wait=") => {
                global.wait_seconds = Some(parse_wait_seconds(&other["--wait=".len()..])?);
            }
            other if other.starts_with("--db=") => {
                global.db = Some(PathBuf::from(&other["--db=".len()..]))
            }
            other if other.starts_with("--data-dir=") => {
                global.data_dir = Some(PathBuf::from(&other["--data-dir=".len()..]))
            }
            other if other.starts_with("--library=") => {
                global.library = Some(other["--library=".len()..].to_string())
            }
            other => rest.push(other.to_string()),
        }
        index += 1;
    }

    if help {
        return Ok(Parsed {
            global,
            command: Command::Help,
        });
    }
    if version {
        return Ok(Parsed {
            global,
            command: Command::Version,
        });
    }
    let Some((command, command_args)) = rest.split_first() else {
        return Ok(Parsed {
            global,
            command: Command::Help,
        });
    };

    let command = match command.as_str() {
        "info" => {
            expect_no_args("info", command_args)?;
            Command::Info
        }
        "search" => Command::Search(parse_search(command_args)?),
        "show" => Command::Show(parse_show(command_args)?),
        "resolve" => Command::Resolve(parse_resolve(command_args)?),
        "folders" => parse_folders(command_args)?,
        "scan" => Command::Scan(parse_scan(command_args)?),
        "import" => Command::Import(parse_import(command_args)?),
        "move" => Command::Move(parse_move(command_args)?),
        "trash" => Command::Trash(parse_trash(command_args)?),
        "cull" => Command::Cull(parse_cull(command_args)?),
        "transform" => Command::Transform(parse_transform(command_args)?),
        "export" => Command::Export(parse_export(command_args)?),
        "estimate-export" => Command::EstimateExport(parse_estimate_export(command_args)?),
        "export-manifest" => Command::ExportManifest(parse_export_manifest(command_args)?),
        "similar" => Command::Similar(parse_similar(command_args)?),
        "embeddings" => parse_embeddings(command_args)?,
        "autotag" => Command::Autotag(parse_autotag(command_args)?),
        "tags" => {
            if command_args.is_empty() {
                Command::Tags
            } else {
                match command_args[0].as_str() {
                    "create" => Command::TagsCreate(parse_tag_create(&command_args[1..])?),
                    "delete" => Command::TagsDelete(parse_tag_delete(&command_args[1..])?),
                    other => {
                        return Err(CliError::usage(format!(
                            "unknown tags subcommand '{other}'; usage: omera-cli tags [create <name> [--color <hex>] | delete <id|name>]"
                        )))
                    }
                }
            }
        }
        "albums" => {
            if command_args.is_empty() {
                Command::Albums
            } else {
                match command_args[0].as_str() {
                    "create" => Command::AlbumsCreate(parse_album_create(&command_args[1..])?),
                    "rename" => Command::AlbumsRename(parse_album_rename(&command_args[1..])?),
                    "delete" => Command::AlbumsDelete(parse_album_delete(&command_args[1..])?),
                    "add" => Command::AlbumsAdd(parse_album_files(&command_args[1..], "albums add")?),
                    "remove" => {
                        Command::AlbumsRemove(parse_album_files(&command_args[1..], "albums remove")?)
                    }
                    other => {
                        return Err(CliError::usage(format!(
                            "unknown albums subcommand '{other}'; usage: omera-cli albums [create <name> [--description <text>] | rename <id> <name> | delete <id> | add <id> <file-ids...> | remove <id> <file-ids...>]"
                        )))
                    }
                }
            }
        }
        "files" => match command_args.first().map(String::as_str) {
            Some("tag") => Command::FilesTag(parse_tag_files(&command_args[1..], "files tag")?),
            Some("untag") => {
                Command::FilesUntag(parse_tag_files(&command_args[1..], "files untag")?)
            }
            _ => {
                return Err(CliError::usage(
                    "usage: omera-cli files <tag|untag> <tag-name-or-id> <file-ids...>",
                ))
            }
        },
        "rate" => Command::Rate(parse_rate(command_args)?),
        "favorite" => Command::Favorite(parse_flag(command_args, "favorite")?),
        "nsfw" => Command::Nsfw(parse_flag(command_args, "nsfw")?),
        "jobs" => parse_jobs(command_args)?,
        "__job-worker" => match command_args {
            [id] if !id.starts_with("--") => Command::JobWorker(JobWorkerArgs { id: id.clone() }),
            _ => return Err(CliError::usage("__job-worker requires exactly one job id")),
        },
        "models" => parse_models(command_args)?,
        "stats" => Command::Stats(parse_stats(command_args)?),
        "libraries" => parse_libraries(command_args)?,
        "assets" => parse_assets(command_args)?,
        "related" => Command::Related(parse_related(command_args)?),
        "relations" => parse_relations(command_args)?,
        "compare" => Command::Compare(parse_compare(command_args)?),
        "find-duplicates" => Command::FindDuplicates(parse_find_duplicates(command_args)?),
        "versions" => parse_versions(command_args)?,
        "metadata" => parse_metadata(command_args)?,
        "projects" => parse_projects(command_args)?,
        "taxonomy" => parse_taxonomy(command_args)?,
        "mcp" => Command::Mcp(parse_mcp(command_args)?),
        "thumbnail" => Command::Thumbnail(parse_thumbnail(command_args)?),
        "contact-sheet" => Command::ContactSheet(parse_contact_sheet(command_args)?),
        "recover" => Command::Recover(parse_recover(command_args)?),
        "help" => Command::Help,
        unknown => {
            return Err(CliError::usage(format!(
                "unknown command '{unknown}'; run 'omera-cli --help' for available commands"
            )));
        }
    };

    Ok(Parsed { global, command })
}

fn expect_no_args(command: &str, args: &[String]) -> Result<(), CliError> {
    if args.is_empty() {
        Ok(())
    } else {
        Err(CliError::usage(format!(
            "'{command}' accepts no arguments, got: {}",
            args.join(" ")
        )))
    }
}

fn value_after(args: &[String], index: &mut usize, flag: &str) -> Result<String, CliError> {
    *index += 1;
    args.get(*index)
        .cloned()
        .ok_or_else(|| CliError::usage(format!("{flag} requires a value")))
}

fn parse_wait_seconds(value: &str) -> Result<u64, CliError> {
    let seconds = value.parse::<u64>().map_err(|_| {
        CliError::usage(format!("--wait expects a number of seconds, got '{value}'"))
    })?;
    if seconds > MAX_WAIT_SECONDS {
        return Err(CliError::usage(format!(
            "--wait may be at most {MAX_WAIT_SECONDS} seconds"
        )));
    }
    Ok(seconds)
}

fn parse_recover(args: &[String]) -> Result<RecoverArgs, CliError> {
    let mut dry_run = false;
    for arg in args {
        match arg.as_str() {
            "--dry-run" => dry_run = true,
            other => {
                return Err(CliError::usage(format!(
                    "unknown argument '{other}' for recover; only --dry-run is supported"
                )))
            }
        }
    }
    Ok(RecoverArgs { dry_run })
}

fn parse_id(value: &str, flag: &str) -> Result<i64, CliError> {
    value
        .parse::<i64>()
        .map_err(|_| CliError::usage(format!("{flag} expects a numeric id, got '{value}'")))
}

fn parse_search(args: &[String]) -> Result<SearchArgs, CliError> {
    let mut query_terms = Vec::new();
    let mut folder_id = None;
    let mut album_id = None;
    let mut tag = None;
    let mut favorite = false;
    let mut nsfw = None;
    let mut include_nsfw = false;
    let mut stack_id = None;
    let mut limit = DEFAULT_LIMIT;
    let mut offset = None;
    let mut cursor = None;
    let mut sort = None;
    let mut direction = None;
    let mut semantic = None;
    let mut model = None;

    let mut index = 0;
    while index < args.len() {
        let arg = args[index].as_str();
        match arg {
            "--semantic" => semantic = Some(value_after(args, &mut index, arg)?),
            "--model" => model = Some(value_after(args, &mut index, arg)?),
            "--folder" => folder_id = Some(parse_id(&value_after(args, &mut index, arg)?, arg)?),
            "--album" => album_id = Some(parse_id(&value_after(args, &mut index, arg)?, arg)?),
            "--tag" => tag = Some(value_after(args, &mut index, arg)?),
            "--favorite" => favorite = true,
            "--nsfw" => nsfw = Some(true),
            "--sfw" => nsfw = Some(false),
            "--include-nsfw" => include_nsfw = true,
            "--stack" => stack_id = Some(value_after(args, &mut index, arg)?),
            "--limit" => {
                let raw = value_after(args, &mut index, arg)?;
                let parsed = raw.parse::<usize>().map_err(|_| {
                    CliError::usage(format!("--limit expects a positive integer, got '{raw}'"))
                })?;
                if parsed == 0 || parsed > MAX_LIMIT {
                    return Err(CliError::payload_too_large(format!(
                        "--limit must be between 1 and {MAX_LIMIT}"
                    )));
                }
                limit = parsed;
            }
            "--offset" => {
                let raw = value_after(args, &mut index, arg)?;
                offset = Some(raw.parse::<usize>().map_err(|_| {
                    CliError::usage(format!(
                        "--offset expects a non-negative integer, got '{raw}'"
                    ))
                })?);
            }
            "--cursor" => {
                let raw = value_after(args, &mut index, arg)?;
                cursor = Some(serde_json::from_str::<PageCursor>(&raw).map_err(|error| {
                    CliError::usage(format!(
                        "--cursor expects a JSON object like {{\"sort_value\":\"...\",\"id\":123}}: {error}"
                    ))
                })?);
            }
            "--sort" => {
                let raw = value_after(args, &mut index, arg)?;
                sort = Some(parse_sort(&raw)?);
            }
            "--direction" => {
                let raw = value_after(args, &mut index, arg)?;
                direction = Some(match raw.to_ascii_lowercase().as_str() {
                    "asc" => SortDirection::Asc,
                    "desc" => SortDirection::Desc,
                    _ => {
                        return Err(CliError::usage(format!(
                            "--direction expects 'asc' or 'desc', got '{raw}'"
                        )));
                    }
                });
            }
            other if other.starts_with("--") => {
                return Err(CliError::usage(format!(
                    "unknown option '{other}' for search"
                )));
            }
            other => query_terms.push(other.to_string()),
        }
        index += 1;
    }

    if cursor.is_some() && offset.is_some() {
        return Err(CliError::usage("--cursor and --offset cannot be combined"));
    }
    if semantic.is_some() {
        if !query_terms.is_empty() {
            return Err(CliError::usage(
                "--semantic cannot be combined with positional query terms; use filters to narrow the scope",
            ));
        }
        if cursor.is_some() {
            return Err(CliError::usage("--cursor is not supported with --semantic"));
        }
        if sort.is_some() || direction.is_some() {
            return Err(CliError::usage(
                "--sort and --direction are not supported with --semantic",
            ));
        }
        if semantic
            .as_deref()
            .map(|text| text.trim().is_empty())
            .unwrap_or(true)
        {
            return Err(CliError::usage("--semantic requires non-empty text"));
        }
    } else if model.is_some() {
        return Err(CliError::usage("--model is only supported with --semantic"));
    }

    Ok(SearchArgs {
        query: query_terms.join(" "),
        folder_id,
        album_id,
        tag,
        favorite,
        nsfw,
        include_nsfw,
        stack_id,
        limit,
        offset,
        cursor,
        sort,
        direction,
        semantic,
        model,
    })
}

fn parse_threshold_value(value: &str, flag: &str) -> Result<f32, CliError> {
    let parsed = value.parse::<f32>().map_err(|_| {
        CliError::usage(format!(
            "{flag} expects a number between 0 and 1, got '{value}'"
        ))
    })?;
    if !parsed.is_finite() || !(0.0..=1.0).contains(&parsed) {
        return Err(CliError::usage(format!(
            "{flag} must be between 0 and 1, got '{value}'"
        )));
    }
    Ok(parsed)
}

fn parse_similarity_floor(value: &str) -> Result<f32, CliError> {
    let parsed = value.parse::<f32>().map_err(|_| {
        CliError::usage(format!(
            "--threshold expects a similarity between -1 and 1, got '{value}'"
        ))
    })?;
    if !parsed.is_finite() || !(-1.0..=1.0).contains(&parsed) {
        return Err(CliError::usage(format!(
            "--threshold must be between -1 and 1, got '{value}'"
        )));
    }
    Ok(parsed)
}

fn parse_similar(args: &[String]) -> Result<SimilarArgs, CliError> {
    let mut file_id = None;
    let mut model = None;
    let mut limit = DEFAULT_LIMIT;
    let mut threshold = None;
    let mut include_nsfw = false;
    let mut index = 0;
    while index < args.len() {
        let arg = args[index].as_str();
        match arg {
            "--model" => model = Some(value_after(args, &mut index, arg)?),
            "--limit" => {
                let raw = value_after(args, &mut index, arg)?;
                let parsed = raw.parse::<usize>().map_err(|_| {
                    CliError::usage(format!("--limit expects a positive integer, got '{raw}'"))
                })?;
                if parsed == 0 || parsed > MAX_LIMIT {
                    return Err(CliError::payload_too_large(format!(
                        "--limit must be between 1 and {MAX_LIMIT}"
                    )));
                }
                limit = parsed;
            }
            "--threshold" => {
                threshold = Some(parse_similarity_floor(&value_after(
                    args, &mut index, arg,
                )?)?)
            }
            "--include-nsfw" => include_nsfw = true,
            other if other.starts_with("--") => {
                return Err(CliError::usage(format!(
                    "unknown option '{other}' for similar"
                )));
            }
            other => {
                if file_id.is_some() {
                    return Err(CliError::usage(
                        "usage: omera-cli similar <file-id> [--model <id>] [--limit N] [--threshold N] [--include-nsfw]",
                    ));
                }
                file_id = Some(parse_id(other, "similar")?);
            }
        }
        index += 1;
    }
    let Some(file_id) = file_id else {
        return Err(CliError::usage(
            "usage: omera-cli similar <file-id> [--model <id>] [--limit N] [--threshold N] [--include-nsfw]",
        ));
    };
    Ok(SimilarArgs {
        file_id,
        model,
        limit,
        threshold,
        include_nsfw,
    })
}

fn parse_embeddings(args: &[String]) -> Result<Command, CliError> {
    let Some((subcommand, rest)) = args.split_first() else {
        return Err(CliError::usage(
            "usage: omera-cli embeddings <index [--folder <id>] [--model <id>] [--detach] | status [--model <id>]>",
        ));
    };
    match subcommand.as_str() {
        "index" => {
            let mut folder_id = None;
            let mut model = None;
            let mut detach = false;
            let mut index = 0;
            while index < rest.len() {
                let arg = rest[index].as_str();
                match arg {
                    "--folder" => {
                        folder_id = Some(parse_id(&value_after(rest, &mut index, arg)?, arg)?)
                    }
                    "--model" => model = Some(value_after(rest, &mut index, arg)?),
                    "--detach" => detach = true,
                    other => {
                        return Err(CliError::usage(format!(
                            "unknown option '{other}' for embeddings index"
                        )))
                    }
                }
                index += 1;
            }
            Ok(Command::EmbeddingsIndex(EmbeddingsIndexArgs {
                folder_id,
                model,
                detach,
            }))
        }
        "status" => {
            let mut model = None;
            let mut index = 0;
            while index < rest.len() {
                let arg = rest[index].as_str();
                match arg {
                    "--model" => model = Some(value_after(rest, &mut index, arg)?),
                    other => {
                        return Err(CliError::usage(format!(
                            "unknown option '{other}' for embeddings status"
                        )))
                    }
                }
                index += 1;
            }
            Ok(Command::EmbeddingsStatus(EmbeddingsStatusArgs { model }))
        }
        other => Err(CliError::usage(format!(
            "unknown embeddings subcommand '{other}'; usage: omera-cli embeddings <index|status>"
        ))),
    }
}

fn parse_autotag(args: &[String]) -> Result<AutotagArgs, CliError> {
    let mut ids = Vec::new();
    let mut model = None;
    let mut threshold = None;
    let mut character_threshold = None;
    let mut write = false;
    let mut detach = false;
    let mut positional_only = false;
    let mut index = 0;
    while index < args.len() {
        let arg = args[index].as_str();
        if positional_only {
            ids.push(parse_id(arg, "autotag")?);
        } else {
            match arg {
                "--" => positional_only = true,
                "--model" => model = Some(value_after(args, &mut index, arg)?),
                "--threshold" => {
                    threshold = Some(parse_threshold_value(
                        &value_after(args, &mut index, arg)?,
                        "--threshold",
                    )?)
                }
                "--character-threshold" => {
                    character_threshold = Some(parse_threshold_value(
                        &value_after(args, &mut index, arg)?,
                        "--character-threshold",
                    )?)
                }
                "--write" => write = true,
                "--detach" => detach = true,
                other if other.starts_with("--") => {
                    return Err(CliError::usage(format!(
                        "unknown option '{other}' for autotag"
                    )))
                }
                other => ids.push(parse_id(other, "autotag")?),
            }
        }
        if ids.len() > MAX_ITEMS_PER_CALL {
            return Err(CliError::payload_too_large(format!(
                "at most {MAX_ITEMS_PER_CALL} ids are accepted per call"
            )));
        }
        index += 1;
    }
    if ids.is_empty() {
        return Err(CliError::usage(
            "usage: omera-cli autotag <ids...> [--model <path-or-id>] [--threshold 0-1] [--write] [--detach]",
        ));
    }
    Ok(AutotagArgs {
        ids,
        model,
        threshold,
        character_threshold,
        write,
        detach,
    })
}

fn parse_models(args: &[String]) -> Result<Command, CliError> {
    let Some((first, rest)) = args.split_first() else {
        return Ok(Command::Models);
    };
    match first.as_str() {
        "list" => {
            expect_no_args("models list", rest)?;
            Ok(Command::Models)
        }
        "download" => {
            let mut id = None;
            let mut mirror = "auto".to_string();
            let mut index = 0;
            while index < rest.len() {
                let arg = rest[index].as_str();
                match arg {
                    "--mirror" | "--source" => {
                        mirror = value_after(rest, &mut index, arg)?;
                    }
                    other if other.starts_with("--") => {
                        return Err(CliError::usage(format!(
                            "unknown option '{other}' for models download"
                        )))
                    }
                    other => {
                        if id.is_some() {
                            return Err(CliError::usage(
                                "usage: omera-cli models download <id> [--mirror auto|modelscope|hf-mirror|huggingface]",
                            ));
                        }
                        id = Some(other.to_string());
                    }
                }
                index += 1;
            }
            let Some(id) = id else {
                return Err(CliError::usage(
                    "usage: omera-cli models download <id> [--mirror auto|modelscope|hf-mirror|huggingface]",
                ));
            };
            if !crate::inference::TAGGER_MIRRORS.contains(&mirror.as_str()) {
                return Err(CliError::usage(format!(
                    "--mirror expects auto, modelscope, hf-mirror or huggingface, got '{mirror}'"
                )));
            }
            Ok(Command::ModelsDownload(ModelsDownloadArgs { id, mirror }))
        }
        other => Err(CliError::usage(format!(
            "unknown models subcommand '{other}'; usage: omera-cli models [list | download <id> [--mirror <source>]]"
        ))),
    }
}

fn parse_sort(value: &str) -> Result<FileSortField, CliError> {
    match value.to_ascii_lowercase().as_str() {
        "modified_at" | "modified" | "mtime" => Ok(FileSortField::ModifiedAt),
        "path" => Ok(FileSortField::Path),
        "size_bytes" | "size" => Ok(FileSortField::SizeBytes),
        "rating" => Ok(FileSortField::Rating),
        "aesthetic_score" | "aesthetic" => Ok(FileSortField::AestheticScore),
        "missing_at" | "missing" => Ok(FileSortField::MissingAt),
        _ => Err(CliError::usage(format!(
            "--sort expects one of modified_at, path, size_bytes, rating, aesthetic_score, missing_at; got '{value}'"
        ))),
    }
}

fn parse_show(args: &[String]) -> Result<ShowArgs, CliError> {
    let mut ids = Vec::new();
    let mut raw = false;
    for arg in args {
        match arg.as_str() {
            "--raw" => raw = true,
            other if other.starts_with("--") => {
                return Err(CliError::usage(format!(
                    "unknown option '{other}' for show"
                )));
            }
            other => ids.push(parse_id(other, "show")?),
        }
    }
    if ids.is_empty() {
        return Err(CliError::usage("show requires at least one file id"));
    }
    if ids.len() > MAX_ITEMS_PER_CALL {
        return Err(CliError::payload_too_large(format!(
            "at most {MAX_ITEMS_PER_CALL} ids are accepted per call"
        )));
    }
    Ok(ShowArgs { ids, raw })
}

fn parse_resolve(args: &[String]) -> Result<ResolveArgs, CliError> {
    let mut query = None;
    for arg in args {
        if arg.starts_with("--") {
            return Err(CliError::usage(format!(
                "unknown option '{arg}' for resolve"
            )));
        }
        if query.is_some() {
            return Err(CliError::usage(
                "resolve accepts exactly one id or path/name",
            ));
        }
        query = Some(arg.clone());
    }
    let query = query.ok_or_else(|| CliError::usage("resolve requires an id or path/name"))?;
    Ok(ResolveArgs { query })
}

fn parse_stats(args: &[String]) -> Result<StatsArgs, CliError> {
    let mut limit = 20;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--limit" => {
                let raw = value_after(args, &mut index, "--limit")?;
                let parsed = raw.parse::<usize>().map_err(|_| {
                    CliError::usage(format!("--limit expects a positive integer, got '{raw}'"))
                })?;
                if parsed == 0 {
                    return Err(CliError::usage("--limit must be at least 1"));
                }
                limit = parsed.min(100);
            }
            other => {
                return Err(CliError::usage(format!(
                    "unknown argument '{other}' for stats"
                )));
            }
        }
        index += 1;
    }
    Ok(StatsArgs { limit })
}

fn parse_edge_value(raw: &str, flag: &str) -> Result<u32, CliError> {
    raw.parse::<u32>()
        .map_err(|_| CliError::usage(format!("{flag} expects a positive integer, got '{raw}'")))
}

fn take_value<'a>(args: &'a [String], index: &mut usize, flag: &str) -> Result<&'a str, CliError> {
    *index += 1;
    args.get(*index)
        .map(String::as_str)
        .ok_or_else(|| CliError::usage(format!("{flag} requires a value")))
}

fn parse_thumbnail(args: &[String]) -> Result<ThumbnailArgs, CliError> {
    let mut file_id = None;
    let mut out = None;
    let mut max_edge = DEFAULT_THUMBNAIL_EDGE;
    let mut include_nsfw = false;
    let mut index = 0;
    while index < args.len() {
        let arg = args[index].as_str();
        match arg {
            "--out" => out = Some(PathBuf::from(take_value(args, &mut index, "--out")?)),
            "--max-edge" => {
                max_edge =
                    parse_edge_value(take_value(args, &mut index, "--max-edge")?, "--max-edge")?
            }
            "--include-nsfw" => include_nsfw = true,
            other if other.starts_with("--out=") => {
                out = Some(PathBuf::from(&other["--out=".len()..]))
            }
            other if other.starts_with("--max-edge=") => {
                max_edge = parse_edge_value(&other["--max-edge=".len()..], "--max-edge")?
            }
            other if other.starts_with("--") => {
                return Err(CliError::usage(format!(
                    "unknown option '{other}' for thumbnail"
                )));
            }
            other => {
                if file_id.is_some() {
                    return Err(CliError::usage("thumbnail accepts exactly one file id"));
                }
                file_id = Some(parse_id(other, "thumbnail")?);
            }
        }
        index += 1;
    }
    let file_id = file_id.ok_or_else(|| CliError::usage("thumbnail requires a file id"))?;
    let out = out.ok_or_else(|| CliError::usage("thumbnail requires --out <path>"))?;
    if out.as_os_str().is_empty() {
        return Err(CliError::usage("--out requires a non-empty path"));
    }
    let max_edge = validate_thumbnail_edge(max_edge)?;
    Ok(ThumbnailArgs {
        file_id,
        out,
        max_edge,
        include_nsfw,
    })
}

fn parse_contact_sheet(args: &[String]) -> Result<ContactSheetArgs, CliError> {
    let mut ids = Vec::new();
    let mut out = None;
    let mut columns = DEFAULT_CONTACT_SHEET_COLUMNS;
    let mut max_edge = DEFAULT_CONTACT_SHEET_EDGE;
    let mut include_nsfw = false;
    let mut index = 0;
    while index < args.len() {
        let arg = args[index].as_str();
        match arg {
            "--out" => out = Some(PathBuf::from(take_value(args, &mut index, "--out")?)),
            "--columns" => {
                let raw = take_value(args, &mut index, "--columns")?;
                columns = raw.parse::<usize>().map_err(|_| {
                    CliError::usage(format!("--columns expects a positive integer, got '{raw}'"))
                })?;
                columns = validate_contact_sheet_columns(columns)?;
            }
            "--max-edge" => {
                max_edge =
                    parse_edge_value(take_value(args, &mut index, "--max-edge")?, "--max-edge")?
            }
            "--include-nsfw" => include_nsfw = true,
            other if other.starts_with("--out=") => {
                out = Some(PathBuf::from(&other["--out=".len()..]))
            }
            other if other.starts_with("--columns=") => {
                let raw = &other["--columns=".len()..];
                columns = raw.parse::<usize>().map_err(|_| {
                    CliError::usage(format!("--columns expects a positive integer, got '{raw}'"))
                })?;
                columns = validate_contact_sheet_columns(columns)?;
            }
            other if other.starts_with("--max-edge=") => {
                max_edge = parse_edge_value(&other["--max-edge=".len()..], "--max-edge")?
            }
            other if other.starts_with("--") => {
                return Err(CliError::usage(format!(
                    "unknown option '{other}' for contact-sheet"
                )));
            }
            other => {
                ids.push(parse_id(other, "contact-sheet")?);
                if ids.len() > MAX_CONTACT_SHEET_IMAGES {
                    return Err(CliError::payload_too_large(format!(
                        "contact sheets accept at most {MAX_CONTACT_SHEET_IMAGES} images per call"
                    )));
                }
            }
        }
        index += 1;
    }
    if ids.is_empty() {
        return Err(CliError::usage(
            "contact-sheet requires at least one file id",
        ));
    }
    let out = out.ok_or_else(|| CliError::usage("contact-sheet requires --out <path>"))?;
    if out.as_os_str().is_empty() {
        return Err(CliError::usage("--out requires a non-empty path"));
    }
    let max_edge = validate_contact_sheet_edge(max_edge)?;
    Ok(ContactSheetArgs {
        ids,
        out,
        columns,
        max_edge,
        include_nsfw,
    })
}

fn parse_libraries(args: &[String]) -> Result<Command, CliError> {
    let Some((sub, rest)) = args.split_first() else {
        return Ok(Command::LibrariesList);
    };
    match sub.as_str() {
        "list" => {
            expect_no_args("libraries list", rest)?;
            Ok(Command::LibrariesList)
        }
        "create" => match rest {
            [name, path] if !name.starts_with("--") && !path.starts_with("--") => {
                Ok(Command::LibrariesCreate(LibraryAddArgs {
                    name: name.clone(),
                    path: path.clone(),
                }))
            }
            _ => Err(CliError::usage(
                "usage: omera-cli libraries create <NAME> <DIRECTORY>",
            )),
        },
        "add" => match rest {
            [name, path] if !name.starts_with("--") && !path.starts_with("--") => {
                Ok(Command::LibrariesAdd(LibraryAddArgs {
                    name: name.clone(),
                    path: path.clone(),
                }))
            }
            _ => Err(CliError::usage(
                "usage: omera-cli libraries add <NAME> <PATH>",
            )),
        },
        "remove" => match rest {
            [selector] if !selector.starts_with("--") => Ok(Command::LibrariesRemove(
                LibrarySelectorArgs {
                    selector: selector.clone(),
                },
            )),
            _ => Err(CliError::usage(
                "usage: omera-cli libraries remove <NAME|ID>",
            )),
        },
        "switch" => match rest {
            [selector] if !selector.starts_with("--") => Ok(Command::LibrariesSwitch(
                LibrarySelectorArgs {
                    selector: selector.clone(),
                },
            )),
            _ => Err(CliError::usage(
                "usage: omera-cli libraries switch <NAME|ID>",
            )),
        },
        "export-manifest" => {
            let mut out = None;
            let mut overwrite = false;
            let mut index = 0;
            while index < rest.len() {
                let arg = rest[index].as_str();
                if arg == "--out" {
                    out = Some(value_after(rest, &mut index, "--out")?);
                } else if let Some(value) = arg.strip_prefix("--out=") {
                    out = Some(value.to_string());
                } else if arg == "--overwrite" {
                    overwrite = true;
                } else {
                    return Err(CliError::usage(format!(
                        "unknown option '{arg}' for libraries export-manifest"
                    )));
                }
                index += 1;
            }
            let out = out.ok_or_else(|| {
                CliError::usage("usage: omera-cli libraries export-manifest --out <FILE> [--overwrite]")
            })?;
            Ok(Command::LibrariesExportManifest(
                LibraryExportManifestArgs { out, overwrite },
            ))
        }
        "import-manifest" => {
            let mut path = None;
            let mut mappings = Vec::new();
            let mut dry_run = false;
            let mut adopt_library_id = false;
            let mut index = 0;
            while index < rest.len() {
                let arg = rest[index].as_str();
                if arg == "--map" {
                    let raw = value_after(rest, &mut index, "--map")?;
                    mappings.push(parse_root_mapping(&raw)?);
                } else if let Some(raw) = arg.strip_prefix("--map=") {
                    mappings.push(parse_root_mapping(raw)?);
                } else if arg == "--dry-run" {
                    dry_run = true;
                } else if arg == "--adopt-library-id" {
                    adopt_library_id = true;
                } else if arg.starts_with("--") {
                    return Err(CliError::usage(format!(
                        "unknown option '{arg}' for libraries import-manifest"
                    )));
                } else if path.is_none() {
                    path = Some(arg.to_string());
                } else {
                    return Err(CliError::usage(
                        "usage: omera-cli libraries import-manifest <FILE> [--map <ROOT_ID>=<PATH>]... [--dry-run] [--adopt-library-id]",
                    ));
                }
                index += 1;
            }
            let path = path.ok_or_else(|| {
                CliError::usage(
                    "usage: omera-cli libraries import-manifest <FILE> [--map <ROOT_ID>=<PATH>]... [--dry-run] [--adopt-library-id]",
                )
            })?;
            Ok(Command::LibrariesImportManifest(
                LibraryImportManifestArgs {
                    path,
                    mappings,
                    dry_run,
                    adopt_library_id,
                },
            ))
        }
        other => Err(CliError::usage(format!(
            "unknown libraries subcommand '{other}'; usage: omera-cli libraries [list | create <NAME> <DIRECTORY> | add <NAME> <PATH> | remove <NAME|ID> | switch <NAME|ID> | export-manifest --out <FILE> [--overwrite] | import-manifest <FILE> [--map <ROOT_ID>=<PATH>]... [--dry-run] [--adopt-library-id]]"
        ))),
    }
}

fn parse_root_mapping(raw: &str) -> Result<(String, String), CliError> {
    let (root_id, path) = raw
        .split_once('=')
        .ok_or_else(|| CliError::usage(format!("--map expects <ROOT_ID>=<PATH>, got '{raw}'")))?;
    if root_id.trim().is_empty() || path.trim().is_empty() {
        return Err(CliError::usage(format!(
            "--map expects <ROOT_ID>=<PATH>, got '{raw}'"
        )));
    }
    Ok((root_id.trim().to_string(), path.trim().to_string()))
}

fn parse_assets(args: &[String]) -> Result<Command, CliError> {
    let Some((sub, rest)) = args.split_first() else {
        return Err(CliError::usage(
            "usage: omera-cli assets <availability|fetch> <ID...>",
        ));
    };
    match sub.as_str() {
        "availability" => Ok(Command::AssetsAvailability(AssetsIdArgs {
            ids: parse_id_list(rest, "assets availability")?,
        })),
        "fetch" => Ok(Command::AssetsFetch(AssetsIdArgs {
            ids: parse_id_list(rest, "assets fetch")?,
        })),
        "hash" => parse_assets_hash(rest),
        other => Err(CliError::usage(format!(
            "unknown assets subcommand '{other}'; usage: omera-cli assets <availability|fetch|hash> <ID...>"
        ))),
    }
}

fn parse_assets_hash(args: &[String]) -> Result<Command, CliError> {
    let mut ids = Vec::new();
    let mut limit = None;
    let mut detach = false;
    let mut positional_only = false;
    let mut index = 0;
    while index < args.len() {
        let arg = args[index].as_str();
        if positional_only {
            ids.push(parse_id(arg, "assets hash")?);
        } else {
            match arg {
                "--" => positional_only = true,
                "--detach" => detach = true,
                "--limit" => {
                    let raw = take_value(args, &mut index, "--limit")?;
                    let parsed = raw.parse::<usize>().map_err(|_| {
                        CliError::usage(format!("--limit expects a positive integer, got '{raw}'"))
                    })?;
                    if parsed == 0 {
                        return Err(CliError::usage("--limit must be at least 1"));
                    }
                    limit = Some(parsed);
                }
                other if other.starts_with("--limit=") => {
                    let raw = &other["--limit=".len()..];
                    let parsed = raw.parse::<usize>().map_err(|_| {
                        CliError::usage(format!("--limit expects a positive integer, got '{raw}'"))
                    })?;
                    if parsed == 0 {
                        return Err(CliError::usage("--limit must be at least 1"));
                    }
                    limit = Some(parsed);
                }
                other if other.starts_with("--") => {
                    return Err(CliError::usage(format!(
                        "unknown option '{other}' for assets hash"
                    )))
                }
                other => ids.push(parse_id(other, "assets hash")?),
            }
        }
        if ids.len() > MAX_ITEMS_PER_CALL {
            return Err(CliError::payload_too_large(format!(
                "at most {MAX_ITEMS_PER_CALL} items are accepted per call"
            )));
        }
        index += 1;
    }
    Ok(Command::AssetsHash(AssetsHashArgs { ids, limit, detach }))
}

fn parse_find_duplicates(args: &[String]) -> Result<FindDuplicatesArgs, CliError> {
    let mut include_nsfw = false;
    let mut limit = DEFAULT_LIMIT;
    let mut index = 0;
    while index < args.len() {
        let arg = args[index].as_str();
        match arg {
            "--include-nsfw" => include_nsfw = true,
            "--limit" => {
                let raw = take_value(args, &mut index, "--limit")?;
                let parsed = raw.parse::<usize>().map_err(|_| {
                    CliError::usage(format!("--limit expects a positive integer, got '{raw}'"))
                })?;
                if parsed == 0 || parsed > MAX_LIMIT {
                    return Err(CliError::payload_too_large(format!(
                        "--limit must be between 1 and {MAX_LIMIT}"
                    )));
                }
                limit = parsed;
            }
            other if other.starts_with("--limit=") => {
                let raw = &other["--limit=".len()..];
                let parsed = raw.parse::<usize>().map_err(|_| {
                    CliError::usage(format!("--limit expects a positive integer, got '{raw}'"))
                })?;
                if parsed == 0 || parsed > MAX_LIMIT {
                    return Err(CliError::payload_too_large(format!(
                        "--limit must be between 1 and {MAX_LIMIT}"
                    )));
                }
                limit = parsed;
            }
            other => {
                return Err(CliError::usage(format!(
                    "unknown argument '{other}' for find-duplicates"
                )))
            }
        }
        index += 1;
    }
    Ok(FindDuplicatesArgs {
        include_nsfw,
        limit,
    })
}

fn parse_related(args: &[String]) -> Result<RelatedArgs, CliError> {
    let mut file_id = None;
    let mut include_nsfw = false;
    for arg in args {
        match arg.as_str() {
            "--include-nsfw" => include_nsfw = true,
            other if other.starts_with("--") => {
                return Err(CliError::usage(format!(
                    "unknown option '{other}' for related"
                )))
            }
            other => {
                if file_id.is_some() {
                    return Err(CliError::usage(
                        "usage: omera-cli related <ID> [--include-nsfw]",
                    ));
                }
                file_id = Some(parse_id(other, "related")?);
            }
        }
    }
    let file_id =
        file_id.ok_or_else(|| CliError::usage("usage: omera-cli related <ID> [--include-nsfw]"))?;
    Ok(RelatedArgs {
        file_id,
        include_nsfw,
    })
}

fn parse_relation_kind(value: &str, _command: &str) -> Result<RelationKind, CliError> {
    RelationKind::parse(value).ok_or_else(|| {
        CliError::usage(format!(
            "unknown relation kind '{value}'; valid kinds: {}",
            RelationKind::list()
        ))
    })
}

fn parse_relations(args: &[String]) -> Result<Command, CliError> {
    let Some((sub, rest)) = args.split_first() else {
        return Ok(Command::RelationsList(RelationsListArgs { file_id: None }));
    };
    match sub.as_str() {
        "add" => {
            let mut positionals = Vec::new();
            let mut kind = None;
            let mut note = None;
            let mut index = 0;
            while index < rest.len() {
                let arg = rest[index].as_str();
                if arg == "--kind" {
                    kind = Some(parse_relation_kind(
                        take_value(rest, &mut index, "--kind")?,
                        "relations add",
                    )?);
                } else if let Some(value) = arg.strip_prefix("--kind=") {
                    kind = Some(parse_relation_kind(value, "relations add")?);
                } else if arg == "--note" {
                    note = Some(take_value(rest, &mut index, "--note")?.to_string());
                } else if let Some(value) = arg.strip_prefix("--note=") {
                    note = Some(value.to_string());
                } else if arg.starts_with("--") {
                    return Err(CliError::usage(format!(
                        "unknown option '{arg}' for relations add"
                    )));
                } else {
                    positionals.push(parse_id(arg, "relations add")?);
                }
                index += 1;
            }
            let [from_id, to_id] = positionals.as_slice() else {
                return Err(CliError::usage(
                    "usage: omera-cli relations add <FROM-ID> <TO-ID> --kind <kind> [--note <text>]",
                ));
            };
            let kind = kind.ok_or_else(|| {
                CliError::usage("relations add requires --kind <kind>")
            })?;
            Ok(Command::RelationsAdd(RelationAddArgs {
                from_id: *from_id,
                to_id: *to_id,
                kind,
                note,
            }))
        }
        "remove" => {
            let mut positionals = Vec::new();
            let mut kind = None;
            let mut index = 0;
            while index < rest.len() {
                let arg = rest[index].as_str();
                if arg == "--kind" {
                    kind = Some(parse_relation_kind(
                        take_value(rest, &mut index, "--kind")?,
                        "relations remove",
                    )?);
                } else if let Some(value) = arg.strip_prefix("--kind=") {
                    kind = Some(parse_relation_kind(value, "relations remove")?);
                } else if arg.starts_with("--") {
                    return Err(CliError::usage(format!(
                        "unknown option '{arg}' for relations remove"
                    )));
                } else {
                    positionals.push(parse_id(arg, "relations remove")?);
                }
                index += 1;
            }
            match positionals.as_slice() {
                [relation_id] if kind.is_none() => Ok(Command::RelationsRemove(
                    RelationRemoveArgs {
                        relation_id: Some(*relation_id),
                        from_id: None,
                        to_id: None,
                        kind: None,
                    },
                )),
                [from_id, to_id] => {
                    let kind = kind.ok_or_else(|| {
                        CliError::usage(
                            "relations remove <FROM-ID> <TO-ID> requires --kind <kind>",
                        )
                    })?;
                    Ok(Command::RelationsRemove(RelationRemoveArgs {
                        relation_id: None,
                        from_id: Some(*from_id),
                        to_id: Some(*to_id),
                        kind: Some(kind),
                    }))
                }
                _ => Err(CliError::usage(
                    "usage: omera-cli relations remove <RELATION-ID> | relations remove <FROM-ID> <TO-ID> --kind <kind>",
                )),
            }
        }
        "list" => {
            let mut file_id = None;
            let mut index = 0;
            while index < rest.len() {
                let arg = rest[index].as_str();
                if arg == "--file" {
                    file_id = Some(parse_id(take_value(rest, &mut index, "--file")?, "--file")?);
                } else if let Some(value) = arg.strip_prefix("--file=") {
                    file_id = Some(parse_id(value, "--file")?);
                } else {
                    return Err(CliError::usage(format!(
                        "unknown argument '{arg}' for relations list"
                    )));
                }
                index += 1;
            }
            Ok(Command::RelationsList(RelationsListArgs { file_id }))
        }
        other => Err(CliError::usage(format!(
            "unknown relations subcommand '{other}'; usage: omera-cli relations [add <FROM> <TO> --kind <kind> [--note <text>] | remove <RELATION-ID> | remove <FROM> <TO> --kind <kind> | list [--file <ID>]]"
        ))),
    }
}

fn parse_compare(args: &[String]) -> Result<CompareArgs, CliError> {
    let mut ids = Vec::new();
    let mut include_raw = false;
    for arg in args {
        match arg.as_str() {
            "--include-raw" => include_raw = true,
            other if other.starts_with("--") => {
                return Err(CliError::usage(format!(
                    "unknown option '{other}' for compare"
                )))
            }
            other => ids.push(parse_id(other, "compare")?),
        }
    }
    if ids.len() < 2 || ids.len() > 10 {
        return Err(CliError::usage(
            "usage: omera-cli compare <ID...> [--include-raw] (2 to 10 file ids)",
        ));
    }
    Ok(CompareArgs { ids, include_raw })
}

fn parse_taxonomy_dimension(value: &str) -> Result<TaxonomyDimension, CliError> {
    TaxonomyDimension::parse(value).ok_or_else(|| {
        CliError::usage(format!(
            "unknown taxonomy dimension '{value}'; valid dimensions: {}",
            TaxonomyDimension::list()
        ))
    })
}

fn parse_taxonomy(args: &[String]) -> Result<Command, CliError> {
    let Some((sub, rest)) = args.split_first() else {
        return Err(CliError::usage(
            "usage: omera-cli taxonomy <list|values|set|clear> ...",
        ));
    };
    match sub.as_str() {
        "list" => match rest {
            [id] if !id.starts_with("--") => Ok(Command::TaxonomyList(TaxonomyListArgs {
                file_id: parse_id(id, "taxonomy list")?,
            })),
            _ => Err(CliError::usage("usage: omera-cli taxonomy list <ID>")),
        },
        "values" => {
            let mut dimension = None;
            let mut index = 0;
            while index < rest.len() {
                let arg = rest[index].as_str();
                if arg == "--dimension" {
                    dimension = Some(parse_taxonomy_dimension(take_value(
                        rest,
                        &mut index,
                        "--dimension",
                    )?)?);
                } else if let Some(value) = arg.strip_prefix("--dimension=") {
                    dimension = Some(parse_taxonomy_dimension(value)?);
                } else {
                    return Err(CliError::usage(format!(
                        "unknown argument '{arg}' for taxonomy values"
                    )));
                }
                index += 1;
            }
            Ok(Command::TaxonomyValues(TaxonomyValuesArgs { dimension }))
        }
        "set" => {
            let mut ids = Vec::new();
            let mut character = None;
            let mut costume = None;
            let mut expression = None;
            let mut action = None;
            let mut style = None;
            let mut index = 0;
            while index < rest.len() {
                let arg = rest[index].as_str();
                let mut set_flag = |target: &mut Option<String>, flag: &str| -> Result<(), CliError> {
                    *target = Some(take_value(rest, &mut index, flag)?.to_string());
                    Ok(())
                };
                if arg == "--character" {
                    set_flag(&mut character, "--character")?;
                } else if let Some(value) = arg.strip_prefix("--character=") {
                    character = Some(value.to_string());
                } else if arg == "--costume" {
                    set_flag(&mut costume, "--costume")?;
                } else if let Some(value) = arg.strip_prefix("--costume=") {
                    costume = Some(value.to_string());
                } else if arg == "--expression" {
                    set_flag(&mut expression, "--expression")?;
                } else if let Some(value) = arg.strip_prefix("--expression=") {
                    expression = Some(value.to_string());
                } else if arg == "--action" {
                    set_flag(&mut action, "--action")?;
                } else if let Some(value) = arg.strip_prefix("--action=") {
                    action = Some(value.to_string());
                } else if arg == "--style" {
                    set_flag(&mut style, "--style")?;
                } else if let Some(value) = arg.strip_prefix("--style=") {
                    style = Some(value.to_string());
                } else if arg.starts_with("--") {
                    return Err(CliError::usage(format!(
                        "unknown option '{arg}' for taxonomy set"
                    )));
                } else {
                    ids.push(parse_id(arg, "taxonomy set")?);
                    if ids.len() > MAX_ITEMS_PER_CALL {
                        return Err(CliError::payload_too_large(format!(
                            "at most {MAX_ITEMS_PER_CALL} items are accepted per call"
                        )));
                    }
                }
                index += 1;
            }
            if ids.is_empty() {
                return Err(CliError::usage(
                    "taxonomy set requires at least one file id",
                ));
            }
            if character.is_none()
                && costume.is_none()
                && expression.is_none()
                && action.is_none()
                && style.is_none()
            {
                return Err(CliError::usage(
                    "taxonomy set requires at least one of --character, --costume, --expression, --action or --style",
                ));
            }
            Ok(Command::TaxonomySet(TaxonomySetArgs {
                ids,
                character,
                costume,
                expression,
                action,
                style,
            }))
        }
        "clear" => {
            let mut ids = Vec::new();
            let mut dimension = None;
            let mut index = 0;
            while index < rest.len() {
                let arg = rest[index].as_str();
                if arg == "--dimension" {
                    dimension = Some(parse_taxonomy_dimension(take_value(
                        rest,
                        &mut index,
                        "--dimension",
                    )?)?);
                } else if let Some(value) = arg.strip_prefix("--dimension=") {
                    dimension = Some(parse_taxonomy_dimension(value)?);
                } else if arg.starts_with("--") {
                    return Err(CliError::usage(format!(
                        "unknown option '{arg}' for taxonomy clear"
                    )));
                } else {
                    ids.push(parse_id(arg, "taxonomy clear")?);
                    if ids.len() > MAX_ITEMS_PER_CALL {
                        return Err(CliError::payload_too_large(format!(
                            "at most {MAX_ITEMS_PER_CALL} items are accepted per call"
                        )));
                    }
                }
                index += 1;
            }
            if ids.is_empty() {
                return Err(CliError::usage(
                    "taxonomy clear requires at least one file id",
                ));
            }
            Ok(Command::TaxonomyClear(TaxonomyClearArgs { ids, dimension }))
        }
        other => Err(CliError::usage(format!(
            "unknown taxonomy subcommand '{other}'; usage: omera-cli taxonomy <list <ID> | values [--dimension <dim>] | set <ID...> [--character <v>] [--costume <v>] [--expression <v>] [--action <v>] [--style <v>] | clear <ID...> [--dimension <dim>]>"
        ))),
    }
}

fn parse_projects(args: &[String]) -> Result<Command, CliError> {
    match args.first().map(String::as_str) {
        None | Some("list") => {
            if args.len() > 1 {
                return Err(CliError::usage("usage: omera-cli projects [list]"));
            }
            Ok(Command::ProjectsList)
        }
        Some("show") => match &args[1..] {
            [selector] if !selector.starts_with("--") => Ok(Command::ProjectShow(ProjectShowArgs {
                selector: selector.clone(),
            })),
            _ => Err(CliError::usage(
                "usage: omera-cli projects show <PROJECT-ID|ASSET-ID|MANIFEST-PATH>",
            )),
        },
        Some(other) => Err(CliError::usage(format!(
            "unknown projects subcommand '{other}'; usage: omera-cli projects [list | show <PROJECT-ID|ASSET-ID|MANIFEST-PATH>]"
        ))),
    }
}

fn parse_metadata(args: &[String]) -> Result<Command, CliError> {
    let Some((sub, rest)) = args.split_first() else {
        return Err(CliError::usage(
            "usage: omera-cli metadata import <FILE|-> [--overwrite] [--dry-run]",
        ));
    };
    if sub != "import" {
        return Err(CliError::usage(format!(
            "unknown metadata subcommand '{sub}'; usage: omera-cli metadata import <FILE|-> [--overwrite] [--dry-run]"
        )));
    }
    let mut path = None;
    let mut overwrite = false;
    let mut dry_run = false;
    for arg in rest {
        match arg.as_str() {
            "--overwrite" => overwrite = true,
            "--dry-run" => dry_run = true,
            other if other.starts_with("--") => {
                return Err(CliError::usage(format!(
                    "unknown option '{other}' for metadata import"
                )))
            }
            other => {
                if path.is_some() {
                    return Err(CliError::usage(
                        "usage: omera-cli metadata import <FILE|-> [--overwrite] [--dry-run]",
                    ));
                }
                path = Some(other.to_string());
            }
        }
    }
    let path = path.ok_or_else(|| {
        CliError::usage("usage: omera-cli metadata import <FILE|-> [--overwrite] [--dry-run]")
    })?;
    Ok(Command::MetadataImport(MetadataImportArgs {
        path,
        overwrite,
        dry_run,
    }))
}

fn parse_versions(args: &[String]) -> Result<Command, CliError> {
    let Some((sub, rest)) = args.split_first() else {
        return Err(CliError::usage(
            "usage: omera-cli versions <list|add|final|unmark|remove> ...",
        ));
    };
    match sub.as_str() {
        "list" => {
            let mut file_id = None;
            let mut include_nsfw = false;
            for arg in rest {
                match arg.as_str() {
                    "--include-nsfw" => include_nsfw = true,
                    other if other.starts_with("--") => {
                        return Err(CliError::usage(format!(
                            "unknown option '{other}' for versions list"
                        )))
                    }
                    other => {
                        if file_id.is_some() {
                            return Err(CliError::usage(
                                "usage: omera-cli versions list <ID> [--include-nsfw]",
                            ));
                        }
                        file_id = Some(parse_id(other, "versions list")?);
                    }
                }
            }
            let file_id = file_id.ok_or_else(|| {
                CliError::usage("usage: omera-cli versions list <ID> [--include-nsfw]")
            })?;
            Ok(Command::VersionsList(VersionsListArgs {
                file_id,
                include_nsfw,
            }))
        }
        "add" => {
            let mut positionals = Vec::new();
            let mut label = None;
            let mut index = 0;
            while index < rest.len() {
                let arg = rest[index].as_str();
                if arg == "--label" {
                    label = Some(take_value(rest, &mut index, "--label")?.to_string());
                } else if let Some(value) = arg.strip_prefix("--label=") {
                    label = Some(value.to_string());
                } else if arg.starts_with("--") {
                    return Err(CliError::usage(format!(
                        "unknown option '{arg}' for versions add"
                    )));
                } else {
                    positionals.push(parse_id(arg, "versions add")?);
                }
                index += 1;
            }
            let [anchor_id, file_id] = positionals.as_slice() else {
                return Err(CliError::usage(
                    "usage: omera-cli versions add <ANCHOR-ID> <ID> [--label <text>]",
                ));
            };
            Ok(Command::VersionsAdd(VersionAddArgs {
                anchor_id: *anchor_id,
                file_id: *file_id,
                label,
            }))
        }
        "final" | "unmark" | "remove" => {
            let [token] = rest else {
                return Err(CliError::usage(format!(
                    "usage: omera-cli versions {sub} <ID>"
                )));
            };
            if token.starts_with("--") {
                return Err(CliError::usage(format!(
                    "unknown option '{token}' for versions {sub}"
                )));
            }
            let file_id = parse_id(token, sub)?;
            let target = VersionTargetArgs { file_id };
            Ok(match sub.as_str() {
                "final" => Command::VersionsFinal(target),
                "unmark" => Command::VersionsUnmark(target),
                _ => Command::VersionsRemove(target),
            })
        }
        "compare" => {
            if rest.is_empty() {
                return Err(CliError::usage(
                    "usage: omera-cli versions compare <ID> [--include-raw] | <ID...>",
                ));
            }
            let ids: Vec<i64> = rest
                .iter()
                .filter(|arg| !arg.starts_with("--"))
                .map(|arg| parse_id(arg, "versions compare"))
                .collect::<Result<_, _>>()?;
            let include_raw = rest.iter().any(|arg| arg == "--include-raw");
            let unknown: Vec<&String> = rest
                .iter()
                .filter(|arg| arg.starts_with("--") && arg.as_str() != "--include-raw")
                .collect();
            if !unknown.is_empty() {
                return Err(CliError::usage(format!(
                    "unknown option '{}' for versions compare",
                    unknown[0]
                )));
            }
            if ids.is_empty() || ids.len() > 10 {
                return Err(CliError::usage(
                    "usage: omera-cli versions compare <ID> [--include-raw] | <ID...>",
                ));
            }
            // One id compares with the group's final/other member; multiple
            // ids compare explicitly. Both use the shared comparison engine.
            Ok(Command::VersionsCompare(CompareArgs { ids, include_raw }))
        }
        other => Err(CliError::usage(format!(
            "unknown versions subcommand '{other}'; usage: omera-cli versions <list|add|final|unmark|remove|compare> ..."
        ))),
    }
}

fn parse_mcp(args: &[String]) -> Result<McpArgs, CliError> {
    let mut allow_values = Vec::new();
    let mut allowed_libraries = Vec::new();
    let mut index = 0;
    while index < args.len() {
        let arg = args[index].as_str();
        if arg == "--allow" {
            allow_values.push(value_after(args, &mut index, "--allow")?);
        } else if let Some(value) = arg.strip_prefix("--allow=") {
            allow_values.push(value.to_string());
        } else if arg == "--allow-libraries" {
            let value = value_after(args, &mut index, "--allow-libraries")?;
            push_library_selectors(&value, &mut allowed_libraries)?;
        } else if let Some(value) = arg.strip_prefix("--allow-libraries=") {
            push_library_selectors(value, &mut allowed_libraries)?;
        } else {
            return Err(CliError::usage(format!(
                "unknown argument '{arg}' for mcp; only --allow and --allow-libraries are supported"
            )));
        }
        index += 1;
    }
    let requested_permissions = parse_allow_values(&allow_values)?;
    Ok(McpArgs {
        requested_permissions,
        allowed_libraries,
    })
}

fn push_library_selectors(value: &str, target: &mut Vec<String>) -> Result<(), CliError> {
    for part in value.split(',') {
        let trimmed = part.trim();
        if trimmed.is_empty() {
            return Err(CliError::usage(
                "--allow-libraries expects comma-separated library names or ids",
            ));
        }
        if !target.iter().any(|existing| existing == trimmed) {
            target.push(trimmed.to_string());
        }
    }
    Ok(())
}

fn parse_id_list(values: &[String], command: &str) -> Result<Vec<i64>, CliError> {
    let mut ids = Vec::with_capacity(values.len());
    for value in values {
        if value.starts_with("--") {
            return Err(CliError::usage(format!(
                "unknown option '{value}' for {command}"
            )));
        }
        ids.push(parse_id(value, command)?);
        if ids.len() > MAX_ITEMS_PER_CALL {
            return Err(CliError::payload_too_large(format!(
                "at most {MAX_ITEMS_PER_CALL} items are accepted per call"
            )));
        }
    }
    Ok(ids)
}

/// Join positional words (names/descriptions may be passed unquoted).
fn parse_words(values: &[String], command: &str) -> Result<String, CliError> {
    let mut words = Vec::new();
    for value in values {
        if value.starts_with("--") {
            return Err(CliError::usage(format!(
                "unknown option '{value}' for {command}"
            )));
        }
        words.push(value.as_str());
    }
    let joined = words.join(" ").trim().to_string();
    if joined.is_empty() {
        return Err(CliError::usage(format!("{command} requires a name")));
    }
    Ok(joined)
}

fn parse_tag_create(args: &[String]) -> Result<TagCreateArgs, CliError> {
    let mut words = Vec::new();
    let mut color = None;
    let mut index = 0;
    while index < args.len() {
        let arg = args[index].as_str();
        match arg {
            "--color" => color = Some(take_value(args, &mut index, "--color")?.to_string()),
            other if other.starts_with("--color=") => {
                color = Some(other["--color=".len()..].to_string())
            }
            other if other.starts_with("--") => {
                return Err(CliError::usage(format!(
                    "unknown option '{other}' for tags create"
                )))
            }
            other => words.push(other.to_string()),
        }
        index += 1;
    }
    let name = parse_words(&words, "tags create")?;
    Ok(TagCreateArgs { name, color })
}

fn parse_tag_delete(args: &[String]) -> Result<TagDeleteArgs, CliError> {
    match args {
        [target] if !target.starts_with("--") => Ok(TagDeleteArgs {
            target: target.clone(),
        }),
        _ => Err(CliError::usage(
            "usage: omera-cli tags delete <tag-id|name>",
        )),
    }
}

fn parse_tag_files(args: &[String], command: &str) -> Result<TagFilesArgs, CliError> {
    let Some((tag, rest)) = args.split_first() else {
        return Err(CliError::usage(format!(
            "usage: omera-cli {command} <tag-name-or-id> <file-ids...>"
        )));
    };
    if tag.starts_with("--") {
        return Err(CliError::usage(format!(
            "unknown option '{tag}' for {command}"
        )));
    }
    if tag.trim().is_empty() {
        return Err(CliError::usage(format!(
            "{command} requires a tag name or id"
        )));
    }
    let ids = parse_id_list(rest, command)?;
    if ids.is_empty() {
        return Err(CliError::usage(format!(
            "{command} requires at least one file id"
        )));
    }
    Ok(TagFilesArgs {
        tag: tag.clone(),
        ids,
    })
}

fn parse_album_create(args: &[String]) -> Result<AlbumCreateArgs, CliError> {
    let mut words = Vec::new();
    let mut description = None;
    let mut index = 0;
    while index < args.len() {
        let arg = args[index].as_str();
        match arg {
            "--description" => {
                description = Some(take_value(args, &mut index, "--description")?.to_string())
            }
            other if other.starts_with("--description=") => {
                description = Some(other["--description=".len()..].to_string())
            }
            other if other.starts_with("--") => {
                return Err(CliError::usage(format!(
                    "unknown option '{other}' for albums create"
                )))
            }
            other => words.push(other.to_string()),
        }
        index += 1;
    }
    let name = parse_words(&words, "albums create")?;
    Ok(AlbumCreateArgs { name, description })
}

fn parse_album_rename(args: &[String]) -> Result<AlbumRenameArgs, CliError> {
    let Some((id, rest)) = args.split_first() else {
        return Err(CliError::usage(
            "usage: omera-cli albums rename <id> <name>",
        ));
    };
    let id = parse_id(id, "albums rename")?;
    let name = parse_words(rest, "albums rename")?;
    Ok(AlbumRenameArgs { id, name })
}

fn parse_album_delete(args: &[String]) -> Result<AlbumDeleteArgs, CliError> {
    match args {
        [id] if !id.starts_with("--") => Ok(AlbumDeleteArgs {
            id: parse_id(id, "albums delete")?,
        }),
        _ => Err(CliError::usage("usage: omera-cli albums delete <id>")),
    }
}

fn parse_album_files(args: &[String], command: &str) -> Result<AlbumFilesArgs, CliError> {
    let Some((album_id, rest)) = args.split_first() else {
        return Err(CliError::usage(format!(
            "usage: omera-cli {command} <album-id> <file-ids...>"
        )));
    };
    let album_id = parse_id(album_id, command)?;
    let ids = parse_id_list(rest, command)?;
    if ids.is_empty() {
        return Err(CliError::usage(format!(
            "{command} requires at least one file id"
        )));
    }
    Ok(AlbumFilesArgs { album_id, ids })
}

fn parse_rate(args: &[String]) -> Result<RateArgs, CliError> {
    if args.len() < 2 {
        return Err(CliError::usage(
            "usage: omera-cli rate <file-ids...> <1-10|0>",
        ));
    }
    let (rating_token, id_tokens) = args.split_last().expect("checked length");
    let rating = rating_token.parse::<i64>().map_err(|_| {
        CliError::usage(format!(
            "rate expects a numeric rating (1-10, or 0 to clear), got '{rating_token}'"
        ))
    })?;
    if !(0..=10).contains(&rating) {
        return Err(CliError::domain(
            "invalid_rating",
            format!("rating must be 1-10, or 0 to clear, got {rating}"),
        ));
    }
    let ids = parse_id_list(id_tokens, "rate")?;
    if ids.is_empty() {
        return Err(CliError::usage("rate requires at least one file id"));
    }
    Ok(RateArgs {
        ids,
        rating: rating as u8,
    })
}

fn parse_flag(args: &[String], command: &str) -> Result<FlagArgs, CliError> {
    if args.len() < 2 {
        return Err(CliError::usage(format!(
            "usage: omera-cli {command} <file-ids...> <on|off>"
        )));
    }
    let (mode, id_tokens) = args.split_last().expect("checked length");
    let on = match mode.to_ascii_lowercase().as_str() {
        "on" | "true" | "yes" | "1" => true,
        "off" | "false" | "no" | "0" => false,
        _ => {
            return Err(CliError::usage(format!(
                "{command} expects 'on' or 'off', got '{mode}'"
            )))
        }
    };
    let ids = parse_id_list(id_tokens, command)?;
    if ids.is_empty() {
        return Err(CliError::usage(format!(
            "{command} requires at least one file id"
        )));
    }
    Ok(FlagArgs { ids, on })
}

fn parse_folders(args: &[String]) -> Result<Command, CliError> {
    match args.first().map(String::as_str) {
        None => Ok(Command::Folders),
        Some("add") => Ok(Command::FoldersAdd(parse_folder_add(&args[1..])?)),
        Some("remap") => Ok(Command::FoldersRemap(parse_folder_remap(&args[1..])?)),
        Some(other) => Err(CliError::usage(format!(
            "unknown folders subcommand '{other}'; usage: omera-cli folders [add <path> ... | remap <ROOT_ID> <NEW_PATH>]"
        ))),
    }
}

fn parse_folder_remap(args: &[String]) -> Result<FoldersRemapArgs, CliError> {
    match args {
        [root_id, new_path] if !root_id.starts_with("--") && !new_path.starts_with("--") => {
            Ok(FoldersRemapArgs {
                root_id: root_id.clone(),
                new_path: new_path.clone(),
            })
        }
        _ => Err(CliError::usage(
            "usage: omera-cli folders remap <ROOT_ID> <NEW_PATH>",
        )),
    }
}

fn parse_folder_mode(value: &str) -> Result<String, CliError> {
    let mode = value.trim().to_ascii_lowercase();
    match mode.as_str() {
        "link" | "managed" | "pipeline" => Ok(mode),
        _ => Err(CliError::usage(format!(
            "--mode expects link, managed or pipeline, got '{value}'"
        ))),
    }
}

fn parse_ingest_action(value: &str) -> Result<String, CliError> {
    let action = value.trim().to_ascii_lowercase();
    match action.as_str() {
        "copy" | "move" => Ok(action),
        _ => Err(CliError::usage(format!(
            "--ingest-action expects copy or move, got '{value}'"
        ))),
    }
}

fn parse_on_off(value: &str, flag: &str) -> Result<bool, CliError> {
    match value.trim().to_ascii_lowercase().as_str() {
        "on" | "true" | "yes" | "1" => Ok(true),
        "off" | "false" | "no" | "0" => Ok(false),
        _ => Err(CliError::usage(format!(
            "{flag} expects on or off, got '{value}'"
        ))),
    }
}

fn parse_folder_add(args: &[String]) -> Result<AddFolderArgs, CliError> {
    let mut path = None;
    let mut mode = "link".to_string();
    let mut source = None;
    let mut ingest_action = None;
    let mut grace_period_hours = None;
    let mut auto_harvest = true;

    let mut index = 0;
    while index < args.len() {
        let arg = args[index].as_str();
        match arg {
            "--mode" => mode = parse_folder_mode(take_value(args, &mut index, "--mode")?)?,
            "--source" => source = Some(take_value(args, &mut index, "--source")?.to_string()),
            "--ingest-action" => {
                ingest_action = Some(parse_ingest_action(take_value(
                    args,
                    &mut index,
                    "--ingest-action",
                )?)?)
            }
            "--grace-hours" => {
                let raw = take_value(args, &mut index, "--grace-hours")?;
                let parsed = raw.parse::<i32>().map_err(|_| {
                    CliError::usage(format!(
                        "--grace-hours expects a non-negative integer, got '{raw}'"
                    ))
                })?;
                if parsed < 0 {
                    return Err(CliError::usage("--grace-hours must not be negative"));
                }
                grace_period_hours = Some(parsed);
            }
            "--auto-harvest" => {
                auto_harvest = parse_on_off(
                    take_value(args, &mut index, "--auto-harvest")?,
                    "--auto-harvest",
                )?
            }
            "--no-auto-harvest" => auto_harvest = false,
            other if other.starts_with("--mode=") => mode = parse_folder_mode(&other[7..])?,
            other if other.starts_with("--source=") => {
                source = Some(other["--source=".len()..].to_string())
            }
            other if other.starts_with("--ingest-action=") => {
                ingest_action = Some(parse_ingest_action(&other["--ingest-action=".len()..])?)
            }
            other if other.starts_with("--grace-hours=") => {
                let raw = &other["--grace-hours=".len()..];
                let parsed = raw.parse::<i32>().map_err(|_| {
                    CliError::usage(format!(
                        "--grace-hours expects a non-negative integer, got '{raw}'"
                    ))
                })?;
                if parsed < 0 {
                    return Err(CliError::usage("--grace-hours must not be negative"));
                }
                grace_period_hours = Some(parsed);
            }
            other if other.starts_with("--auto-harvest=") => {
                auto_harvest = parse_on_off(&other["--auto-harvest=".len()..], "--auto-harvest")?
            }
            other if other.starts_with("--") => {
                return Err(CliError::usage(format!(
                    "unknown option '{other}' for folders add"
                )))
            }
            other => {
                if path.is_some() {
                    return Err(CliError::usage("folders add accepts exactly one path"));
                }
                path = Some(other.to_string());
            }
        }
        index += 1;
    }

    let path = path.ok_or_else(|| {
        CliError::usage(
            "usage: omera-cli folders add <path> [--mode link|managed|pipeline] [--source <path>] [--ingest-action copy|move] [--grace-hours N] [--auto-harvest on|off]",
        )
    })?;
    if path.trim().is_empty() {
        return Err(CliError::usage("folders add requires a non-empty path"));
    }
    Ok(AddFolderArgs {
        path,
        mode,
        source,
        ingest_action,
        grace_period_hours,
        auto_harvest,
    })
}

fn parse_scan(args: &[String]) -> Result<ScanArgs, CliError> {
    let mut folder_id = None;
    let mut wait = false;
    let mut detach = false;
    let mut index = 0;
    while index < args.len() {
        let arg = args[index].as_str();
        match arg {
            "--folder" => folder_id = Some(parse_id(take_value(args, &mut index, arg)?, arg)?),
            other if other.starts_with("--folder=") => {
                folder_id = Some(parse_id(&other["--folder=".len()..], "--folder")?)
            }
            "--wait" => wait = true,
            "--detach" => detach = true,
            other if other.starts_with("--") => {
                return Err(CliError::usage(format!(
                    "unknown option '{other}' for scan"
                )))
            }
            other => {
                return Err(CliError::usage(format!(
                    "scan accepts no positional arguments, got '{other}'"
                )))
            }
        }
        index += 1;
    }
    if wait && detach {
        return Err(CliError::usage("--wait and --detach cannot be combined"));
    }
    Ok(ScanArgs {
        folder_id,
        wait,
        detach,
    })
}

fn parse_plan_arguments(
    dry_run: bool,
    plan_id: Option<String>,
    command: &str,
) -> Result<Option<String>, CliError> {
    let plan_id = match plan_id {
        Some(id) if id.trim().is_empty() => {
            return Err(CliError::usage(format!(
                "{command}: --plan requires a non-empty plan id"
            )))
        }
        Some(id) => Some(id),
        None => None,
    };
    if dry_run && plan_id.is_some() {
        return Err(CliError::usage(format!(
            "{command}: --dry-run and --plan cannot be combined"
        )));
    }
    Ok(plan_id)
}

fn parse_transform_spec(raw: &str) -> Result<TransformSpec, CliError> {
    serde_json::from_str::<TransformSpec>(raw).map_err(|error| {
        CliError::usage(format!(
            "--transform-spec expects a JSON TransformSpec object: {error}"
        ))
    })
}

fn parse_import(args: &[String]) -> Result<ImportArgs, CliError> {
    let mut paths = Vec::new();
    let mut folder_id = None;
    let mut copy = false;
    let mut move_files = false;
    let mut transform_spec = None;
    let mut dry_run = false;
    let mut plan_id = None;
    let mut positional_only = false;

    let mut index = 0;
    while index < args.len() {
        let arg = args[index].as_str();
        if positional_only {
            paths.push(arg.to_string());
        } else {
            match arg {
                "--" => positional_only = true,
                "--folder" => folder_id = Some(parse_id(take_value(args, &mut index, arg)?, arg)?),
                "--copy" => copy = true,
                "--move" => move_files = true,
                "--transform-spec" => {
                    transform_spec = Some(parse_transform_spec(take_value(
                        args,
                        &mut index,
                        "--transform-spec",
                    )?)?)
                }
                "--dry-run" => dry_run = true,
                "--plan" => plan_id = Some(take_value(args, &mut index, "--plan")?.to_string()),
                other if other.starts_with("--folder=") => {
                    folder_id = Some(parse_id(&other["--folder=".len()..], "--folder")?)
                }
                other if other.starts_with("--transform-spec=") => {
                    transform_spec =
                        Some(parse_transform_spec(&other["--transform-spec=".len()..])?)
                }
                other if other.starts_with("--plan=") => {
                    plan_id = Some(other["--plan=".len()..].to_string())
                }
                other if other.starts_with("--") => {
                    return Err(CliError::usage(format!(
                        "unknown option '{other}' for import"
                    )))
                }
                other => paths.push(other.to_string()),
            }
        }
        index += 1;
    }

    if copy && move_files {
        return Err(CliError::usage("--copy and --move cannot be combined"));
    }
    if paths.is_empty() {
        return Err(CliError::usage(
            "usage: omera-cli import <paths...> --folder <id> [--copy|--move] [--transform-spec <json>] [--dry-run | --plan <id>]",
        ));
    }
    if paths.len() > MAX_ITEMS_PER_CALL {
        return Err(CliError::payload_too_large(format!(
            "import accepts at most {MAX_ITEMS_PER_CALL} paths per call"
        )));
    }
    let folder_id = folder_id.ok_or_else(|| CliError::usage("import requires --folder <id>"))?;
    let plan_id = parse_plan_arguments(dry_run, plan_id, "import")?;
    Ok(ImportArgs {
        paths,
        folder_id,
        move_files,
        transform_spec,
        dry_run,
        plan_id,
    })
}

fn parse_move(args: &[String]) -> Result<MoveArgs, CliError> {
    let mut ids = Vec::new();
    let mut to = None;
    let mut dry_run = false;
    let mut plan_id = None;
    let mut positional_only = false;

    let mut index = 0;
    while index < args.len() {
        let arg = args[index].as_str();
        if positional_only {
            ids.push(parse_id(arg, "move")?);
        } else {
            match arg {
                "--" => positional_only = true,
                "--to" => to = Some(parse_id(take_value(args, &mut index, arg)?, arg)?),
                "--dry-run" => dry_run = true,
                "--plan" => plan_id = Some(take_value(args, &mut index, "--plan")?.to_string()),
                other if other.starts_with("--to=") => {
                    to = Some(parse_id(&other["--to=".len()..], "--to")?)
                }
                other if other.starts_with("--plan=") => {
                    plan_id = Some(other["--plan=".len()..].to_string())
                }
                other if other.starts_with("--") => {
                    return Err(CliError::usage(format!(
                        "unknown option '{other}' for move"
                    )))
                }
                other => ids.push(parse_id(other, "move")?),
            }
        }
        if ids.len() > MAX_ITEMS_PER_CALL {
            return Err(CliError::payload_too_large(format!(
                "at most {MAX_ITEMS_PER_CALL} items are accepted per call"
            )));
        }
        index += 1;
    }

    let to = to.ok_or_else(|| CliError::usage("move requires --to <folder-id>"))?;
    if ids.is_empty() {
        return Err(CliError::usage(
            "usage: omera-cli move <file-ids...> --to <folder-id> [--dry-run | --plan <id>]",
        ));
    }
    let plan_id = parse_plan_arguments(dry_run, plan_id, "move")?;
    Ok(MoveArgs {
        ids,
        to,
        dry_run,
        plan_id,
    })
}

fn parse_trash(args: &[String]) -> Result<TrashArgs, CliError> {
    let mut ids = Vec::new();
    let mut dry_run = false;
    let mut plan_id = None;
    let mut positional_only = false;

    let mut index = 0;
    while index < args.len() {
        let arg = args[index].as_str();
        if positional_only {
            ids.push(parse_id(arg, "trash")?);
        } else {
            match arg {
                "--" => positional_only = true,
                "--dry-run" => dry_run = true,
                "--plan" => plan_id = Some(take_value(args, &mut index, "--plan")?.to_string()),
                other if other.starts_with("--plan=") => {
                    plan_id = Some(other["--plan=".len()..].to_string())
                }
                other if other.starts_with("--") => {
                    return Err(CliError::usage(format!(
                        "unknown option '{other}' for trash"
                    )))
                }
                other => ids.push(parse_id(other, "trash")?),
            }
        }
        if ids.len() > MAX_ITEMS_PER_CALL {
            return Err(CliError::payload_too_large(format!(
                "at most {MAX_ITEMS_PER_CALL} items are accepted per call"
            )));
        }
        index += 1;
    }

    if ids.is_empty() {
        return Err(CliError::usage(
            "usage: omera-cli trash <file-ids...> [--dry-run | --plan <id>]",
        ));
    }
    let plan_id = parse_plan_arguments(dry_run, plan_id, "trash")?;
    Ok(TrashArgs {
        ids,
        dry_run,
        plan_id,
    })
}

fn parse_cull(args: &[String]) -> Result<CullArgs, CliError> {
    let mut stack_id = None;
    let mut min_rating = None;
    let mut dry_run = false;
    let mut plan_id = None;

    let mut index = 0;
    while index < args.len() {
        let arg = args[index].as_str();
        match arg {
            "--stack" => stack_id = Some(take_value(args, &mut index, arg)?.to_string()),
            "--min-rating" => {
                let raw = take_value(args, &mut index, arg)?;
                min_rating = Some(parse_cull_rating(raw)?);
            }
            "--dry-run" => dry_run = true,
            "--plan" => plan_id = Some(take_value(args, &mut index, "--plan")?.to_string()),
            other if other.starts_with("--stack=") => {
                stack_id = Some(other["--stack=".len()..].to_string())
            }
            other if other.starts_with("--min-rating=") => {
                min_rating = Some(parse_cull_rating(&other["--min-rating=".len()..])?);
            }
            other if other.starts_with("--plan=") => {
                plan_id = Some(other["--plan=".len()..].to_string())
            }
            other if other.starts_with("--") => {
                return Err(CliError::usage(format!(
                    "unknown option '{other}' for cull"
                )))
            }
            other => {
                return Err(CliError::usage(format!(
                    "cull accepts no positional arguments, got '{other}'"
                )))
            }
        }
        index += 1;
    }

    let stack_id = stack_id
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| CliError::usage("cull requires --stack <stack-id>"))?;
    let min_rating =
        min_rating.ok_or_else(|| CliError::usage("cull requires --min-rating <1..=10>"))?;
    let plan_id = parse_plan_arguments(dry_run, plan_id, "cull")?;
    Ok(CullArgs {
        stack_id,
        min_rating,
        dry_run,
        plan_id,
    })
}

fn parse_cull_rating(raw: &str) -> Result<u8, CliError> {
    let parsed = raw.parse::<i64>().map_err(|_| {
        CliError::domain(
            "invalid_rating",
            format!("--min-rating must be between 1 and 10, got '{raw}'"),
        )
    })?;
    if !(1..=10).contains(&parsed) {
        return Err(CliError::domain(
            "invalid_rating",
            format!("--min-rating must be between 1 and 10, got {parsed}"),
        ));
    }
    Ok(parsed as u8)
}

pub(crate) fn parse_transform_format(value: &str) -> Result<TransformFormat, CliError> {
    match value.trim().to_ascii_lowercase().as_str() {
        "original" => Ok(TransformFormat::Original),
        "jpeg" | "jpg" => Ok(TransformFormat::Jpeg),
        "webp" => Ok(TransformFormat::Webp),
        "png" => Ok(TransformFormat::Png),
        "avif" => Ok(TransformFormat::Avif),
        _ => Err(CliError::usage(format!(
            "--format expects original, jpeg, webp, png or avif, got '{value}'"
        ))),
    }
}

pub(crate) fn parse_export_format(value: &str) -> Result<ExportFormat, CliError> {
    match value.trim().to_ascii_lowercase().as_str() {
        "original" => Ok(ExportFormat::Original),
        "jpeg" | "jpg" => Ok(ExportFormat::Jpeg),
        "webp" => Ok(ExportFormat::Webp),
        "png" => Ok(ExportFormat::Png),
        "avif" => Ok(ExportFormat::Avif),
        _ => Err(CliError::usage(format!(
            "--format expects original, jpeg, webp, png or avif, got '{value}'"
        ))),
    }
}

pub(crate) fn parse_metadata_policy(value: &str) -> Result<TransformMetadataPolicy, CliError> {
    match value.trim().to_ascii_lowercase().replace('-', "_").as_str() {
        "keep_supported" => Ok(TransformMetadataPolicy::KeepSupported),
        "strip_ai" => Ok(TransformMetadataPolicy::StripAi),
        "strip_all" => Ok(TransformMetadataPolicy::StripAll),
        _ => Err(CliError::usage(format!(
            "--metadata-policy expects keep_supported, strip_ai or strip_all, got '{value}'"
        ))),
    }
}

pub(crate) fn parse_privacy_mode(value: &str) -> Result<MetadataPrivacyMode, CliError> {
    match value.trim().to_ascii_lowercase().replace('-', "_").as_str() {
        "keep_all" => Ok(MetadataPrivacyMode::KeepAll),
        "strip_prompt_only" => Ok(MetadataPrivacyMode::StripPromptOnly),
        "strip_all_ai_metadata" => Ok(MetadataPrivacyMode::StripAllAiMetadata),
        "strip_all" => Ok(MetadataPrivacyMode::StripAll),
        _ => Err(CliError::usage(format!(
            "--privacy expects keep_all, strip_prompt_only, strip_all_ai_metadata or strip_all, got '{value}'"
        ))),
    }
}

pub(crate) fn parse_sidecar_mode(value: &str) -> Result<ExportSidecar, CliError> {
    match value.trim().to_ascii_lowercase().replace('-', "_").as_str() {
        "none" => Ok(ExportSidecar::None),
        "text_prompt" => Ok(ExportSidecar::TextPrompt),
        "json_metadata" => Ok(ExportSidecar::JsonMetadata),
        _ => Err(CliError::usage(format!(
            "--sidecar expects none, text_prompt or json_metadata, got '{value}'"
        ))),
    }
}

fn parse_positive_u32(raw: &str, flag: &str) -> Result<u32, CliError> {
    let parsed = raw
        .parse::<u32>()
        .map_err(|_| CliError::usage(format!("{flag} expects a positive integer, got '{raw}'")))?;
    if parsed == 0 {
        return Err(CliError::usage(format!("{flag} must be at least 1")));
    }
    Ok(parsed)
}

fn parse_quality_value(raw: &str, flag: &str) -> Result<u8, CliError> {
    let parsed = raw
        .parse::<i64>()
        .map_err(|_| CliError::usage(format!("{flag} expects an integer 1-100, got '{raw}'")))?;
    if !(1..=100).contains(&parsed) {
        return Err(CliError::usage(format!("{flag} must be between 1 and 100")));
    }
    Ok(parsed as u8)
}

fn parse_percent_value(raw: &str, flag: &str) -> Result<u32, CliError> {
    let parsed = parse_positive_u32(raw, flag)?;
    if parsed > 100 {
        return Err(CliError::usage(format!("{flag} must be between 1 and 100")));
    }
    Ok(parsed)
}

fn parse_transform(args: &[String]) -> Result<TransformArgs, CliError> {
    let mut ids = Vec::new();
    let mut format = None;
    let mut out = None;
    let mut quality = None;
    let mut max_edge = None;
    let mut scale_percent = None;
    let mut align_multiple = None;
    let mut target_size_kb = None;
    let mut metadata_policy = TransformMetadataPolicy::KeepSupported;
    let mut overwrite = false;
    let mut dry_run = false;
    let mut plan_id = None;
    let mut detach = false;
    let mut positional_only = false;

    let mut index = 0;
    while index < args.len() {
        let arg = args[index].as_str();
        if positional_only {
            ids.push(parse_id(arg, "transform")?);
        } else {
            match arg {
                "--" => positional_only = true,
                "--format" => {
                    format = Some(parse_transform_format(take_value(
                        args, &mut index, "--format",
                    )?)?)
                }
                "--out" => out = Some(PathBuf::from(take_value(args, &mut index, "--out")?)),
                "--quality" => {
                    quality = Some(parse_quality_value(
                        take_value(args, &mut index, "--quality")?,
                        "--quality",
                    )?)
                }
                "--max-edge" => {
                    max_edge = Some(parse_positive_u32(
                        take_value(args, &mut index, "--max-edge")?,
                        "--max-edge",
                    )?)
                }
                "--scale-percent" => {
                    scale_percent = Some(parse_percent_value(
                        take_value(args, &mut index, "--scale-percent")?,
                        "--scale-percent",
                    )?)
                }
                "--align-multiple" => {
                    align_multiple = Some(parse_positive_u32(
                        take_value(args, &mut index, "--align-multiple")?,
                        "--align-multiple",
                    )?)
                }
                "--target-size-kb" => {
                    target_size_kb = Some(parse_positive_u32(
                        take_value(args, &mut index, "--target-size-kb")?,
                        "--target-size-kb",
                    )?)
                }
                "--metadata-policy" => {
                    metadata_policy =
                        parse_metadata_policy(take_value(args, &mut index, "--metadata-policy")?)?;
                }
                "--overwrite" => overwrite = true,
                "--dry-run" => dry_run = true,
                "--detach" => detach = true,
                "--plan" => plan_id = Some(take_value(args, &mut index, "--plan")?.to_string()),
                other if other.starts_with("--format=") => {
                    format = Some(parse_transform_format(&other["--format=".len()..])?)
                }
                other if other.starts_with("--out=") => {
                    out = Some(PathBuf::from(&other["--out=".len()..]))
                }
                other if other.starts_with("--quality=") => {
                    quality = Some(parse_quality_value(
                        &other["--quality=".len()..],
                        "--quality",
                    )?)
                }
                other if other.starts_with("--max-edge=") => {
                    max_edge = Some(parse_positive_u32(
                        &other["--max-edge=".len()..],
                        "--max-edge",
                    )?)
                }
                other if other.starts_with("--scale-percent=") => {
                    scale_percent = Some(parse_percent_value(
                        &other["--scale-percent=".len()..],
                        "--scale-percent",
                    )?)
                }
                other if other.starts_with("--align-multiple=") => {
                    align_multiple = Some(parse_positive_u32(
                        &other["--align-multiple=".len()..],
                        "--align-multiple",
                    )?)
                }
                other if other.starts_with("--target-size-kb=") => {
                    target_size_kb = Some(parse_positive_u32(
                        &other["--target-size-kb=".len()..],
                        "--target-size-kb",
                    )?)
                }
                other if other.starts_with("--metadata-policy=") => {
                    metadata_policy = parse_metadata_policy(&other["--metadata-policy=".len()..])?
                }
                other if other.starts_with("--plan=") => {
                    plan_id = Some(other["--plan=".len()..].to_string())
                }
                other if other.starts_with("--") => {
                    return Err(CliError::usage(format!(
                        "unknown option '{other}' for transform"
                    )))
                }
                other => ids.push(parse_id(other, "transform")?),
            }
        }
        if ids.len() > MAX_ITEMS_PER_CALL {
            return Err(CliError::payload_too_large(format!(
                "at most {MAX_ITEMS_PER_CALL} ids are accepted per call"
            )));
        }
        index += 1;
    }

    let format = format
        .ok_or_else(|| CliError::usage("transform requires --format <original|jpeg|webp|png>"))?;
    if format == TransformFormat::Avif {
        return Err(CliError::domain(
            "avif_export_only",
            "AVIF is export-only; transform supports original, png, jpeg or webp",
        ));
    }
    let out = out.ok_or_else(|| CliError::usage("transform requires --out <dir>"))?;
    if out.as_os_str().is_empty() {
        return Err(CliError::usage("--out requires a non-empty path"));
    }
    if ids.is_empty() {
        return Err(CliError::usage(
            "usage: omera-cli transform <ids...> --format <fmt> --out <dir> [--max-edge N] [--overwrite] [--dry-run | --plan <id>]",
        ));
    }
    let plan_id = parse_plan_arguments(dry_run, plan_id, "transform")?;
    Ok(TransformArgs {
        ids,
        format,
        out,
        quality,
        max_edge,
        scale_percent,
        align_multiple,
        target_size_kb,
        metadata_policy,
        overwrite,
        dry_run,
        plan_id,
        detach,
    })
}

struct ExportCommon {
    ids: Vec<i64>,
    format: ExportFormat,
    out: PathBuf,
    quality: u8,
    privacy: MetadataPrivacyMode,
    sidecar: ExportSidecar,
    filename_template: String,
    max_edge: Option<u32>,
    overwrite: bool,
    dry_run: bool,
    plan_id: Option<String>,
    detach: bool,
}

fn parse_export_common(args: &[String], command: &str) -> Result<ExportCommon, CliError> {
    let mut ids = Vec::new();
    let mut format = None;
    let mut out = None;
    let mut quality = DEFAULT_EXPORT_QUALITY;
    let mut privacy = MetadataPrivacyMode::StripAllAiMetadata;
    let mut sidecar = ExportSidecar::None;
    let mut filename_template = DEFAULT_EXPORT_TEMPLATE.to_string();
    let mut max_edge = None;
    let mut overwrite = false;
    let mut dry_run = false;
    let mut plan_id = None;
    let mut detach = false;
    let mut positional_only = false;

    let mut index = 0;
    while index < args.len() {
        let arg = args[index].as_str();
        if positional_only {
            ids.push(parse_id(arg, command)?);
        } else {
            match arg {
                "--" => positional_only = true,
                "--format" => {
                    format = Some(parse_export_format(take_value(
                        args, &mut index, "--format",
                    )?)?)
                }
                "--out" => out = Some(PathBuf::from(take_value(args, &mut index, "--out")?)),
                "--quality" => {
                    quality = parse_quality_value(
                        take_value(args, &mut index, "--quality")?,
                        "--quality",
                    )?
                }
                "--privacy" => {
                    privacy = parse_privacy_mode(take_value(args, &mut index, "--privacy")?)?
                }
                "--sidecar" => {
                    sidecar = parse_sidecar_mode(take_value(args, &mut index, "--sidecar")?)?
                }
                "--filename-template" => {
                    filename_template =
                        take_value(args, &mut index, "--filename-template")?.to_string()
                }
                "--max-edge" => {
                    max_edge = Some(parse_positive_u32(
                        take_value(args, &mut index, "--max-edge")?,
                        "--max-edge",
                    )?)
                }
                "--overwrite" => overwrite = true,
                "--dry-run" => dry_run = true,
                "--detach" => detach = true,
                "--plan" => plan_id = Some(take_value(args, &mut index, "--plan")?.to_string()),
                other if other.starts_with("--format=") => {
                    format = Some(parse_export_format(&other["--format=".len()..])?)
                }
                other if other.starts_with("--out=") => {
                    out = Some(PathBuf::from(&other["--out=".len()..]))
                }
                other if other.starts_with("--quality=") => {
                    quality = parse_quality_value(&other["--quality=".len()..], "--quality")?
                }
                other if other.starts_with("--privacy=") => {
                    privacy = parse_privacy_mode(&other["--privacy=".len()..])?
                }
                other if other.starts_with("--sidecar=") => {
                    sidecar = parse_sidecar_mode(&other["--sidecar=".len()..])?
                }
                other if other.starts_with("--filename-template=") => {
                    filename_template = other["--filename-template=".len()..].to_string()
                }
                other if other.starts_with("--max-edge=") => {
                    max_edge = Some(parse_positive_u32(
                        &other["--max-edge=".len()..],
                        "--max-edge",
                    )?)
                }
                other if other.starts_with("--plan=") => {
                    plan_id = Some(other["--plan=".len()..].to_string())
                }
                other if other.starts_with("--") => {
                    return Err(CliError::usage(format!(
                        "unknown option '{other}' for {command}"
                    )))
                }
                other => ids.push(parse_id(other, command)?),
            }
        }
        if ids.len() > MAX_ITEMS_PER_CALL {
            return Err(CliError::payload_too_large(format!(
                "at most {MAX_ITEMS_PER_CALL} ids are accepted per call"
            )));
        }
        index += 1;
    }
    if filename_template.trim().is_empty() {
        filename_template = DEFAULT_EXPORT_TEMPLATE.to_string();
    }
    let format = format.ok_or_else(|| {
        CliError::usage(format!(
            "{command} requires --format <original|jpeg|webp|png|avif>"
        ))
    })?;
    Ok(ExportCommon {
        ids,
        format,
        out: out.unwrap_or_default(),
        quality,
        privacy,
        sidecar,
        filename_template,
        max_edge,
        overwrite,
        dry_run,
        plan_id,
        detach,
    })
}

fn parse_export(args: &[String]) -> Result<ExportArgs, CliError> {
    let common = parse_export_common(args, "export")?;
    if common.out.as_os_str().is_empty() {
        return Err(CliError::usage("export requires --out <dir>"));
    }
    if common.ids.is_empty() {
        return Err(CliError::usage(
            "usage: omera-cli export <ids...> --format <fmt> --out <dir> [--max-edge N] [--overwrite] [--dry-run | --plan <id>]",
        ));
    }
    let plan_id = parse_plan_arguments(common.dry_run, common.plan_id, "export")?;
    Ok(ExportArgs {
        ids: common.ids,
        format: common.format,
        out: common.out,
        quality: common.quality,
        privacy: common.privacy,
        sidecar: common.sidecar,
        filename_template: common.filename_template,
        max_edge: common.max_edge,
        overwrite: common.overwrite,
        dry_run: common.dry_run,
        plan_id,
        detach: common.detach,
    })
}

fn parse_estimate_export(args: &[String]) -> Result<EstimateExportArgs, CliError> {
    let mut ids = Vec::new();
    let mut format = ExportFormat::Webp;
    let mut quality = DEFAULT_EXPORT_QUALITY;
    let mut privacy = MetadataPrivacyMode::StripAllAiMetadata;
    let mut sidecar = ExportSidecar::None;
    let mut filename_template = DEFAULT_EXPORT_TEMPLATE.to_string();
    let mut max_edge = None;
    let mut positional_only = false;

    let mut index = 0;
    while index < args.len() {
        let arg = args[index].as_str();
        if positional_only {
            ids.push(parse_id(arg, "estimate-export")?);
        } else {
            match arg {
                "--" => positional_only = true,
                "--format" => {
                    format = parse_export_format(take_value(args, &mut index, "--format")?)?
                }
                "--quality" => {
                    quality = parse_quality_value(
                        take_value(args, &mut index, "--quality")?,
                        "--quality",
                    )?
                }
                "--privacy" => {
                    privacy = parse_privacy_mode(take_value(args, &mut index, "--privacy")?)?
                }
                "--sidecar" => {
                    sidecar = parse_sidecar_mode(take_value(args, &mut index, "--sidecar")?)?
                }
                "--filename-template" => {
                    filename_template =
                        take_value(args, &mut index, "--filename-template")?.to_string()
                }
                "--max-edge" => {
                    max_edge = Some(parse_positive_u32(
                        take_value(args, &mut index, "--max-edge")?,
                        "--max-edge",
                    )?)
                }
                other if other.starts_with("--format=") => {
                    format = parse_export_format(&other["--format=".len()..])?
                }
                other if other.starts_with("--quality=") => {
                    quality = parse_quality_value(&other["--quality=".len()..], "--quality")?
                }
                other if other.starts_with("--privacy=") => {
                    privacy = parse_privacy_mode(&other["--privacy=".len()..])?
                }
                other if other.starts_with("--sidecar=") => {
                    sidecar = parse_sidecar_mode(&other["--sidecar=".len()..])?
                }
                other if other.starts_with("--filename-template=") => {
                    filename_template = other["--filename-template=".len()..].to_string()
                }
                other if other.starts_with("--max-edge=") => {
                    max_edge = Some(parse_positive_u32(
                        &other["--max-edge=".len()..],
                        "--max-edge",
                    )?)
                }
                other if other.starts_with("--") => {
                    return Err(CliError::usage(format!(
                        "unknown option '{other}' for estimate-export"
                    )))
                }
                other => ids.push(parse_id(other, "estimate-export")?),
            }
        }
        if ids.len() > MAX_ITEMS_PER_CALL {
            return Err(CliError::payload_too_large(format!(
                "at most {MAX_ITEMS_PER_CALL} ids are accepted per call"
            )));
        }
        index += 1;
    }
    if ids.is_empty() {
        return Err(CliError::usage(
            "usage: omera-cli estimate-export <ids...> [--format <fmt>] [--quality N] [--privacy <mode>] [--sidecar <mode>] [--max-edge N]",
        ));
    }
    if filename_template.trim().is_empty() {
        filename_template = DEFAULT_EXPORT_TEMPLATE.to_string();
    }
    Ok(EstimateExportArgs {
        ids,
        format,
        quality,
        privacy,
        sidecar,
        filename_template,
        max_edge,
    })
}

fn parse_export_manifest(args: &[String]) -> Result<ExportManifestArgs, CliError> {
    let mut ids = Vec::new();
    let mut out = None;
    let mut format = None;
    let mut overwrite = false;
    let mut positional_only = false;

    let mut index = 0;
    while index < args.len() {
        let arg = args[index].as_str();
        if positional_only {
            ids.push(parse_id(arg, "export-manifest")?);
        } else {
            match arg {
                "--" => positional_only = true,
                "--out" => out = Some(PathBuf::from(take_value(args, &mut index, "--out")?)),
                "--format" => {
                    let raw = take_value(args, &mut index, "--format")?.to_string();
                    format = Some(parse_manifest_format(&raw)?);
                }
                "--overwrite" => overwrite = true,
                other if other.starts_with("--out=") => {
                    out = Some(PathBuf::from(&other["--out=".len()..]))
                }
                other if other.starts_with("--format=") => {
                    format = Some(parse_manifest_format(&other["--format=".len()..])?)
                }
                other if other.starts_with("--") => {
                    return Err(CliError::usage(format!(
                        "unknown option '{other}' for export-manifest"
                    )))
                }
                other => ids.push(parse_id(other, "export-manifest")?),
            }
        }
        if ids.len() > MAX_MANIFEST_IDS {
            return Err(CliError::payload_too_large(format!(
                "export-manifest accepts at most {MAX_MANIFEST_IDS} ids per call"
            )));
        }
        index += 1;
    }
    let out = out.ok_or_else(|| CliError::usage("export-manifest requires --out <file>"))?;
    if out.as_os_str().is_empty() {
        return Err(CliError::usage("--out requires a non-empty path"));
    }
    if ids.is_empty() {
        return Err(CliError::usage(
            "usage: omera-cli export-manifest <ids...> --out <file> [--format json|csv] [--overwrite]",
        ));
    }
    Ok(ExportManifestArgs {
        ids,
        out,
        format,
        overwrite,
    })
}

pub(crate) fn parse_manifest_format(value: &str) -> Result<String, CliError> {
    match value.trim().to_ascii_lowercase().as_str() {
        "json" => Ok("json".to_string()),
        "csv" => Ok("csv".to_string()),
        _ => Err(CliError::usage(format!(
            "--format expects json or csv, got '{value}'"
        ))),
    }
}

fn parse_job_id(args: &[String], command: &str) -> Result<String, CliError> {
    match args {
        [id] if !id.starts_with("--") && !id.trim().is_empty() => Ok(id.clone()),
        _ => Err(CliError::usage(format!(
            "usage: omera-cli jobs {command} <job-id>"
        ))),
    }
}

fn parse_jobs(args: &[String]) -> Result<Command, CliError> {
    let Some((sub, rest)) = args.split_first() else {
        return Err(CliError::usage(
            "usage: omera-cli jobs <list|status|cancel|resume> [args]",
        ));
    };
    match sub.as_str() {
        "list" => {
            let mut limit = 50usize;
            let mut job_type = None;
            let mut state = None;
            let mut index = 0;
            while index < rest.len() {
                let arg = rest[index].as_str();
                match arg {
                    "--limit" => {
                        let raw = take_value(rest, &mut index, "--limit")?;
                        let parsed = raw.parse::<usize>().map_err(|_| {
                            CliError::usage(format!(
                                "--limit expects a positive integer, got '{raw}'"
                            ))
                        })?;
                        if parsed == 0 || parsed > 200 {
                            return Err(CliError::payload_too_large(
                                "--limit must be between 1 and 200",
                            ));
                        }
                        limit = parsed;
                    }
                    "--type" => {
                        job_type = Some(take_value(rest, &mut index, "--type")?.to_string())
                    }
                    "--state" => {
                        let raw = take_value(rest, &mut index, "--state")?.to_string();
                        if !omera_storage::jobs::JOB_STATES.contains(&raw.as_str()) {
                            return Err(CliError::usage(format!(
                                "--state expects one of {}; got '{raw}'",
                                omera_storage::jobs::JOB_STATES.join(", ")
                            )));
                        }
                        state = Some(raw);
                    }
                    other => {
                        return Err(CliError::usage(format!(
                            "unknown argument '{other}' for jobs list"
                        )))
                    }
                }
                index += 1;
            }
            Ok(Command::JobsList(JobsListArgs {
                limit,
                job_type,
                state,
            }))
        }
        "status" => Ok(Command::JobsStatus(JobsStatusArgs {
            id: parse_job_id(rest, "status")?,
        })),
        "cancel" => Ok(Command::JobsCancel(JobIdArgs {
            id: parse_job_id(rest, "cancel")?,
        })),
        "resume" => {
            let mut detach = false;
            let mut ids = Vec::new();
            for arg in rest {
                match arg.as_str() {
                    "--detach" => detach = true,
                    other if other.starts_with("--") => {
                        return Err(CliError::usage(format!(
                            "unknown option '{other}' for jobs resume"
                        )))
                    }
                    other => ids.push(other.to_string()),
                }
            }
            let id = match ids.as_slice() {
                [id] => id.clone(),
                _ => {
                    return Err(CliError::usage(
                        "usage: omera-cli jobs resume <job-id> [--detach]",
                    ))
                }
            };
            Ok(Command::JobsResume(JobsResumeArgs { id, detach }))
        }
        other => Err(CliError::usage(format!(
            "unknown jobs subcommand '{other}'; usage: omera-cli jobs <list|status|cancel|resume>"
        ))),
    }
}

pub const HELP_TEXT: &str = "\
omera-cli — local CLI and MCP access to an Omera library

USAGE:
    omera-cli [GLOBAL OPTIONS] <COMMAND> [ARGS]

COMMANDS:
    info                    Library path, schema version, counts and model dirs
    search [QUERY...]       Search files using the app's structured query grammar
    show <ID...> [--raw]    Show full metadata for one or more files
    resolve <ID|PATH>       Resolve a file id or path/name to file records
    folders                 List registered folders with file counts
    folders add <path> [--mode link|managed|pipeline] [--source <path>]
                [--ingest-action copy|move] [--grace-hours N] [--auto-harvest on|off]
                            Register a folder using the app's validation rules
    scan [--folder <ID>] [--wait] [--detach]
                            Run a reconciliation scan (detached worker with --detach)
    import <paths...> --folder <ID> [--copy|--move] [--transform-spec <json>]
                [--dry-run | --plan <ID>]
                            Import files into a managed vault folder (plan required)
    move <ID...> --to <folder-id> [--dry-run | --plan <ID>]
                            Move files between folders (dry-run plan by default)
    trash <ID...> [--dry-run | --plan <ID>]
                            Send files to the OS trash (dry-run plan by default)
    cull --stack <id> --min-rating <1-10> [--dry-run | --plan <ID>]
                            Trash stack drafts below the rating threshold (never the hero)
    transform <ID...> --format <fmt> --out <dir> [--max-edge N] [--overwrite]
                [--dry-run | --plan <ID>]
                            Stage transformed copies into an explicit output folder
    export <ID...> --format <fmt> --out <dir> [--quality N] [--privacy <mode>]
                [--sidecar <mode>] [--filename-template <t>] [--max-edge N]
                [--overwrite] [--dry-run | --plan <ID>]
                            Export copies using the app's filename/format rules
    estimate-export <ID...> [--format <fmt>] [--quality N] [--privacy <mode>]
                            Pre-flight size/format estimate without writing files
    export-manifest <ID...> --out <file> [--format json|csv] [--overwrite]
                            Write an asset identity manifest (max 100 ids per call)
    search --semantic <text> [--model <id>] [filters] [--limit N] [--offset N]
                            Text-to-image semantic search over stored embeddings
    similar <file-id> [--model <id>] [--limit N] [--threshold N] [--include-nsfw]
                            Visual similarity to an indexed file
    embeddings index [--folder <id>] [--model <id>] [--detach]
                            Index image embeddings as a resumable job
    embeddings status [--model <id>]
                            Configured model and indexed/unindexed counts
    autotag <ids...> [--model <path-or-id>] [--threshold 0-1] [--write] [--detach]
                            WD14 auto-tag predictions; --write adds tags
    models list             List checkpoint models, installed inference models and downloads
    models download <id> [--mirror auto|modelscope|hf-mirror|huggingface]
                            Explicitly download an embedding or WD14 tagger model
    tags                    List tags with counts
    tags create <name> [--color <hex>]
                            Create a tag
    tags delete <id|name>   Delete a tag (never deletes files)
    files tag <TAG> <ID...>     Attach a tag (name or id) to files
    files untag <TAG> <ID...>   Detach a tag from files
    albums                  List albums with counts
    albums create <name> [--description <text>]
    albums rename <id> <name>
    albums delete <id>      Delete an album (never deletes files)
    albums add <id> <ID...>     Add files to an album
    albums remove <id> <ID...>  Remove files from an album
    rate <ID...> <1-10|0>   Set a rating (0 clears it)
    favorite <ID...> on|off
    nsfw <ID...> on|off     Set the NSFW flag
    jobs list [--limit N] [--type T] [--state S]
                            List persisted background jobs
    jobs status <id>        Show job state, progress, checkpoint and result
    jobs cancel <id>        Request cooperative cancellation
    jobs resume <id> [--detach]
                            Re-queue an interrupted/failed/cancelled job and run it
    models                  List checkpoint models and installed inference models
    stats [--limit N]       Library counts and prompt insights
    libraries list          List registered and active libraries
    libraries create <NAME> <DIRECTORY>
                            Create a new empty library (<slug>.omera.db) and register it
    libraries add <NAME> <PATH>
                            Register an existing library database (additive)
    libraries remove <NAME|ID>
                            Unregister a library (never deletes its data)
    libraries switch <NAME|ID>
                            Select the active library for future commands
    libraries export-manifest --out <FILE> [--overwrite]
                            Export a portable cross-device library manifest
    libraries import-manifest <FILE> [--map <ROOT_ID>=<PATH>]... [--dry-run]
                [--adopt-library-id]
                            Resolve a manifest against local roots and asset ids
    assets availability <ID...>
                            Report live availability, backend and LFS pointer state
    assets fetch <ID...>    Download Git LFS pointer assets into local files
    assets hash <ID...> [--limit N] [--detach]
                            Hash unhashed assets (content_sha256) for duplicate checks
    find-duplicates [--include-nsfw] [--limit N]
                            Exact duplicate groups by content_sha256
    folders remap <ROOT_ID> <NEW_PATH>
                            Rebind a root to a new local directory (path remapping)
    related <ID> [--include-nsfw]
                            List stack members and explicit asset relations
    relations add <FROM-ID> <TO-ID> --kind <kind> [--note <text>]
                            Link two assets (original, transparent, pixel, psd,
                            final, derived, edit, version)
    relations remove <RELATION-ID> | <FROM-ID> <TO-ID> --kind <kind>
                            Remove an explicit asset relation
    relations list [--file <ID>]
                            List explicit asset relations
    compare <ID...> [--include-raw]
                            Compare metadata and parameters across 2-10 files
    versions list <ID> [--include-nsfw]
                            List historical versions of an asset (group members)
    versions add <ANCHOR-ID> <ID> [--label <text>]
                            Add a file as a version in the anchor's group
    versions final <ID>     Mark an asset as its group's final version
    versions unmark <ID>    Clear the final marker (stays a group member)
    versions remove <ID>    Remove an asset from its version group
    versions compare <ID> | <ID...> [--include-raw]
                            Compare a version with its group's final or explicit files
    metadata import <FILE|-> [--overwrite] [--dry-run]
                            Import external generation records from JSON records
    projects [list]         List multi-file project assets (Live2D, generic)
    projects show <PROJECT-ID|ASSET-ID|MANIFEST-PATH>
                            Show a project asset and its member files
    taxonomy list <ID>      Show an asset's character/costume/expression/action/style
    taxonomy values [--dimension <dim>]
                            List distinct taxonomy values with counts
    taxonomy set <ID...> [--character <v>] [--costume <v>] [--expression <v>]
                [--action <v>] [--style <v>]
                            Set taxonomy attributes (blank clears a dimension)
    taxonomy clear <ID...> [--dimension <dim>]
                            Clear all taxonomy attributes or one dimension
    thumbnail <ID> --out <PATH> [--max-edge N] [--include-nsfw]
                            Render a bounded thumbnail (default/max edge 512 px)
    contact-sheet <ID...> --out <PATH> [--columns N] [--max-edge N] [--include-nsfw]
                            Render a numbered contact sheet (default 4 columns, max 25 images)
    mcp [--allow <LIST>] [--allow-libraries <LIST>]
                            Run a local stdio MCP server (read-only by default)
    recover [--dry-run]     Reconcile an interrupted operation journal

SEARCH OPTIONS:
    --folder <ID>  --album <ID>  --tag <ID|NAME>  --favorite
    character:<v>  costume:<v>  expression:<v>  action:<v>  style:<v>
    --nsfw  --sfw  --include-nsfw  --stack <ID>
    --limit <N> (default 50, max 200)  --offset <N>
    --cursor <JSON>  --sort <FIELD>  --direction <asc|desc>
    --semantic <text>  --model <id> (semantic search only)

MCP OPTIONS:
    --allow <LIST>          Comma-separated opt-in permissions: preview, organize,
                            ingest, export, move, trash, models (read is always on)
    --allow-libraries <LIST>
                            Comma-separated registered library names/ids the
                            server may serve in addition to the active library

GLOBAL OPTIONS:
    --json                  Print the versioned JSON envelope
    --compact               Compact JSON output
    --read-only             Refuse writes (all M1 commands are read-only)
    --db <PATH>             Use an explicit omera.db path
    --data-dir <DIR>        Override the app-data directory
    --library <NAME>        Select a library (active/default, registered name or id)
    --wait <SECONDS>        Wait up to this bound for a conflicting library lock
    -h, --help              Show this help
    -V, --version           Show version
";
