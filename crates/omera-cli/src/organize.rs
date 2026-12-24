//! M3 metadata write commands (tags, albums, ratings, favorites, NSFW).
//!
//! Metadata writes are short single SQLite transactions with last-write-wins
//! semantics (RFC §4.4): they never take the file-operation lock and are not
//! blocked by long-running scan or inference jobs. Every command returns a
//! per-item outcome list so a batch is atomic per item, never as a whole.

use omera_domain::{Album, Tag};
use omera_storage::Database;
use serde::Serialize;
use serde_json::{json, Map, Value};

use crate::args::{
    AlbumCreateArgs, AlbumDeleteArgs, AlbumFilesArgs, AlbumRenameArgs, Command, FlagArgs,
    GlobalOptions, RateArgs, TagCreateArgs, TagDeleteArgs, TagFilesArgs,
};
use crate::error::CliError;
use crate::library::resolve;

#[derive(Debug, Serialize)]
struct ItemError {
    code: &'static str,
    message: String,
}

#[derive(Debug, Serialize)]
struct ItemOutcome {
    file_id: i64,
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<ItemError>,
}

impl ItemOutcome {
    fn ok(file_id: i64) -> Self {
        Self {
            file_id,
            ok: true,
            error: None,
        }
    }

    fn failed(file_id: i64, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            file_id,
            ok: false,
            error: Some(ItemError {
                code,
                message: message.into(),
            }),
        }
    }
}

/// Run one write command. `--read-only` is enforced here so every caller
/// (CLI and MCP through `commands::execute`) shares the same refusal.
pub fn execute(global: &GlobalOptions, command: &Command) -> Result<Value, CliError> {
    if global.read_only {
        return Err(CliError::refused(
            "read_only",
            "write commands are refused with --read-only",
        ));
    }
    let resolved = resolve(global)?;
    let db = resolved.open_read_write()?;
    let value = match command {
        Command::TagsCreate(args) => tags_create(&db, args)?,
        Command::TagsDelete(args) => tags_delete(&db, args)?,
        Command::FilesTag(args) => tag_files(&db, args, false)?,
        Command::FilesUntag(args) => tag_files(&db, args, true)?,
        Command::AlbumsCreate(args) => albums_create(&db, args)?,
        Command::AlbumsRename(args) => albums_rename(&db, args)?,
        Command::AlbumsDelete(args) => albums_delete(&db, args)?,
        Command::AlbumsAdd(args) => album_files(&db, args, false)?,
        Command::AlbumsRemove(args) => album_files(&db, args, true)?,
        Command::Rate(args) => rate(&db, args)?,
        Command::Favorite(args) => flag(&db, args, FlagKind::Favorite)?,
        Command::Nsfw(args) => flag(&db, args, FlagKind::Nsfw)?,
        _ => return Err(CliError::usage("not a metadata write command")),
    };
    Ok(value)
}

fn classify_files(db: &Database, ids: &[i64]) -> Result<Vec<ItemOutcome>, CliError> {
    let mut outcomes = Vec::with_capacity(ids.len());
    for id in ids {
        match db.get_file_by_id(*id)? {
            Some(_) => outcomes.push(ItemOutcome::ok(*id)),
            None => outcomes.push(ItemOutcome::failed(
                *id,
                "file_not_found",
                format!("no file with id {id}"),
            )),
        }
    }
    Ok(outcomes)
}

fn valid_ids(outcomes: &[ItemOutcome]) -> Vec<i64> {
    outcomes
        .iter()
        .filter(|outcome| outcome.ok)
        .map(|outcome| outcome.file_id)
        .collect()
}

fn summarize(outcomes: Vec<ItemOutcome>, mutated: usize, extra: Map<String, Value>) -> Value {
    let succeeded = outcomes.iter().filter(|outcome| outcome.ok).count();
    let failed = outcomes.len() - succeeded;
    let mut data = json!({
        "matched": outcomes.len(),
        "succeeded": succeeded,
        "failed": failed,
        "changed": mutated,
        "items": outcomes,
    });
    if let Some(object) = data.as_object_mut() {
        for (key, value) in extra {
            object.insert(key, value);
        }
    }
    data
}

fn resolve_tag(db: &Database, spec: &str) -> Result<Tag, CliError> {
    if let Ok(id) = spec.trim().parse::<i64>() {
        if let Some(tag) = db.get_tag(id)? {
            return Ok(tag);
        }
    }
    if let Some(tag) = db.get_tag_by_name(spec)? {
        return Ok(tag);
    }
    Err(CliError::not_found(
        "tag_not_found",
        format!("no tag named or with id '{spec}'"),
    ))
}

fn tags_create(db: &Database, args: &TagCreateArgs) -> Result<Value, CliError> {
    let name = args.name.trim();
    if name.is_empty() {
        return Err(CliError::usage("tag name must not be empty"));
    }
    if db
        .list_tags()?
        .iter()
        .any(|tag| tag.name.eq_ignore_ascii_case(name))
    {
        return Err(CliError::conflict(
            "already_exists",
            format!("a tag named '{name}' already exists"),
        ));
    }
    let color = args
        .color
        .as_deref()
        .map(str::trim)
        .filter(|color| !color.is_empty());
    let tag = db.create_tag(name, color)?;
    Ok(json!({ "tag": tag }))
}

fn tags_delete(db: &Database, args: &TagDeleteArgs) -> Result<Value, CliError> {
    let tag = resolve_tag(db, &args.target)?;
    db.delete_tag(tag.id)?;
    Ok(json!({
        "deleted": true,
        "tag_id": tag.id,
        "name": tag.name,
        "files_deleted": 0,
    }))
}

fn tag_files(db: &Database, args: &TagFilesArgs, untag: bool) -> Result<Value, CliError> {
    let tag = resolve_tag(db, &args.tag)?;
    let outcomes = classify_files(db, &args.ids)?;
    let ids = valid_ids(&outcomes);
    let mutated = if untag {
        db.untag_files(&ids, tag.id)?
    } else {
        db.tag_files(&ids, tag.id)?
    };
    let mut extra = Map::new();
    extra.insert("action".into(), json!(if untag { "untag" } else { "tag" }));
    extra.insert("tag".into(), json!(tag));
    Ok(summarize(outcomes, mutated, extra))
}

fn albums_create(db: &Database, args: &AlbumCreateArgs) -> Result<Value, CliError> {
    let name = args.name.trim();
    if name.is_empty() {
        return Err(CliError::usage("album name must not be empty"));
    }
    if db
        .list_albums()?
        .iter()
        .any(|album| album.name.eq_ignore_ascii_case(name))
    {
        return Err(CliError::conflict(
            "already_exists",
            format!("an album named '{name}' already exists"),
        ));
    }
    let description = args
        .description
        .as_deref()
        .map(str::trim)
        .filter(|description| !description.is_empty());
    let album = db.create_album(name, description)?;
    Ok(json!({ "album": album }))
}

fn albums_rename(db: &Database, args: &AlbumRenameArgs) -> Result<Value, CliError> {
    let name = args.name.trim();
    if name.is_empty() {
        return Err(CliError::usage("album name must not be empty"));
    }
    let album = require_album(db, args.id)?;
    if db
        .list_albums()?
        .iter()
        .any(|other| other.id != album.id && other.name.eq_ignore_ascii_case(name))
    {
        return Err(CliError::conflict(
            "already_exists",
            format!("an album named '{name}' already exists"),
        ));
    }
    db.rename_album(args.id, name)?;
    let renamed = require_album(db, args.id)?;
    Ok(json!({ "album": renamed }))
}

fn albums_delete(db: &Database, args: &AlbumDeleteArgs) -> Result<Value, CliError> {
    let album = require_album(db, args.id)?;
    db.delete_album(args.id)?;
    Ok(json!({
        "deleted": true,
        "album_id": album.id,
        "name": album.name,
        "files_deleted": 0,
    }))
}

fn require_album(db: &Database, id: i64) -> Result<Album, CliError> {
    db.get_album(id)?
        .ok_or_else(|| CliError::not_found("album_not_found", format!("no album with id {id}")))
}

fn album_files(db: &Database, args: &AlbumFilesArgs, remove: bool) -> Result<Value, CliError> {
    let album = require_album(db, args.album_id)?;
    let mut outcomes = Vec::with_capacity(args.ids.len());
    for id in &args.ids {
        match db.get_file_by_id(*id)? {
            None => outcomes.push(ItemOutcome::failed(
                *id,
                "file_not_found",
                format!("no file with id {id}"),
            )),
            Some(file) if !remove && file.missing_at.is_some() => {
                outcomes.push(ItemOutcome::failed(
                    *id,
                    "file_missing",
                    format!("file {id} is missing and cannot be added to an album"),
                ))
            }
            Some(_) => outcomes.push(ItemOutcome::ok(*id)),
        }
    }
    let ids = valid_ids(&outcomes);
    let mutated = if remove {
        db.remove_files_from_album(album.id, &ids)?
    } else {
        db.add_files_to_album(album.id, &ids)?
    };
    let mut extra = Map::new();
    extra.insert(
        "action".into(),
        json!(if remove { "remove" } else { "add" }),
    );
    extra.insert("album".into(), json!(album));
    Ok(summarize(outcomes, mutated, extra))
}

fn rate(db: &Database, args: &RateArgs) -> Result<Value, CliError> {
    // `0` is the CLI convenience for clearing; storage stores `None`.
    let rating = if args.rating == 0 {
        None
    } else {
        Some(args.rating)
    };
    let outcomes = classify_files(db, &args.ids)?;
    let ids = valid_ids(&outcomes);
    let mutated = db.set_files_rating(&ids, rating)?;
    let mut extra = Map::new();
    extra.insert("rating".into(), json!(rating));
    Ok(summarize(outcomes, mutated, extra))
}

enum FlagKind {
    Favorite,
    Nsfw,
}

fn flag(db: &Database, args: &FlagArgs, kind: FlagKind) -> Result<Value, CliError> {
    let outcomes = classify_files(db, &args.ids)?;
    let ids = valid_ids(&outcomes);
    let mutated = match kind {
        FlagKind::Favorite => db.set_files_favorite(&ids, args.on)?,
        FlagKind::Nsfw => db.set_files_nsfw(&ids, args.on)?,
    };
    let mut extra = Map::new();
    match kind {
        FlagKind::Favorite => extra.insert("favorite".into(), json!(args.on)),
        FlagKind::Nsfw => extra.insert("nsfw".into(), json!(args.on)),
    };
    Ok(summarize(outcomes, mutated, extra))
}
