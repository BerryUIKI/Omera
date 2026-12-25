//! Content-hash backfill and duplicate discovery shared by CLI and MCP.
//!
//! `assets hash` hashes unhashed (or explicitly selected) assets into
//! `content_sha256` through a persisted, resumable `hash` job.
//! `find-duplicates` and MCP `find_duplicates` group present files by that
//! hash and report unhashed files separately.

use std::collections::HashMap;

use omera_storage::Database;
use serde_json::{json, Value};

use crate::args::{AssetsHashArgs, GlobalOptions};
use crate::commands;
use crate::error::CliError;
use crate::jobs as cli_jobs;

const MAX_DUPLICATE_GROUP_FILES: usize = 100;
const MAX_UNHASHED_IDS: usize = 100;
const DEFAULT_HASH_LIMIT: usize = 200;
const MAX_HASH_LIMIT: usize = 10_000;

/// Submit a `hash` job for the requested ids or a bounded unhashed batch.
pub fn run_assets_hash(global: &GlobalOptions, args: &AssetsHashArgs) -> Result<Value, CliError> {
    if global.read_only {
        return Err(CliError::refused(
            "read_only",
            "assets hash is refused with --read-only",
        ));
    }
    let limit = args.limit.unwrap_or(DEFAULT_HASH_LIMIT);
    if limit == 0 || limit > MAX_HASH_LIMIT {
        return Err(CliError::usage(format!(
            "--limit must be between 1 and {MAX_HASH_LIMIT}"
        )));
    }
    let params = if args.ids.is_empty() {
        json!({ "limit": limit })
    } else {
        json!({ "file_ids": args.ids, "limit": limit })
    };
    cli_jobs::submit_job(global, "hash", params, args.detach)
}

/// Group present files by stored `content_sha256`, honoring the CLI NSFW
/// default and bounded group/unhashed caps.
pub fn find_duplicates_value(
    db: &Database,
    include_nsfw: bool,
    limit: usize,
) -> Result<Value, CliError> {
    let states = db.list_present_file_hash_states()?;
    let mut nsfw_excluded = 0usize;
    let mut by_hash: HashMap<String, Vec<i64>> = HashMap::new();
    let mut unhashed_ids = Vec::new();
    for row in states {
        if row.is_nsfw && !include_nsfw {
            nsfw_excluded += 1;
            continue;
        }
        match row.content_hash.filter(|hash| !hash.trim().is_empty()) {
            Some(hash) => by_hash.entry(hash).or_default().push(row.file_id),
            None => unhashed_ids.push(row.file_id),
        }
    }

    let mut groups: Vec<(String, Vec<i64>)> = by_hash
        .into_iter()
        .filter(|(_, ids)| ids.len() > 1)
        .collect();
    groups.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then_with(|| a.0.cmp(&b.0)));

    let total_groups = groups.len();
    let groups_truncated = total_groups > limit;
    let unhashed_count = unhashed_ids.len();
    let unhashed_truncated = unhashed_count > MAX_UNHASHED_IDS;
    unhashed_ids.truncate(MAX_UNHASHED_IDS);

    let mut group_values = Vec::new();
    for (hash, ids) in groups.into_iter().take(limit) {
        let file_count = ids.len();
        let files_truncated = file_count > MAX_DUPLICATE_GROUP_FILES;
        let mut files = Vec::with_capacity(file_count.min(MAX_DUPLICATE_GROUP_FILES));
        for id in ids.iter().take(MAX_DUPLICATE_GROUP_FILES) {
            if let Some(file) = db.get_file_by_id(*id)? {
                files.push(file);
            }
        }
        let files = commands::build_dtos(db, files, false)?;
        group_values.push(json!({
            "content_sha256": hash,
            "file_count": file_count,
            "files": files,
            "files_truncated": files_truncated,
        }));
    }

    Ok(json!({
        "groups": group_values,
        "total_groups": total_groups,
        "groups_truncated": groups_truncated,
        "unhashed_file_ids": unhashed_ids,
        "unhashed_count": unhashed_count,
        "unhashed_truncated": unhashed_truncated,
        "nsfw_excluded": nsfw_excluded,
    }))
}
