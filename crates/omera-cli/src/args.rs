//! Minimal, dependency-free argument parsing for the M1 command set.

use std::collections::BTreeSet;
use std::path::PathBuf;

use omera_domain::{FileSortField, PageCursor, SortDirection};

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

#[derive(Debug, Clone, PartialEq, Eq)]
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
pub struct McpArgs {
    pub requested_permissions: BTreeSet<Permission>,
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

#[derive(Debug, Clone, PartialEq, Eq)]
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
                let value = value_after(args, &mut index, "--wait")?;
                global.wait_seconds = Some(parse_wait_seconds(&value)?);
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
        "folders" => {
            expect_no_args("folders", command_args)?;
            Command::Folders
        }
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
        "models" => {
            expect_no_args("models", command_args)?;
            Command::Models
        }
        "stats" => Command::Stats(parse_stats(command_args)?),
        "libraries" => {
            if command_args.is_empty() || command_args == ["list".to_string()] {
                Command::LibrariesList
            } else {
                return Err(CliError::usage("usage: omera-cli libraries list"));
            }
        }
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

    let mut index = 0;
    while index < args.len() {
        let arg = args[index].as_str();
        match arg {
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
    })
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

fn parse_mcp(args: &[String]) -> Result<McpArgs, CliError> {
    let mut allow_values = Vec::new();
    let mut index = 0;
    while index < args.len() {
        let arg = args[index].as_str();
        if arg == "--allow" {
            allow_values.push(value_after(args, &mut index, "--allow")?);
        } else if let Some(value) = arg.strip_prefix("--allow=") {
            allow_values.push(value.to_string());
        } else {
            return Err(CliError::usage(format!(
                "unknown argument '{arg}' for mcp; only --allow is supported"
            )));
        }
        index += 1;
    }
    let requested_permissions = parse_allow_values(&allow_values)?;
    Ok(McpArgs {
        requested_permissions,
    })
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
    libraries list          List resolvable libraries
    thumbnail <ID> --out <PATH> [--max-edge N] [--include-nsfw]
                            Render a bounded thumbnail (default/max edge 512 px)
    contact-sheet <ID...> --out <PATH> [--columns N] [--max-edge N] [--include-nsfw]
                            Render a numbered contact sheet (default 4 columns, max 25 images)
    mcp [--allow <LIST>]    Run a local stdio MCP server (read-only by default)
    recover [--dry-run]     Reconcile an interrupted operation journal

SEARCH OPTIONS:
    --folder <ID>  --album <ID>  --tag <ID|NAME>  --favorite
    --nsfw  --sfw  --include-nsfw  --stack <ID>
    --limit <N> (default 50, max 200)  --offset <N>
    --cursor <JSON>  --sort <FIELD>  --direction <asc|desc>

MCP OPTIONS:
    --allow <LIST>          Comma-separated opt-in permissions: preview, organize,
                            ingest, export, move, trash, models (read is always on)

GLOBAL OPTIONS:
    --json                  Print the versioned JSON envelope
    --compact               Compact JSON output
    --read-only             Refuse writes (all M1 commands are read-only)
    --db <PATH>             Use an explicit omera.db path
    --data-dir <DIR>        Override the app-data directory
    --library <NAME>        Select a library (active/default, or matching id)
    --wait <SECONDS>        Wait up to this bound for a conflicting library lock
    -h, --help              Show this help
    -V, --version           Show version
";
