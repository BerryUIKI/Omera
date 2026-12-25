//! `omera-cli` — local CLI and stdio MCP access to an Omera library.

use std::process::ExitCode;

use serde_json::{json, Value};

use omera_cli::args::{self, Command, GlobalOptions};
use omera_cli::error::CliError;
use omera_cli::{commands, mcp};

const OUTPUT_SCHEMA_VERSION: u32 = 1;

fn main() -> ExitCode {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let exit = run(&argv);
    ExitCode::from(exit as u8)
}

fn run(argv: &[String]) -> i32 {
    let json_requested = argv.iter().any(|arg| arg == "--json");
    let mcp_invocation = argv.iter().any(|arg| arg == "mcp");
    let parsed = match args::parse(argv) {
        Ok(parsed) => parsed,
        Err(error) => {
            // stdout is the MCP protocol stream; keep even usage errors off it.
            emit_error(json_requested && !mcp_invocation, false, &error);
            return error.exit;
        }
    };

    match &parsed.command {
        Command::Help => {
            if parsed.global.json {
                let data = json!({ "help": args::HELP_TEXT });
                emit_success(&parsed.global, &data);
            } else {
                print!("{}", args::HELP_TEXT);
            }
            0
        }
        Command::Version => {
            if parsed.global.json {
                let data = json!({
                    "cli_version": env!("CARGO_PKG_VERSION"),
                    "app_version": env!("CARGO_PKG_VERSION"),
                });
                emit_success(&parsed.global, &data);
            } else {
                println!("omera-cli {}", env!("CARGO_PKG_VERSION"));
            }
            0
        }
        Command::Mcp(mcp_args) => match mcp::run(&parsed.global, mcp_args) {
            Ok(()) => 0,
            Err(error) => {
                // stdout is the MCP protocol stream; startup diagnostics go to stderr.
                eprintln!("error[{}]: {}", error.code, error.message);
                error.exit
            }
        },
        command => match commands::execute(&parsed.global, command) {
            Ok(data) => {
                if parsed.global.json {
                    emit_success(&parsed.global, &data);
                } else if !parsed.global.quiet {
                    emit_human(command, &data);
                }
                0
            }
            Err(error) => {
                emit_error(parsed.global.json, parsed.global.compact, &error);
                error.exit
            }
        },
    }
}

fn emit_success(global: &GlobalOptions, data: &Value) {
    let envelope = json!({
        "schema_version": OUTPUT_SCHEMA_VERSION,
        "ok": true,
        "data": data,
    });
    if global.json {
        if global.compact {
            println!("{}", serde_json::to_string(&envelope).unwrap_or_default());
        } else {
            println!(
                "{}",
                serde_json::to_string_pretty(&envelope).unwrap_or_default()
            );
        }
    } else if !global.quiet {
        emit_human(&Command::Help, data);
    }
}

fn emit_error(json: bool, compact: bool, error: &CliError) {
    if json {
        let envelope = json!({
            "schema_version": OUTPUT_SCHEMA_VERSION,
            "ok": false,
            "error": {
                "code": error.code,
                "message": error.message,
            },
        });
        if compact {
            println!("{}", serde_json::to_string(&envelope).unwrap_or_default());
        } else {
            println!(
                "{}",
                serde_json::to_string_pretty(&envelope).unwrap_or_default()
            );
        }
    } else {
        eprintln!("error[{}]: {}", error.code, error.message);
    }
}

fn emit_human(command: &Command, data: &Value) {
    match command {
        Command::Info => {
            if let Some(object) = data.as_object() {
                println!(
                    "library: {} ({})",
                    object
                        .get("database_path")
                        .and_then(Value::as_str)
                        .unwrap_or("?"),
                    object
                        .get("library_id")
                        .and_then(Value::as_str)
                        .unwrap_or("?")
                );
                println!(
                    "schema: {}  cli: {}",
                    object
                        .get("schema_version")
                        .and_then(Value::as_i64)
                        .unwrap_or(0),
                    object
                        .get("cli_version")
                        .and_then(Value::as_str)
                        .unwrap_or("?")
                );
                if let Some(counts) = object.get("counts") {
                    println!(
                        "files: {}  favorites: {}  nsfw: {}",
                        counts.get("total").and_then(Value::as_i64).unwrap_or(0),
                        counts.get("favorites").and_then(Value::as_i64).unwrap_or(0),
                        counts
                            .get("nsfw_total")
                            .and_then(Value::as_i64)
                            .unwrap_or(0)
                    );
                }
            }
        }
        Command::Search(_) => {
            if let Some(items) = data.get("items").and_then(Value::as_array) {
                for item in items {
                    println!(
                        "{}\t{}",
                        item.get("id").and_then(Value::as_i64).unwrap_or(0),
                        item.get("path").and_then(Value::as_str).unwrap_or("")
                    );
                }
            }
            println!(
                "total: {}  nsfw excluded: {}",
                data.get("total").and_then(Value::as_u64).unwrap_or(0),
                data.get("nsfw_excluded")
                    .and_then(Value::as_u64)
                    .unwrap_or(0)
            );
        }
        Command::Show(_) => print_files(data.get("files")),
        Command::Resolve(_) => print_files(data.get("matches")),
        Command::Folders => {
            if let Some(folders) = data.get("folders").and_then(Value::as_array) {
                for folder in folders {
                    println!(
                        "{}\t{}\t{}",
                        folder.get("id").and_then(Value::as_i64).unwrap_or(0),
                        folder.get("path").and_then(Value::as_str).unwrap_or(""),
                        folder.get("count").and_then(Value::as_i64).unwrap_or(0)
                    );
                }
            }
        }
        Command::Tags => {
            if let Some(tags) = data.get("tags").and_then(Value::as_array) {
                for tag in tags {
                    println!(
                        "{}\t{}\t{}",
                        tag.get("id").and_then(Value::as_i64).unwrap_or(0),
                        tag.get("name").and_then(Value::as_str).unwrap_or(""),
                        tag.get("count").and_then(Value::as_i64).unwrap_or(0)
                    );
                }
            }
        }
        Command::Albums => {
            if let Some(albums) = data.get("albums").and_then(Value::as_array) {
                for album in albums {
                    println!(
                        "{}\t{}\t{}",
                        album.get("id").and_then(Value::as_i64).unwrap_or(0),
                        album.get("name").and_then(Value::as_str).unwrap_or(""),
                        album.get("count").and_then(Value::as_i64).unwrap_or(0)
                    );
                }
            }
        }
        Command::Models => {
            if let Some(models) = data.get("checkpoint_models").and_then(Value::as_array) {
                for model in models {
                    println!(
                        "checkpoint\t{}\t{}",
                        model
                            .get("model_name")
                            .and_then(Value::as_str)
                            .unwrap_or(""),
                        model.get("count").and_then(Value::as_i64).unwrap_or(0)
                    );
                }
            }
            if let Some(models) = data.get("inference_models").and_then(Value::as_array) {
                for model in models {
                    println!(
                        "{}\t{}",
                        model.get("kind").and_then(Value::as_str).unwrap_or(""),
                        model.get("name").and_then(Value::as_str).unwrap_or("")
                    );
                }
            }
        }
        Command::LibrariesList => {
            if let Some(libraries) = data.get("libraries").and_then(Value::as_array) {
                for entry in libraries {
                    println!(
                        "{}\t{}\t{}",
                        entry.get("name").and_then(Value::as_str).unwrap_or(""),
                        entry
                            .get("library_id")
                            .and_then(Value::as_str)
                            .unwrap_or(""),
                        entry
                            .get("database_path")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                    );
                }
            }
        }
        Command::AssetsAvailability(_) => {
            if let Some(assets) = data.get("assets").and_then(Value::as_array) {
                for asset in assets {
                    println!(
                        "{}\t{}\t{}\t{}",
                        asset.get("file_id").and_then(Value::as_i64).unwrap_or(0),
                        asset
                            .get("availability")
                            .and_then(Value::as_str)
                            .unwrap_or(""),
                        asset
                            .get("storage_backend")
                            .and_then(Value::as_str)
                            .unwrap_or(""),
                        asset.get("path").and_then(Value::as_str).unwrap_or("")
                    );
                }
            }
        }
        Command::AssetsFetch(_) => {
            println!(
                "fetched: {}  already local: {}  failed: {}",
                data.get("fetched").and_then(Value::as_u64).unwrap_or(0),
                data.get("already_local")
                    .and_then(Value::as_u64)
                    .unwrap_or(0),
                data.get("failed").and_then(Value::as_u64).unwrap_or(0)
            );
            if let Some(items) = data.get("items").and_then(Value::as_array) {
                for item in items {
                    println!(
                        "{}\t{}\t{}",
                        item.get("file_id").and_then(Value::as_i64).unwrap_or(0),
                        item.get("status").and_then(Value::as_str).unwrap_or(""),
                        item.get("path").and_then(Value::as_str).unwrap_or("")
                    );
                }
            }
        }
        Command::AssetsHash(_) => {
            if let Some(job) = data.get("job") {
                println!(
                    "{}\t{}\thashed: {}  failed: {}",
                    job.get("id").and_then(Value::as_str).unwrap_or(""),
                    job.get("state").and_then(Value::as_str).unwrap_or(""),
                    job.get("result")
                        .and_then(|result| result.get("hashed"))
                        .and_then(Value::as_u64)
                        .unwrap_or(0),
                    job.get("result")
                        .and_then(|result| result.get("failed"))
                        .and_then(Value::as_u64)
                        .unwrap_or(0)
                );
            }
        }
        Command::FindDuplicates(_) => {
            println!(
                "groups: {}  unhashed: {}  nsfw excluded: {}",
                data.get("total_groups")
                    .and_then(Value::as_u64)
                    .unwrap_or(0),
                data.get("unhashed_count")
                    .and_then(Value::as_u64)
                    .unwrap_or(0),
                data.get("nsfw_excluded")
                    .and_then(Value::as_u64)
                    .unwrap_or(0)
            );
            if let Some(groups) = data.get("groups").and_then(Value::as_array) {
                for group in groups {
                    println!(
                        "{}\t{} files",
                        group
                            .get("content_sha256")
                            .and_then(Value::as_str)
                            .unwrap_or(""),
                        group.get("file_count").and_then(Value::as_u64).unwrap_or(0)
                    );
                }
            }
        }
        Command::FoldersRemap(_) => {
            println!(
                "{}\t{}\tremapped {} of {} files ({} present, {} missing)",
                data.get("root_id").and_then(Value::as_str).unwrap_or(""),
                data.get("new_path").and_then(Value::as_str).unwrap_or(""),
                data.get("files_remapped")
                    .and_then(Value::as_u64)
                    .unwrap_or(0),
                data.get("files_total").and_then(Value::as_u64).unwrap_or(0),
                data.get("files_present")
                    .and_then(Value::as_u64)
                    .unwrap_or(0),
                data.get("files_missing")
                    .and_then(Value::as_u64)
                    .unwrap_or(0)
            );
        }
        Command::RelationsAdd(_) | Command::RelationsRemove(_) => {
            println!(
                "{}\t{}\t{}\t{}",
                data.get("removed")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                data.get("relation_id")
                    .and_then(Value::as_i64)
                    .map(|value| value.to_string())
                    .or_else(|| data
                        .get("relation")
                        .and_then(|relation| relation.get("id"))
                        .and_then(Value::as_i64)
                        .map(|value| value.to_string()))
                    .unwrap_or_default(),
                data.get("kind").and_then(Value::as_str).unwrap_or(""),
                data.get("note").and_then(Value::as_str).unwrap_or("")
            );
        }
        Command::RelationsList(_) => {
            if let Some(relations) = data.get("relations").and_then(Value::as_array) {
                for relation in relations {
                    println!(
                        "{}\t{}\t{}\t{}",
                        relation.get("id").and_then(Value::as_i64).unwrap_or(0),
                        relation.get("kind").and_then(Value::as_str).unwrap_or(""),
                        relation
                            .get("from_asset_id")
                            .and_then(Value::as_str)
                            .unwrap_or(""),
                        relation
                            .get("to_asset_id")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                    );
                }
            }
        }
        Command::Related(_) => {
            if let Some(members) = data.get("members").and_then(Value::as_array) {
                for member in members {
                    println!(
                        "stack\t{}\t{}",
                        member.get("id").and_then(Value::as_i64).unwrap_or(0),
                        member.get("path").and_then(Value::as_str).unwrap_or("")
                    );
                }
            }
            if let Some(relations) = data.get("relations").and_then(Value::as_array) {
                for relation in relations {
                    println!(
                        "relation\t{}\t{}\t{}\t{}",
                        relation.get("id").and_then(Value::as_i64).unwrap_or(0),
                        relation.get("kind").and_then(Value::as_str).unwrap_or(""),
                        relation
                            .get("direction")
                            .and_then(Value::as_str)
                            .unwrap_or(""),
                        relation.get("file_id").and_then(Value::as_i64).unwrap_or(0)
                    );
                }
            }
        }
        Command::VersionsList(_) => {
            if let Some(versions) = data.get("versions").and_then(Value::as_array) {
                for version in versions {
                    println!(
                        "{}\t{}\t{}\t{}",
                        version.get("file_id").and_then(Value::as_i64).unwrap_or(0),
                        if version
                            .get("is_final")
                            .and_then(Value::as_bool)
                            .unwrap_or(false)
                        {
                            "final"
                        } else {
                            ""
                        },
                        if version
                            .get("is_current")
                            .and_then(Value::as_bool)
                            .unwrap_or(false)
                        {
                            "current"
                        } else {
                            ""
                        },
                        version.get("label").and_then(Value::as_str).unwrap_or("")
                    );
                }
            }
        }
        Command::VersionsAdd(_)
        | Command::VersionsFinal(_)
        | Command::VersionsUnmark(_)
        | Command::VersionsRemove(_) => {
            println!("{}", serde_json::to_string_pretty(data).unwrap_or_default());
        }
        Command::ProjectsList => {
            if let Some(projects) = data.get("projects").and_then(Value::as_array) {
                for project in projects {
                    println!(
                        "{}\t{}\t{}\t{}",
                        project
                            .get("project_id")
                            .and_then(Value::as_str)
                            .unwrap_or(""),
                        project.get("kind").and_then(Value::as_str).unwrap_or(""),
                        project.get("name").and_then(Value::as_str).unwrap_or(""),
                        project
                            .get("relative_dir")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                    );
                }
            }
        }
        Command::ProjectShow(_) => {
            println!(
                "{}\t{}\t{} members",
                data.get("project_id").and_then(Value::as_str).unwrap_or(""),
                data.get("name").and_then(Value::as_str).unwrap_or(""),
                data.get("member_count")
                    .and_then(Value::as_u64)
                    .unwrap_or(0)
            );
            if let Some(members) = data.get("members").and_then(Value::as_array) {
                for member in members {
                    println!(
                        "{}\t{}\t{}",
                        member.get("role").and_then(Value::as_str).unwrap_or(""),
                        member
                            .get("relative_path")
                            .and_then(Value::as_str)
                            .unwrap_or(""),
                        member.get("path").and_then(Value::as_str).unwrap_or("")
                    );
                }
            }
        }
        Command::TaxonomyList(_) => {
            println!(
                "character: {}  costume: {}  expression: {}  action: {}  style: {}",
                data.get("character").and_then(Value::as_str).unwrap_or(""),
                data.get("costume").and_then(Value::as_str).unwrap_or(""),
                data.get("expression").and_then(Value::as_str).unwrap_or(""),
                data.get("action").and_then(Value::as_str).unwrap_or(""),
                data.get("style").and_then(Value::as_str).unwrap_or("")
            );
        }
        Command::TaxonomyValues(_) => {
            if let Some(values) = data.get("values").and_then(Value::as_array) {
                for value in values {
                    println!(
                        "{}\t{}\t{}",
                        value.get("dimension").and_then(Value::as_str).unwrap_or(""),
                        value.get("value").and_then(Value::as_str).unwrap_or(""),
                        value.get("count").and_then(Value::as_i64).unwrap_or(0)
                    );
                }
            }
        }
        Command::TaxonomySet(_) | Command::TaxonomyClear(_) => {
            println!(
                "matched: {}  succeeded: {}  failed: {}  changed: {}",
                data.get("matched").and_then(Value::as_u64).unwrap_or(0),
                data.get("succeeded").and_then(Value::as_u64).unwrap_or(0),
                data.get("failed").and_then(Value::as_u64).unwrap_or(0),
                data.get("changed").and_then(Value::as_u64).unwrap_or(0)
            );
        }
        Command::MetadataImport(_) => {
            println!(
                "records: {}  matched: {}  imported: {}  skipped: {}  unmatched: {}  ambiguous: {}",
                data.get("records").and_then(Value::as_u64).unwrap_or(0),
                data.get("matched").and_then(Value::as_u64).unwrap_or(0),
                data.get("imported").and_then(Value::as_u64).unwrap_or(0),
                data.get("skipped_existing")
                    .and_then(Value::as_u64)
                    .unwrap_or(0),
                data.get("unmatched").and_then(Value::as_u64).unwrap_or(0),
                data.get("ambiguous").and_then(Value::as_u64).unwrap_or(0)
            );
        }
        Command::Compare(_) | Command::VersionsCompare(_) => {
            println!(
                "all_equal: {}  differences: {}",
                data.get("all_equal")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                data.get("differences")
                    .and_then(Value::as_object)
                    .map(|object| object.len())
                    .unwrap_or(0)
            );
        }
        Command::Recover(_) => {
            println!(
                "reconciled: {}  finalized: {}  rolled forward: {}  unresolved: {}",
                data.get("reconciled").and_then(Value::as_u64).unwrap_or(0),
                data.get("finalized").and_then(Value::as_u64).unwrap_or(0),
                data.get("rolled_forward")
                    .and_then(Value::as_u64)
                    .unwrap_or(0),
                data.get("unresolved").and_then(Value::as_u64).unwrap_or(0)
            );
            if let Some(items) = data.get("items").and_then(Value::as_array) {
                for item in items {
                    println!(
                        "{}\t{}\t{}\t{}",
                        item.get("journal_id").and_then(Value::as_i64).unwrap_or(0),
                        item.get("operation").and_then(Value::as_str).unwrap_or(""),
                        item.get("state").and_then(Value::as_str).unwrap_or(""),
                        item.get("path").and_then(Value::as_str).unwrap_or("")
                    );
                }
            }
        }
        Command::Thumbnail(_) => {
            println!(
                "{}\t{}x{}\t{} bytes\t{}",
                data.get("out").and_then(Value::as_str).unwrap_or(""),
                data.get("width").and_then(Value::as_u64).unwrap_or(0),
                data.get("height").and_then(Value::as_u64).unwrap_or(0),
                data.get("bytes").and_then(Value::as_u64).unwrap_or(0),
                data.get("mime_type").and_then(Value::as_str).unwrap_or("")
            );
        }
        Command::ContactSheet(_) => {
            println!(
                "{}\t{}x{}\t{} bytes\t{}x{} grid",
                data.get("out").and_then(Value::as_str).unwrap_or(""),
                data.get("width").and_then(Value::as_u64).unwrap_or(0),
                data.get("height").and_then(Value::as_u64).unwrap_or(0),
                data.get("bytes").and_then(Value::as_u64).unwrap_or(0),
                data.get("columns").and_then(Value::as_u64).unwrap_or(0),
                data.get("rows").and_then(Value::as_u64).unwrap_or(0)
            );
            if let Some(items) = data.get("items").and_then(Value::as_array) {
                for item in items {
                    println!(
                        "{}\t{}\t{}",
                        item.get("index").and_then(Value::as_u64).unwrap_or(0),
                        item.get("file_id").and_then(Value::as_i64).unwrap_or(0),
                        item.get("label").and_then(Value::as_str).unwrap_or("")
                    );
                }
            }
        }
        _ => {
            println!("{}", serde_json::to_string_pretty(data).unwrap_or_default());
        }
    }
}

fn print_files(files: Option<&Value>) {
    if let Some(files) = files.and_then(Value::as_array) {
        for file in files {
            println!(
                "{}\t{}",
                file.get("id").and_then(Value::as_i64).unwrap_or(0),
                file.get("path").and_then(Value::as_str).unwrap_or("")
            );
        }
    }
}
