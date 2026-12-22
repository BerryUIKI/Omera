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
            expect_no_args("tags", command_args)?;
            Command::Tags
        }
        "albums" => {
            expect_no_args("albums", command_args)?;
            Command::Albums
        }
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
    albums                  List albums with counts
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
