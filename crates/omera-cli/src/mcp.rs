//! Local stdio MCP server (`omera-cli mcp`).
//!
//! Speaks newline-delimited JSON-RPC 2.0 on stdout and writes diagnostics only
//! to stderr. The library resolved at startup is pinned for the whole session;
//! only explicitly permitted tools are listed and callable.

use std::collections::HashMap;
use std::io::{self, BufRead, Write};
use std::path::PathBuf;

use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine as _;
use omera_domain::{FileSortField, PageCursor, SortDirection, TransformSpec};
use omera_storage::jobs::{self as storage_jobs, JobRecord};
use omera_storage::{Database, DatabaseError};
use serde_json::{json, Map, Value};

use crate::args::{
    parse_export_format, parse_manifest_format, parse_metadata_policy, parse_privacy_mode,
    parse_sidecar_mode, parse_transform_format, AddFolderArgs, AlbumCreateArgs, AlbumDeleteArgs,
    AlbumFilesArgs, AlbumRenameArgs, AssetsIdArgs, AutotagArgs, Command, CullArgs,
    EmbeddingsIndexArgs, EmbeddingsStatusArgs, ExportArgs, ExportManifestArgs, FlagArgs,
    GlobalOptions, ImportArgs, JobsListArgs, JobsStatusArgs, McpArgs, ModelsDownloadArgs, MoveArgs,
    ProjectShowArgs, RateArgs, RelatedArgs, RelationAddArgs, RelationRemoveArgs, ResolveArgs,
    SearchArgs, ShowArgs, SimilarArgs, StatsArgs, TagFilesArgs, TaxonomyClearArgs,
    TaxonomyListArgs, TaxonomySetArgs, TaxonomyValuesArgs, TransformArgs, TrashArgs,
    VersionAddArgs, VersionTargetArgs, VersionsListArgs, DEFAULT_EXPORT_TEMPLATE, DEFAULT_LIMIT,
    MAX_ITEMS_PER_CALL, MAX_LIMIT, MAX_MANIFEST_IDS,
};
use crate::commands;
use crate::error::CliError;
use crate::inference;
use crate::jobs as cli_jobs;
use crate::library::{is_active_selector, library_id, resolve, resolve_selector_path};
use crate::output_ops::{self, RunMode};
use crate::permissions::{missing_permissions_text, Permission, PermissionSet};
use crate::preview::{
    self, PreviewFormat, DEFAULT_CONTACT_SHEET_COLUMNS, DEFAULT_CONTACT_SHEET_EDGE,
    DEFAULT_THUMBNAIL_EDGE, MAX_CONTACT_SHEET_COLUMNS, MAX_CONTACT_SHEET_EDGE,
    MAX_CONTACT_SHEET_IMAGES, MAX_THUMBNAIL_EDGE, MIN_CONTACT_SHEET_EDGE, MIN_THUMBNAIL_EDGE,
};

pub const DEFAULT_PROTOCOL_VERSION: &str = "2025-06-18";
pub const PROTOCOL_VERSIONS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];

const MAX_GET_FILES: usize = 100;
const MAX_COMPARE_FILES: usize = 10;
const MAX_DUPLICATE_GROUP_FILES: usize = 100;
const MAX_UNHASHED_IDS: usize = 100;

const JSONRPC_PARSE_ERROR: i64 = -32700;
const JSONRPC_INVALID_REQUEST: i64 = -32600;
const JSONRPC_METHOD_NOT_FOUND: i64 = -32601;
const JSONRPC_INVALID_PARAMS: i64 = -32602;

type JsonToolHandler = fn(&ServerState, &ToolArgs) -> Result<Value, ToolError>;
type ImageToolHandler = fn(&ServerState, &ToolArgs) -> Result<ImageToolResponse, ToolError>;
type ConditionalPermissionFn = fn(&ToolArgs) -> Result<Vec<Permission>, ToolError>;

enum ToolHandler {
    Json(JsonToolHandler),
    Image(ImageToolHandler),
}

struct ImageToolResponse {
    metadata: Value,
    images: Vec<EncodedImage>,
}

struct EncodedImage {
    bytes: Vec<u8>,
    mime_type: &'static str,
}

#[derive(Debug)]
enum ToolError {
    InvalidParams(String),
    Domain(CliError),
}

impl From<CliError> for ToolError {
    fn from(error: CliError) -> Self {
        ToolError::Domain(error)
    }
}

impl From<DatabaseError> for ToolError {
    fn from(error: DatabaseError) -> Self {
        ToolError::Domain(error.into())
    }
}

struct ProtocolError {
    code: i64,
    message: String,
}

impl ProtocolError {
    fn invalid_params(message: impl Into<String>) -> Self {
        Self {
            code: JSONRPC_INVALID_PARAMS,
            message: message.into(),
        }
    }
}

enum CallError {
    Protocol(ProtocolError),
    Tool(CliError),
}

impl From<ToolError> for CallError {
    fn from(error: ToolError) -> Self {
        match error {
            ToolError::InvalidParams(message) => {
                CallError::Protocol(ProtocolError::invalid_params(message))
            }
            ToolError::Domain(error) => CallError::Tool(error),
        }
    }
}

struct ToolSpec {
    name: &'static str,
    description: &'static str,
    base_permissions: &'static [Permission],
    conditional_permissions: Option<ConditionalPermissionFn>,
    read_only: bool,
    destructive: bool,
    input_schema: fn() -> Value,
    handler: ToolHandler,
}

impl ToolSpec {
    fn annotation_json(&self) -> Value {
        json!({
            "readOnlyHint": self.read_only,
            "destructiveHint": self.destructive,
        })
    }

    fn definition_json(&self) -> Value {
        json!({
            "name": self.name,
            "description": self.description,
            "inputSchema": (self.input_schema)(),
            "annotations": self.annotation_json(),
        })
    }
}

#[derive(Debug, Clone)]
struct LibraryHandle {
    library_id: String,
    database_path: PathBuf,
    data_dir: PathBuf,
    aliases: Vec<String>,
    name: Option<String>,
}

#[derive(Debug, Clone)]
struct ServerState {
    global: GlobalOptions,
    library_id: String,
    data_dir: PathBuf,
    permissions: PermissionSet,
    allowed_libraries: Vec<LibraryHandle>,
}

impl ServerState {
    fn start(global: &GlobalOptions, mcp_args: &McpArgs) -> Result<Self, CliError> {
        let resolved = resolve(global)?;
        let db = resolved.open_read_only()?;
        let pinned_library_id = library_id(&db);
        let data_dir = resolved.data_dir.clone();
        drop(db);

        let registry_entries = omera_storage::library_registry::list(&data_dir).unwrap_or_default();
        let mut primary_aliases = vec![
            "active".to_string(),
            "default".to_string(),
            pinned_library_id.clone(),
        ];
        for entry in &registry_entries {
            if entry.library_id == pinned_library_id
                && !primary_aliases
                    .iter()
                    .any(|alias| alias.eq_ignore_ascii_case(&entry.name))
            {
                primary_aliases.push(entry.name.clone());
            }
        }
        let primary_handle = LibraryHandle {
            library_id: pinned_library_id.clone(),
            database_path: resolved.db_path.clone(),
            data_dir: data_dir.clone(),
            aliases: primary_aliases,
            name: registry_entries
                .iter()
                .find(|entry| entry.library_id == pinned_library_id)
                .map(|entry| entry.name.clone())
                .or_else(|| Some("active".to_string())),
        };
        let mut allowed_libraries = vec![primary_handle];

        for selector in &mcp_args.allowed_libraries {
            if is_active_selector(selector) {
                continue;
            }
            let path = resolve_selector_path(&data_dir, selector)?;
            let db = Database::open_read_only(&path)?;
            let id = library_id(&db);
            drop(db);
            let registry_name = registry_entries
                .iter()
                .find(|entry| {
                    entry.name.eq_ignore_ascii_case(selector)
                        || entry.library_id.eq_ignore_ascii_case(selector)
                        || entry.library_id == id
                })
                .map(|entry| entry.name.clone());
            if let Some(existing) = allowed_libraries.iter_mut().find(|handle| {
                handle.library_id == id
                    || handle
                        .database_path
                        .to_string_lossy()
                        .eq_ignore_ascii_case(&path.to_string_lossy())
            }) {
                if existing.library_id != id {
                    return Err(CliError::refused(
                        "library_not_allowed",
                        format!(
                            "library selector '{selector}' resolves to a different library id than the library at {}",
                            existing.database_path.display()
                        ),
                    ));
                }
                for alias in [selector.as_str()]
                    .into_iter()
                    .chain(registry_name.as_deref())
                {
                    if !existing
                        .aliases
                        .iter()
                        .any(|current| current.eq_ignore_ascii_case(alias))
                    {
                        existing.aliases.push(alias.to_string());
                    }
                }
                continue;
            }
            let mut aliases = vec![selector.clone(), id.clone()];
            if let Some(name) = &registry_name {
                if !aliases.iter().any(|alias| alias.eq_ignore_ascii_case(name)) {
                    aliases.push(name.clone());
                }
            }
            allowed_libraries.push(LibraryHandle {
                library_id: id,
                database_path: path,
                data_dir: data_dir.clone(),
                aliases,
                name: registry_name.or_else(|| Some(selector.clone())),
            });
        }

        let mut pinned_global = global.clone();
        pinned_global.library = Some(pinned_library_id.clone());
        pinned_global.json = false;
        pinned_global.quiet = true;

        let permissions = if global.read_only {
            PermissionSet::read_only()
        } else {
            PermissionSet::from_requested(&mcp_args.requested_permissions)
        };

        Ok(Self {
            global: pinned_global,
            library_id: pinned_library_id,
            data_dir,
            permissions,
            allowed_libraries,
        })
    }

    fn find_allowed_handle(&self, selector: Option<&str>) -> Result<&LibraryHandle, ToolError> {
        let Some(selector) = selector else {
            return self.allowed_libraries.first().ok_or_else(|| {
                ToolError::Domain(CliError::refused(
                    "library_not_allowed",
                    "this MCP server has no allowed library",
                ))
            });
        };
        let selector = selector.trim();
        if selector.is_empty() {
            return Err(ToolError::Domain(CliError::refused(
                "library_not_allowed",
                "library selector must not be empty",
            )));
        }
        if is_active_selector(selector) {
            return self.allowed_libraries.first().ok_or_else(|| {
                ToolError::Domain(CliError::refused(
                    "library_not_allowed",
                    "this MCP server has no allowed library",
                ))
            });
        }
        self.allowed_libraries
            .iter()
            .find(|handle| {
                handle.library_id.eq_ignore_ascii_case(selector)
                    || handle
                        .aliases
                        .iter()
                        .any(|alias| alias.eq_ignore_ascii_case(selector))
            })
            .ok_or_else(|| {
                ToolError::Domain(CliError::refused(
                    "library_not_allowed",
                    format!("library '{selector}' is not in this server's allowed library set"),
                ))
            })
    }

    fn scoped_for_args(&self, args: &ToolArgs) -> Result<ServerState, ToolError> {
        let selector = args.optional_string("library")?;
        let handle = self.find_allowed_handle(selector.as_deref())?;
        let mut global = self.global.clone();
        if !handle.database_path.as_os_str().is_empty() {
            global.db = Some(handle.database_path.clone());
        }
        if !handle.data_dir.as_os_str().is_empty() {
            global.data_dir = Some(handle.data_dir.clone());
        }
        global.library = Some(handle.library_id.clone());
        global.json = false;
        global.quiet = true;
        Ok(ServerState {
            global,
            library_id: handle.library_id.clone(),
            data_dir: handle.data_dir.clone(),
            permissions: self.permissions.clone(),
            allowed_libraries: self.allowed_libraries.clone(),
        })
    }

    fn open_pinned_db(&self) -> Result<Database, CliError> {
        let resolved = resolve(&self.global)?;
        let db = resolved.open_read_only()?;
        let current = library_id(&db);
        if current != self.library_id {
            return Err(CliError::refused(
                "library_not_allowed",
                format!(
                    "the pinned library '{}' changed in {} (now '{}'); restart the MCP server",
                    self.library_id,
                    resolved.db_path.display(),
                    current
                ),
            ));
        }
        Ok(db)
    }

    fn open_pinned_write_db(&self) -> Result<Database, CliError> {
        let resolved = resolve(&self.global)?;
        let db = Database::open_read_write(&resolved.db_path)?;
        let current = library_id(&db);
        if current != self.library_id {
            return Err(CliError::refused(
                "library_not_allowed",
                format!(
                    "the pinned library '{}' changed in {} (now '{}'); restart the MCP server",
                    self.library_id,
                    resolved.db_path.display(),
                    current
                ),
            ));
        }
        Ok(db)
    }

    fn allowed_tools(&self) -> Vec<&'static str> {
        TOOLS
            .iter()
            .filter(|spec| self.permissions.allows_all(spec.base_permissions))
            .map(|spec| spec.name)
            .collect()
    }

    fn serve<R: BufRead, W: Write>(&self, input: &mut R, output: &mut W) -> io::Result<()> {
        let mut line = String::new();
        loop {
            line.clear();
            let read = input.read_line(&mut line)?;
            if read == 0 {
                break;
            }
            if line.trim().is_empty() {
                continue;
            }
            if let Some(response) = self.handle_line(line.trim()) {
                let serialized = serde_json::to_string(&response)
                    .map_err(|error| io::Error::other(error.to_string()))?;
                output.write_all(serialized.as_bytes())?;
                output.write_all(b"\n")?;
                output.flush()?;
            }
        }
        Ok(())
    }

    fn handle_line(&self, line: &str) -> Option<Value> {
        let message = match serde_json::from_str::<Value>(line) {
            Ok(message) => message,
            Err(error) => {
                return Some(error_response(
                    Value::Null,
                    JSONRPC_PARSE_ERROR,
                    format!("Parse error: {error}"),
                ))
            }
        };
        self.handle_message(message, TOOLS)
    }

    fn handle_message(&self, message: Value, registry: &[ToolSpec]) -> Option<Value> {
        let Some(object) = message.as_object() else {
            return Some(error_response(
                Value::Null,
                JSONRPC_INVALID_REQUEST,
                "Invalid Request: expected a JSON object",
            ));
        };

        // Notifications (no id) never produce a response.
        let id = object.get("id").cloned()?;
        if id.is_array() || id.is_object() {
            return Some(error_response(
                Value::Null,
                JSONRPC_INVALID_REQUEST,
                "Invalid Request: id must be a string, number or null",
            ));
        }

        if object.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
            return Some(error_response(
                id,
                JSONRPC_INVALID_REQUEST,
                "Invalid Request: jsonrpc must be \"2.0\"",
            ));
        }
        let Some(method) = object.get("method").and_then(Value::as_str) else {
            return Some(error_response(
                id,
                JSONRPC_INVALID_REQUEST,
                "Invalid Request: method must be a string",
            ));
        };

        let params = object.get("params").cloned().unwrap_or(Value::Null);

        let result = match method {
            "initialize" => self.initialize(&params),
            "ping" => Ok(json!({})),
            "notifications/initialized" => Ok(json!({})),
            "tools/list" => Ok(list_tools_result(registry, &self.permissions)),
            "tools/call" => self.tools_call(registry, &params),
            _ => Err(ProtocolError {
                code: JSONRPC_METHOD_NOT_FOUND,
                message: format!("Method not found: {method}"),
            }),
        };

        Some(match result {
            Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
            Err(error) => error_response(id, error.code, error.message),
        })
    }

    fn initialize(&self, params: &Value) -> Result<Value, ProtocolError> {
        if !params.is_null() && !params.is_object() {
            return Err(ProtocolError::invalid_params(
                "initialize params must be an object",
            ));
        }
        let requested = params
            .get("protocolVersion")
            .and_then(Value::as_str)
            .unwrap_or(DEFAULT_PROTOCOL_VERSION);
        let protocol_version = if PROTOCOL_VERSIONS.contains(&requested) {
            requested
        } else {
            DEFAULT_PROTOCOL_VERSION
        };
        Ok(json!({
            "protocolVersion": protocol_version,
            "capabilities": { "tools": { "listChanged": false } },
            "serverInfo": {
                "name": "omera-cli",
                "title": "Omera local asset library",
                "version": env!("CARGO_PKG_VERSION"),
            },
            "instructions": "Catalog and search a pinned local Omera asset library. Read-only tools are exposed by default; enable additional capabilities with --allow. NSFW items are excluded unless include_nsfw is true.",
        }))
    }

    fn tools_call(&self, registry: &[ToolSpec], params: &Value) -> Result<Value, ProtocolError> {
        let Some(params) = params.as_object() else {
            return Err(ProtocolError::invalid_params(
                "tools/call params must be an object",
            ));
        };
        let Some(name) = params.get("name").and_then(Value::as_str) else {
            return Err(ProtocolError::invalid_params(
                "tools/call params.name must be a string",
            ));
        };
        let empty = Map::new();
        let arguments = match params.get("arguments") {
            None | Some(Value::Null) => &empty,
            Some(Value::Object(arguments)) => arguments,
            Some(_) => {
                return Err(ProtocolError::invalid_params(
                    "tools/call params.arguments must be an object",
                ))
            }
        };

        match dispatch_tool_call(registry, self, name, arguments.clone()) {
            Ok(result) => Ok(result),
            Err(CallError::Protocol(error)) => Err(error),
            Err(CallError::Tool(error)) => Ok(tool_error_result(&error)),
        }
    }
}

/// Entry point for `omera-cli mcp`.
pub fn run(global: &GlobalOptions, mcp_args: &McpArgs) -> Result<(), CliError> {
    let state = ServerState::start(global, mcp_args)?;
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut input = stdin.lock();
    let mut output = stdout.lock();
    state
        .serve(&mut input, &mut output)
        .map_err(|error| CliError::domain("io_error", error.to_string()))
}

fn dispatch_tool_call(
    registry: &[ToolSpec],
    state: &ServerState,
    name: &str,
    arguments: Map<String, Value>,
) -> Result<Value, CallError> {
    let Some(spec) = registry.iter().find(|spec| spec.name == name) else {
        return Err(CallError::Protocol(ProtocolError::invalid_params(format!(
            "Unknown tool: '{name}'"
        ))));
    };

    let missing = state.permissions.missing(spec.base_permissions);
    if !missing.is_empty() {
        return Err(CallError::Tool(CliError::refused(
            "permission_denied",
            format!(
                "tool '{name}' requires permission(s): {}; this server was started without {}",
                missing_permissions_text(spec.base_permissions),
                missing_permissions_text(&missing)
            ),
        )));
    }

    let args = ToolArgs { raw: arguments };
    let scoped = state.scoped_for_args(&args)?;
    let state = &scoped;

    if let Some(conditional) = spec.conditional_permissions {
        let required = conditional(&args)?;
        let missing = state.permissions.missing(&required);
        if !missing.is_empty() {
            return Err(CallError::Tool(CliError::refused(
                "permission_denied",
                format!(
                    "tool '{name}' for these arguments requires permission(s): {}; this server was started without {}",
                    missing_permissions_text(&required),
                    missing_permissions_text(&missing)
                ),
            )));
        }
    }

    let response = match spec.handler {
        ToolHandler::Json(handler) => tool_success_result((handler)(state, &args)?, &[]),
        ToolHandler::Image(handler) => {
            let output = (handler)(state, &args)?;
            tool_success_result(output.metadata, &output.images)
        }
    };
    Ok(response)
}

fn list_tools_result(registry: &[ToolSpec], permissions: &PermissionSet) -> Value {
    let tools: Vec<Value> = registry
        .iter()
        .filter(|spec| permissions.allows_all(spec.base_permissions))
        .map(ToolSpec::definition_json)
        .collect();
    json!({ "tools": tools })
}

fn tool_success_result(data: Value, images: &[EncodedImage]) -> Value {
    let text = serde_json::to_string(&data).unwrap_or_else(|_| "{}".to_string());
    let mut content = vec![json!({ "type": "text", "text": text })];
    for image in images {
        content.push(json!({
            "type": "image",
            "data": BASE64_STANDARD.encode(&image.bytes),
            "mimeType": image.mime_type,
        }));
    }
    json!({
        "content": content,
        "structuredContent": data,
    })
}

fn tool_error_result(error: &CliError) -> Value {
    let envelope = json!({
        "schema_version": 1,
        "ok": false,
        "error": {
            "code": error.code,
            "message": error.message,
        },
    });
    json!({
        "content": [{ "type": "text", "text": envelope.to_string() }],
        "isError": true,
    })
}

fn error_response(id: Value, code: i64, message: impl Into<String>) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message.into(),
        },
    })
}

struct ToolArgs {
    raw: Map<String, Value>,
}

impl ToolArgs {
    fn check_allowed(&self, allowed: &[&str]) -> Result<(), ToolError> {
        for key in self.raw.keys() {
            if key != "library" && !allowed.contains(&key.as_str()) {
                return Err(ToolError::InvalidParams(format!(
                    "unknown argument '{key}'"
                )));
            }
        }
        Ok(())
    }

    fn optional_string(&self, key: &str) -> Result<Option<String>, ToolError> {
        match self.raw.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(value)) => Ok(Some(value.clone())),
            Some(_) => Err(ToolError::InvalidParams(format!(
                "'{key}' must be a string"
            ))),
        }
    }

    fn required_string(&self, key: &str) -> Result<String, ToolError> {
        self.optional_string(key)?
            .ok_or_else(|| ToolError::InvalidParams(format!("missing required argument '{key}'")))
    }

    fn optional_bool(&self, key: &str) -> Result<Option<bool>, ToolError> {
        match self.raw.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::Bool(value)) => Ok(Some(*value)),
            Some(_) => Err(ToolError::InvalidParams(format!(
                "'{key}' must be a boolean"
            ))),
        }
    }

    fn optional_i64(&self, key: &str) -> Result<Option<i64>, ToolError> {
        match self.raw.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(value) => value
                .as_i64()
                .map(Some)
                .ok_or_else(|| ToolError::InvalidParams(format!("'{key}' must be an integer"))),
        }
    }

    fn required_i64(&self, key: &str) -> Result<i64, ToolError> {
        self.optional_i64(key)?
            .ok_or_else(|| ToolError::InvalidParams(format!("missing required argument '{key}'")))
    }

    fn optional_usize(&self, key: &str) -> Result<Option<usize>, ToolError> {
        let Some(value) = self.optional_i64(key)? else {
            return Ok(None);
        };
        if value < 0 {
            return Err(ToolError::InvalidParams(format!(
                "'{key}' must be a non-negative integer"
            )));
        }
        usize::try_from(value)
            .map(Some)
            .map_err(|_| ToolError::InvalidParams(format!("'{key}' is out of range")))
    }

    fn optional_cursor(&self, key: &str) -> Result<Option<PageCursor>, ToolError> {
        match self.raw.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(value) => serde_json::from_value::<PageCursor>(value.clone())
                .map(Some)
                .map_err(|error| {
                    ToolError::InvalidParams(format!(
                        "'{key}' must be a page cursor object emitted by search_files: {error}"
                    ))
                }),
        }
    }

    fn optional_id_array(&self, key: &str) -> Result<Option<Vec<i64>>, ToolError> {
        match self.raw.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::Array(values)) => {
                let mut ids = Vec::with_capacity(values.len());
                for value in values {
                    let Some(id) = value.as_i64() else {
                        return Err(ToolError::InvalidParams(format!(
                            "'{key}' must contain only integer file ids"
                        )));
                    };
                    ids.push(id);
                }
                Ok(Some(ids))
            }
            Some(_) => Err(ToolError::InvalidParams(format!(
                "'{key}' must be an array of integer file ids"
            ))),
        }
    }

    /// Batch file ids for write tools: 1..=MAX_ITEMS_PER_CALL, with over-limit
    /// requests reported as `payload_too_large` (RFC §5.8) rather than a
    /// protocol validation error.
    fn required_batch_ids(&self, key: &str) -> Result<Vec<i64>, ToolError> {
        let Some(ids) = self.optional_id_array(key)? else {
            return Err(ToolError::InvalidParams(format!(
                "missing required argument '{key}'"
            )));
        };
        if ids.is_empty() {
            return Err(ToolError::InvalidParams(format!(
                "'{key}' must contain at least 1 file id"
            )));
        }
        if ids.len() > MAX_ITEMS_PER_CALL {
            return Err(ToolError::Domain(CliError::payload_too_large(format!(
                "'{key}' accepts at most {MAX_ITEMS_PER_CALL} file ids per call"
            ))));
        }
        Ok(ids)
    }

    fn required_batch_strings(&self, key: &str) -> Result<Vec<String>, ToolError> {
        let Some(value) = self.raw.get(key) else {
            return Err(ToolError::InvalidParams(format!(
                "missing required argument '{key}'"
            )));
        };
        let Value::Array(values) = value else {
            return Err(ToolError::InvalidParams(format!(
                "'{key}' must be an array of strings"
            )));
        };
        if values.is_empty() {
            return Err(ToolError::InvalidParams(format!(
                "'{key}' must contain at least 1 item"
            )));
        }
        if values.len() > MAX_ITEMS_PER_CALL {
            return Err(ToolError::Domain(CliError::payload_too_large(format!(
                "'{key}' accepts at most {MAX_ITEMS_PER_CALL} items per call"
            ))));
        }
        let mut strings = Vec::with_capacity(values.len());
        for value in values {
            match value {
                Value::String(text) if !text.is_empty() => strings.push(text.clone()),
                Value::String(_) => {
                    return Err(ToolError::InvalidParams(format!(
                        "'{key}' must not contain empty strings"
                    )))
                }
                _ => {
                    return Err(ToolError::InvalidParams(format!(
                        "'{key}' must contain only strings"
                    )))
                }
            }
        }
        Ok(strings)
    }

    /// A tag selector: string name, or a JSON integer id.
    fn required_tag(&self, key: &str) -> Result<String, ToolError> {
        match self.raw.get(key) {
            Some(Value::String(value)) if !value.trim().is_empty() => Ok(value.clone()),
            Some(Value::Number(value)) if value.is_i64() => Ok(value.to_string()),
            Some(Value::String(_)) => Err(ToolError::InvalidParams(format!(
                "'{key}' must not be empty"
            ))),
            Some(_) => Err(ToolError::InvalidParams(format!(
                "'{key}' must be a tag name or integer id"
            ))),
            None => Err(ToolError::InvalidParams(format!(
                "missing required argument '{key}'"
            ))),
        }
    }

    fn required_id_array(
        &self,
        key: &str,
        min_len: usize,
        max_len: usize,
    ) -> Result<Vec<i64>, ToolError> {
        let Some(ids) = self.optional_id_array(key)? else {
            return Err(ToolError::InvalidParams(format!(
                "missing required argument '{key}'"
            )));
        };
        if ids.len() < min_len {
            return Err(ToolError::InvalidParams(format!(
                "'{key}' must contain at least {min_len} file id(s)"
            )));
        }
        if ids.len() > max_len {
            return Err(ToolError::InvalidParams(format!(
                "'{key}' accepts at most {max_len} file ids per call"
            )));
        }
        Ok(ids)
    }
}

fn parse_limit(args: &ToolArgs, key: &str, default: usize, max: usize) -> Result<usize, ToolError> {
    match args.optional_usize(key)? {
        None => Ok(default),
        Some(0) => Err(ToolError::InvalidParams(format!(
            "'{key}' must be between 1 and {max}"
        ))),
        Some(value) if value > max => Err(ToolError::InvalidParams(format!(
            "'{key}' accepts at most {max}"
        ))),
        Some(value) => Ok(value),
    }
}

fn parse_sort_arg(value: &str) -> Result<FileSortField, ToolError> {
    match value.to_ascii_lowercase().as_str() {
        "modified_at" | "modified" | "mtime" => Ok(FileSortField::ModifiedAt),
        "path" => Ok(FileSortField::Path),
        "size_bytes" | "size" => Ok(FileSortField::SizeBytes),
        "rating" => Ok(FileSortField::Rating),
        "aesthetic_score" | "aesthetic" => Ok(FileSortField::AestheticScore),
        "missing_at" | "missing" => Ok(FileSortField::MissingAt),
        _ => Err(ToolError::InvalidParams(format!(
            "'sort' expects one of modified_at, path, size_bytes, rating, aesthetic_score, missing_at; got '{value}'"
        ))),
    }
}

fn parse_direction_arg(value: &str) -> Result<SortDirection, ToolError> {
    match value.to_ascii_lowercase().as_str() {
        "asc" => Ok(SortDirection::Asc),
        "desc" => Ok(SortDirection::Desc),
        _ => Err(ToolError::InvalidParams(format!(
            "'direction' expects 'asc' or 'desc'; got '{value}'"
        ))),
    }
}

fn no_arguments_schema() -> Value {
    object_schema(Map::new(), &[])
}

fn object_schema(mut properties: Map<String, Value>, required: &[&str]) -> Value {
    properties.insert(
        "library".to_string(),
        json!({
            "type": "string",
            "description": "Optional library selector. Accepted values are 'active', 'default', the pinned library's id/name, or any library in the server's --allow-libraries set.",
        }),
    );
    json!({
        "type": "object",
        "properties": Value::Object(properties),
        "required": required,
        "additionalProperties": false,
    })
}

fn string_property(description: &str) -> Value {
    json!({ "type": "string", "description": description })
}

fn integer_property(description: &str) -> Value {
    json!({ "type": "integer", "description": description })
}

fn boolean_property(description: &str) -> Value {
    json!({ "type": "boolean", "description": description })
}

fn id_array_property(description: &str) -> Value {
    json!({
        "type": "array",
        "description": description,
        "items": { "type": "integer" },
    })
}

fn schema_library_stats() -> Value {
    let mut properties = Map::new();
    properties.insert(
        "limit".into(),
        json!({
            "type": "integer",
            "minimum": 1,
            "maximum": 100,
            "default": 20,
            "description": "Maximum number of prompt keyword/value insights to return.",
        }),
    );
    object_schema(properties, &[])
}

fn schema_search_files() -> Value {
    let mut properties = Map::new();
    properties.insert(
        "query".into(),
        string_property(
            "Search query using the app's structured grammar (keywords, field filters).",
        ),
    );
    properties.insert(
        "folder_id".into(),
        integer_property("Restrict to a folder id."),
    );
    properties.insert(
        "album_id".into(),
        integer_property("Restrict to an album id."),
    );
    properties.insert(
        "tag".into(),
        string_property("Restrict to a tag id or exact tag name."),
    );
    properties.insert(
        "favorite".into(),
        boolean_property("Restrict to favorites."),
    );
    properties.insert(
        "nsfw".into(),
        boolean_property(
            "Explicit NSFW filter; nsfw=true requires include_nsfw=true. Omit for default SFW results.",
        ),
    );
    properties.insert(
        "include_nsfw".into(),
        boolean_property("Include NSFW items instead of excluding them by default."),
    );
    properties.insert(
        "stack_id".into(),
        string_property("Restrict to members of a stack id."),
    );
    properties.insert(
        "limit".into(),
        json!({
            "type": "integer",
            "minimum": 1,
            "maximum": MAX_LIMIT,
            "default": DEFAULT_LIMIT,
            "description": "Page size.",
        }),
    );
    properties.insert(
        "offset".into(),
        json!({
            "type": "integer",
            "minimum": 0,
            "description": "Offset paging; mutually exclusive with cursor.",
        }),
    );
    properties.insert(
        "cursor".into(),
        json!({
            "type": "object",
            "description": "Cursor returned by a previous search_files call; mutually exclusive with offset.",
        }),
    );
    properties.insert(
        "sort".into(),
        json!({
            "type": "string",
            "enum": ["modified_at", "path", "size_bytes", "rating", "aesthetic_score", "missing_at"],
            "default": "modified_at",
        }),
    );
    properties.insert(
        "direction".into(),
        json!({
            "type": "string",
            "enum": ["asc", "desc"],
        }),
    );
    object_schema(properties, &[])
}

fn schema_get_file() -> Value {
    let mut properties = Map::new();
    properties.insert("file_id".into(), integer_property("File id."));
    properties.insert(
        "raw".into(),
        boolean_property("Include raw generation parameters and workflow metadata."),
    );
    object_schema(properties, &["file_id"])
}

fn schema_get_files() -> Value {
    let mut properties = Map::new();
    properties.insert(
        "file_ids".into(),
        id_array_property("File ids to fetch (1 to 100 per call)."),
    );
    properties.insert(
        "raw".into(),
        boolean_property("Include raw generation parameters and workflow metadata."),
    );
    object_schema(properties, &["file_ids"])
}

fn schema_asset_ids(description: &str) -> Value {
    let mut properties = Map::new();
    properties.insert("file_ids".into(), id_array_property(description));
    object_schema(properties, &["file_ids"])
}

fn schema_get_asset_availability() -> Value {
    schema_asset_ids(
        "File ids to inspect for live availability, storage backend and Git LFS pointer state.",
    )
}

fn schema_fetch_assets() -> Value {
    schema_asset_ids(
        "Git LFS pointer asset file ids to fetch into local files (1 to 10000 per call).",
    )
}

fn schema_resolve_path() -> Value {
    let mut properties = Map::new();
    properties.insert(
        "query".into(),
        string_property("A file id, an absolute file path, or a path/name search query."),
    );
    object_schema(properties, &["query"])
}

fn schema_find_duplicates() -> Value {
    let mut properties = Map::new();
    properties.insert(
        "include_nsfw".into(),
        boolean_property("Include NSFW files instead of excluding them by default."),
    );
    properties.insert(
        "limit".into(),
        json!({
            "type": "integer",
            "minimum": 1,
            "maximum": MAX_LIMIT,
            "default": DEFAULT_LIMIT,
            "description": "Maximum number of duplicate groups to return.",
        }),
    );
    object_schema(properties, &[])
}

fn schema_add_relation() -> Value {
    let mut properties = Map::new();
    properties.insert("from_file_id".into(), integer_property("Source file id."));
    properties.insert("to_file_id".into(), integer_property("Target file id."));
    properties.insert(
        "kind".into(),
        string_property(
            "Relation kind: original, transparent, pixel, psd, final, derived, edit, version.",
        ),
    );
    properties.insert("note".into(), string_property("Optional note."));
    object_schema(properties, &["from_file_id", "to_file_id", "kind"])
}

fn schema_remove_relation() -> Value {
    let mut properties = Map::new();
    properties.insert("relation_id".into(), integer_property("Relation row id."));
    properties.insert(
        "from_file_id".into(),
        integer_property("Source file id (with to_file_id and kind)."),
    );
    properties.insert(
        "to_file_id".into(),
        integer_property("Target file id (with from_file_id and kind)."),
    );
    properties.insert(
        "kind".into(),
        string_property("Relation kind (with from_file_id and to_file_id)."),
    );
    object_schema(properties, &[])
}

fn schema_list_relations() -> Value {
    let mut properties = Map::new();
    properties.insert(
        "file_id".into(),
        integer_property("Optional file id to list relations touching its asset."),
    );
    object_schema(properties, &[])
}

fn schema_get_taxonomy() -> Value {
    let mut properties = Map::new();
    properties.insert("file_id".into(), integer_property("File id."));
    object_schema(properties, &["file_id"])
}

fn schema_list_taxonomy_values() -> Value {
    let mut properties = Map::new();
    properties.insert(
        "dimension".into(),
        string_property("Optional dimension: character, costume, expression, action or style."),
    );
    object_schema(properties, &[])
}

fn schema_set_taxonomy() -> Value {
    let mut properties = Map::new();
    properties.insert(
        "file_ids".into(),
        id_array_property("File ids to classify (1 to 10000 per call)."),
    );
    properties.insert(
        "character".into(),
        string_property("Character value; empty string clears the dimension."),
    );
    properties.insert("costume".into(), string_property("Costume value."));
    properties.insert("expression".into(), string_property("Expression value."));
    properties.insert("action".into(), string_property("Action value."));
    properties.insert("style".into(), string_property("Art style value."));
    object_schema(properties, &["file_ids"])
}

fn schema_clear_taxonomy() -> Value {
    let mut properties = Map::new();
    properties.insert(
        "file_ids".into(),
        id_array_property("File ids whose taxonomy attributes to clear."),
    );
    properties.insert(
        "dimension".into(),
        string_property("Optional dimension to clear; omit to clear all dimensions."),
    );
    object_schema(properties, &["file_ids"])
}

fn schema_list_projects() -> Value {
    object_schema(Map::new(), &[])
}

fn schema_get_project() -> Value {
    let mut properties = Map::new();
    properties.insert(
        "project_id".into(),
        string_property("Project id, project asset id, or manifest path."),
    );
    object_schema(properties, &["project_id"])
}

fn schema_import_metadata() -> Value {
    let mut properties = Map::new();
    properties.insert(
        "records".into(),
        json!({
            "type": "array",
            "description": "External generation records (max 10000). Match each by file_id, asset_id or content_sha256; metadata fields mirror the ExtractedMetadata DTO (prompt, negative_prompt, model_name, sampler, steps, cfg_scale, seed, width, height, parameters, raw, format, ...).",
            "items": { "type": "object" },
        }),
    );
    properties.insert(
        "overwrite".into(),
        boolean_property("Replace existing embedded metadata instead of skipping records whose file already has generation metadata."),
    );
    properties.insert(
        "dry_run".into(),
        boolean_property("Report would-be changes without writing."),
    );
    object_schema(properties, &["records"])
}

fn schema_list_versions() -> Value {
    let mut properties = Map::new();
    properties.insert(
        "file_id".into(),
        integer_property("File id to inspect its version group."),
    );
    properties.insert(
        "include_nsfw".into(),
        boolean_property("Include NSFW version members instead of excluding them by default."),
    );
    object_schema(properties, &["file_id"])
}

fn schema_add_version() -> Value {
    let mut properties = Map::new();
    properties.insert(
        "anchor_file_id".into(),
        integer_property("Anchor file id whose version group receives the file."),
    );
    properties.insert(
        "file_id".into(),
        integer_property("File id to add as a version."),
    );
    properties.insert("label".into(), string_property("Optional version label."));
    object_schema(properties, &["anchor_file_id", "file_id"])
}

fn schema_version_target() -> Value {
    let mut properties = Map::new();
    properties.insert("file_id".into(), integer_property("File id."));
    object_schema(properties, &["file_id"])
}

fn schema_compare_versions() -> Value {
    let mut properties = Map::new();
    properties.insert(
        "file_id".into(),
        integer_property("File id to compare with its group's final/other member."),
    );
    properties.insert(
        "file_ids".into(),
        id_array_property("Optional explicit 2-10 file ids to compare instead."),
    );
    properties.insert(
        "include_raw".into(),
        boolean_property("Include raw workflow metadata in output and comparison."),
    );
    object_schema(properties, &[])
}

fn schema_compare_files() -> Value {
    let mut properties = Map::new();
    properties.insert(
        "file_ids".into(),
        id_array_property("File ids to compare (2 to 10 per call)."),
    );
    properties.insert(
        "include_raw".into(),
        boolean_property("Include raw workflow metadata in output and comparison."),
    );
    object_schema(properties, &["file_ids"])
}

fn schema_get_related_files() -> Value {
    let mut properties = Map::new();
    properties.insert("file_id".into(), integer_property("File id."));
    properties.insert(
        "include_nsfw".into(),
        boolean_property("Include NSFW stack members instead of excluding them by default."),
    );
    object_schema(properties, &["file_id"])
}

fn schema_get_thumbnail() -> Value {
    let mut properties = Map::new();
    properties.insert("file_id".into(), integer_property("File id."));
    properties.insert(
        "max_edge".into(),
        json!({
            "type": "integer",
            "minimum": MIN_THUMBNAIL_EDGE,
            "maximum": MAX_THUMBNAIL_EDGE,
            "default": DEFAULT_THUMBNAIL_EDGE,
            "description": "Maximum edge of the returned thumbnail in pixels (capped at 512).",
        }),
    );
    properties.insert(
        "include_nsfw".into(),
        boolean_property("Allow previewing NSFW media (default false; NSFW requires opt-in)."),
    );
    object_schema(properties, &["file_id"])
}

fn schema_get_contact_sheet() -> Value {
    let mut properties = Map::new();
    properties.insert(
        "file_ids".into(),
        id_array_property("File ids to render numbered into one sheet (1 to 25 per call)."),
    );
    properties.insert(
        "columns".into(),
        json!({
            "type": "integer",
            "minimum": 1,
            "maximum": MAX_CONTACT_SHEET_COLUMNS,
            "default": DEFAULT_CONTACT_SHEET_COLUMNS,
            "description": "Grid columns (default 4).",
        }),
    );
    properties.insert(
        "max_edge".into(),
        json!({
            "type": "integer",
            "minimum": MIN_CONTACT_SHEET_EDGE,
            "maximum": MAX_CONTACT_SHEET_EDGE,
            "default": DEFAULT_CONTACT_SHEET_EDGE,
            "description": "Maximum edge of the contact sheet image in pixels (capped at 2048).",
        }),
    );
    properties.insert(
        "include_nsfw".into(),
        boolean_property("Allow previewing NSFW media (default false; NSFW requires opt-in)."),
    );
    object_schema(properties, &["file_ids"])
}

fn schema_tag_files() -> Value {
    let mut properties = Map::new();
    properties.insert(
        "tag".into(),
        json!({
            "type": ["string", "integer"],
            "description": "Tag name or integer tag id.",
        }),
    );
    properties.insert(
        "file_ids".into(),
        id_array_property("File ids to tag or untag (up to 10000 per call)."),
    );
    object_schema(properties, &["tag", "file_ids"])
}

fn schema_create_album() -> Value {
    let mut properties = Map::new();
    properties.insert("name".into(), string_property("Album name."));
    properties.insert(
        "description".into(),
        string_property("Optional album description."),
    );
    object_schema(properties, &["name"])
}

fn schema_rename_album() -> Value {
    let mut properties = Map::new();
    properties.insert("album_id".into(), integer_property("Album id."));
    properties.insert("name".into(), string_property("New album name."));
    object_schema(properties, &["album_id", "name"])
}

fn schema_delete_album() -> Value {
    let mut properties = Map::new();
    properties.insert("album_id".into(), integer_property("Album id to delete."));
    object_schema(properties, &["album_id"])
}

fn schema_album_files() -> Value {
    let mut properties = Map::new();
    properties.insert("album_id".into(), integer_property("Album id."));
    properties.insert(
        "file_ids".into(),
        id_array_property("File ids to add or remove (up to 10000 per call)."),
    );
    object_schema(properties, &["album_id", "file_ids"])
}

fn schema_set_rating() -> Value {
    let mut properties = Map::new();
    properties.insert(
        "file_ids".into(),
        id_array_property("File ids whose rating to set (up to 10000 per call)."),
    );
    properties.insert(
        "rating".into(),
        json!({
            "type": "integer",
            "minimum": 0,
            "maximum": 10,
            "description": "Ten-point rating 1-10; 0 clears the rating.",
        }),
    );
    object_schema(properties, &["file_ids", "rating"])
}

fn schema_set_favorite() -> Value {
    let mut properties = Map::new();
    properties.insert(
        "file_ids".into(),
        id_array_property("File ids whose favorite flag to set (up to 10000 per call)."),
    );
    properties.insert(
        "favorite".into(),
        boolean_property("True to favorite, false to clear the favorite flag."),
    );
    object_schema(properties, &["file_ids", "favorite"])
}

fn schema_set_nsfw() -> Value {
    let mut properties = Map::new();
    properties.insert(
        "file_ids".into(),
        id_array_property("File ids whose NSFW flag to set (up to 10000 per call)."),
    );
    properties.insert(
        "nsfw".into(),
        boolean_property("True to mark NSFW, false to clear the flag."),
    );
    object_schema(properties, &["file_ids", "nsfw"])
}

fn schema_list_jobs() -> Value {
    let mut properties = Map::new();
    properties.insert(
        "limit".into(),
        json!({
            "type": "integer",
            "minimum": 1,
            "maximum": 200,
            "default": 50,
            "description": "Maximum number of jobs to return.",
        }),
    );
    properties.insert(
        "type".into(),
        string_property("Optional job type filter (e.g. scan, import, transform, export)."),
    );
    properties.insert(
        "state".into(),
        string_property("Optional job state filter (queued, running, succeeded, failed, cancelled, interrupted)."),
    );
    object_schema(properties, &[])
}

fn schema_job_id() -> Value {
    let mut properties = Map::new();
    properties.insert("job_id".into(), string_property("Persisted job id."));
    object_schema(properties, &["job_id"])
}

fn schema_resume_job() -> Value {
    let mut properties = Map::new();
    properties.insert("job_id".into(), string_property("Persisted job id."));
    properties.insert(
        "wait_seconds".into(),
        json!({
            "type": "integer",
            "minimum": 1,
            "maximum": cli_jobs::MAX_JOB_WAIT_SECONDS,
            "description": "Optional bounded inline wait for the resumed job to finish; omit to return the job handle immediately.",
        }),
    );
    object_schema(properties, &["job_id"])
}

fn schema_add_folder() -> Value {
    let mut properties = Map::new();
    properties.insert("path".into(), string_property("Folder path to register."));
    properties.insert(
        "mode".into(),
        json!({
            "type": "string",
            "enum": ["link", "managed", "pipeline"],
            "default": "link",
            "description": "Folder mode: linked read-only, managed vault or pipeline.",
        }),
    );
    properties.insert(
        "source_path".into(),
        string_property("Optional pipeline source path."),
    );
    properties.insert(
        "ingest_action".into(),
        json!({
            "type": "string",
            "enum": ["copy", "move"],
            "description": "Optional pipeline ingest action.",
        }),
    );
    properties.insert(
        "grace_period_hours".into(),
        json!({
            "type": "integer",
            "minimum": 0,
            "description": "Optional pipeline cleanup grace period in hours.",
        }),
    );
    properties.insert(
        "auto_harvest".into(),
        boolean_property("Whether the pipeline folder auto-harvests (default true)."),
    );
    object_schema(properties, &["path"])
}

fn schema_scan_folder() -> Value {
    let mut properties = Map::new();
    properties.insert(
        "folder_id".into(),
        integer_property("Folder id to scan; omit to scan every registered folder."),
    );
    properties.insert(
        "wait_seconds".into(),
        json!({
            "type": "integer",
            "minimum": 1,
            "maximum": cli_jobs::MAX_JOB_WAIT_SECONDS,
            "description": "Optional bounded inline wait; omit to return a detached job handle immediately.",
        }),
    );
    object_schema(properties, &[])
}

fn add_plan_properties(properties: &mut Map<String, Value>) {
    properties.insert(
        "dry_run".into(),
        json!({
            "type": "boolean",
            "default": true,
            "description": "Default true: resolve the target set and return a persisted plan without changing files or metadata. Pass false together with plan_id to execute.",
        }),
    );
    properties.insert(
        "plan_id".into(),
        string_property(
            "Plan id from a previous dry run; executes the operation after re-validating every bound attribute and target state.",
        ),
    );
}

fn schema_import_files() -> Value {
    let mut properties = Map::new();
    properties.insert(
        "paths".into(),
        json!({
            "type": "array",
            "description": "External source file paths to import (1 to 10000 per call).",
            "items": { "type": "string" },
        }),
    );
    properties.insert(
        "folder_id".into(),
        integer_property("Destination managed vault folder id."),
    );
    properties.insert(
        "move".into(),
        boolean_property(
            "Move-import: publish the managed copy, then send the source to the OS trash. Requires the move permission in addition to ingest.",
        ),
    );
    properties.insert(
        "transform_spec".into(),
        json!({
            "type": "object",
            "description": "Optional TransformSpec applied while publishing the managed copy.",
        }),
    );
    add_plan_properties(&mut properties);
    object_schema(properties, &["paths", "folder_id"])
}

fn schema_move_files() -> Value {
    let mut properties = Map::new();
    properties.insert(
        "file_ids".into(),
        id_array_property("File ids to move (1 to 10000 per call)."),
    );
    properties.insert(
        "destination_folder_id".into(),
        integer_property("Destination folder id (cannot be an external linked folder)."),
    );
    add_plan_properties(&mut properties);
    object_schema(properties, &["file_ids", "destination_folder_id"])
}

fn schema_trash_files() -> Value {
    let mut properties = Map::new();
    properties.insert(
        "file_ids".into(),
        id_array_property("File ids to send to the OS trash (1 to 10000 per call)."),
    );
    add_plan_properties(&mut properties);
    object_schema(properties, &["file_ids"])
}

fn schema_cull_files() -> Value {
    let mut properties = Map::new();
    properties.insert(
        "stack_id".into(),
        string_property("Stack id whose drafts below min_rating are culled."),
    );
    properties.insert(
        "min_rating".into(),
        json!({
            "type": "integer",
            "minimum": 1,
            "maximum": 10,
            "description": "Files at or above this rating are kept; the hero (stack_order 0) is never selected.",
        }),
    );
    add_plan_properties(&mut properties);
    object_schema(properties, &["stack_id", "min_rating"])
}

fn output_control_properties(properties: &mut Map<String, Value>) {
    properties.insert(
        "overwrite".into(),
        boolean_property(
            "Allow replacing existing destination files. Existing destinations require overwrite: true plus a conflict plan.",
        ),
    );
    properties.insert(
        "dry_run".into(),
        boolean_property(
            "Default false. When true, resolve destinations and return a persisted plan (including a conflict plan when overwrite is true) without writing outputs.",
        ),
    );
    properties.insert(
        "plan_id".into(),
        string_property(
            "Plan id from a previous dry run or conflict plan; executes after re-validating every bound attribute and destination state.",
        ),
    );
    properties.insert(
        "wait_seconds".into(),
        json!({
            "type": "integer",
            "minimum": 1,
            "maximum": cli_jobs::MAX_JOB_WAIT_SECONDS,
            "description": "Optional bounded inline wait for the output job; omit to return a detached job handle immediately.",
        }),
    );
}

fn schema_transform_files() -> Value {
    let mut properties = Map::new();
    properties.insert(
        "file_ids".into(),
        id_array_property("Managed-vault file ids to transform (1 to 10000 per call)."),
    );
    properties.insert(
        "format".into(),
        json!({
            "type": "string",
            "enum": ["original", "jpeg", "webp", "png"],
            "description": "Target transform format (AVIF is export-only).",
        }),
    );
    properties.insert(
        "out".into(),
        string_property("Explicit output directory (required; sources are never modified)."),
    );
    properties.insert(
        "max_edge".into(),
        integer_property("Optional maximum output edge in pixels."),
    );
    properties.insert(
        "quality".into(),
        json!({
            "type": "integer",
            "minimum": 1,
            "maximum": 100,
            "description": "Optional lossy quality 1-100.",
        }),
    );
    properties.insert(
        "metadata_policy".into(),
        json!({
            "type": "string",
            "enum": ["keep_supported", "strip_ai", "strip_all"],
            "default": "keep_supported",
        }),
    );
    output_control_properties(&mut properties);
    object_schema(properties, &["file_ids", "format", "out"])
}

fn schema_export_files() -> Value {
    let mut properties = Map::new();
    properties.insert(
        "file_ids".into(),
        id_array_property("File ids to export (1 to 10000 per call)."),
    );
    properties.insert(
        "format".into(),
        json!({
            "type": "string",
            "enum": ["original", "jpeg", "webp", "png", "avif"],
        }),
    );
    properties.insert(
        "out".into(),
        string_property("Explicit output directory (required)."),
    );
    properties.insert(
        "quality".into(),
        json!({
            "type": "integer",
            "minimum": 1,
            "maximum": 100,
            "default": 85,
        }),
    );
    properties.insert(
        "privacy".into(),
        json!({
            "type": "string",
            "enum": ["keep_all", "strip_prompt_only", "strip_all_ai_metadata", "strip_all"],
            "default": "strip_all_ai_metadata",
        }),
    );
    properties.insert(
        "sidecar".into(),
        json!({
            "type": "string",
            "enum": ["none", "text_prompt", "json_metadata"],
            "default": "none",
        }),
    );
    properties.insert(
        "filename_template".into(),
        json!({
            "type": "string",
            "default": DEFAULT_EXPORT_TEMPLATE,
            "description": "Filename template using {name}, {id}, {date}, {model}, {seed}, {rating} and {index}.",
        }),
    );
    properties.insert(
        "max_edge".into(),
        integer_property("Optional maximum output edge in pixels."),
    );
    output_control_properties(&mut properties);
    object_schema(properties, &["file_ids", "format", "out"])
}

fn schema_export_manifest() -> Value {
    let mut properties = Map::new();
    properties.insert(
        "file_ids".into(),
        id_array_property("File ids to include in the manifest (1 to 100 per call)."),
    );
    properties.insert(
        "out".into(),
        string_property("Explicit manifest output file path."),
    );
    properties.insert(
        "format".into(),
        json!({
            "type": "string",
            "enum": ["json", "csv"],
            "description": "Manifest format; defaults to CSV when out ends with .csv, otherwise JSON.",
        }),
    );
    properties.insert(
        "overwrite".into(),
        boolean_property("Allow replacing an existing manifest file."),
    );
    object_schema(properties, &["file_ids", "out"])
}

fn parse_mcp_plan_arguments(args: &ToolArgs) -> Result<(bool, Option<String>), ToolError> {
    let dry_run = args.optional_bool("dry_run")?;
    let plan_id = args.optional_string("plan_id")?;
    let plan_id = match plan_id {
        Some(id) if id.trim().is_empty() => {
            return Err(ToolError::Domain(CliError::usage(
                "'plan_id' must not be empty",
            )))
        }
        some => some,
    };
    if plan_id.is_some() && dry_run == Some(true) {
        return Err(ToolError::Domain(CliError::usage(
            "'plan_id' and 'dry_run: true' cannot be combined",
        )));
    }
    if plan_id.is_none() && dry_run == Some(false) {
        return Err(ToolError::Domain(CliError::usage(
            "'dry_run: false' requires the 'plan_id' returned by a previous dry run",
        )));
    }
    Ok((dry_run == Some(true), plan_id))
}

fn conditional_import_permissions(args: &ToolArgs) -> Result<Vec<Permission>, ToolError> {
    if args.optional_bool("move")?.unwrap_or(false) {
        Ok(vec![Permission::Ingest, Permission::Move])
    } else {
        Ok(vec![Permission::Ingest])
    }
}

fn tool_add_folder(state: &ServerState, args: &ToolArgs) -> Result<Value, ToolError> {
    args.check_allowed(&[
        "path",
        "mode",
        "source_path",
        "ingest_action",
        "grace_period_hours",
        "auto_harvest",
    ])?;
    let path = args.required_string("path")?;
    if path.trim().is_empty() {
        return Err(ToolError::InvalidParams(
            "'path' must not be empty".to_string(),
        ));
    }
    let mode = args
        .optional_string("mode")?
        .unwrap_or_else(|| "link".to_string())
        .trim()
        .to_ascii_lowercase();
    if !matches!(mode.as_str(), "link" | "managed" | "pipeline") {
        return Err(ToolError::InvalidParams(
            "'mode' expects link, managed or pipeline".to_string(),
        ));
    }
    let source_path = args.optional_string("source_path")?;
    let ingest_action = match args.optional_string("ingest_action")? {
        None => None,
        Some(action) => {
            let action = action.trim().to_ascii_lowercase();
            if !matches!(action.as_str(), "copy" | "move") {
                return Err(ToolError::InvalidParams(
                    "'ingest_action' expects copy or move".to_string(),
                ));
            }
            Some(action)
        }
    };
    let grace_period_hours = match args.optional_i64("grace_period_hours")? {
        None => None,
        Some(value) if (0..=i32::MAX as i64).contains(&value) => Some(value as i32),
        Some(_) => {
            return Err(ToolError::InvalidParams(
                "'grace_period_hours' must be a non-negative 32-bit integer".to_string(),
            ))
        }
    };
    let auto_harvest = args.optional_bool("auto_harvest")?.unwrap_or(true);
    commands::execute(
        &state.global,
        &Command::FoldersAdd(AddFolderArgs {
            path,
            mode,
            source: source_path,
            ingest_action,
            grace_period_hours,
            auto_harvest,
        }),
    )
    .map_err(Into::into)
}

fn tool_scan_folder(state: &ServerState, args: &ToolArgs) -> Result<Value, ToolError> {
    args.check_allowed(&["folder_id", "wait_seconds"])?;
    let folder_id = args.optional_i64("folder_id")?;
    let wait_seconds = args
        .optional_usize("wait_seconds")?
        .map(|value| value as u64);
    if let Some(timeout) = wait_seconds {
        if timeout == 0 || timeout > cli_jobs::MAX_JOB_WAIT_SECONDS {
            return Err(ToolError::Domain(CliError::usage(format!(
                "'wait_seconds' must be between 1 and {}",
                cli_jobs::MAX_JOB_WAIT_SECONDS
            ))));
        }
    }
    let folder_ids = {
        let db = state.open_pinned_db()?;
        cli_jobs::resolve_scan_folders(&db, folder_id)?
    };
    cli_jobs::submit_job_and_wait(
        &state.global,
        "scan",
        json!({ "folder_ids": folder_ids }),
        wait_seconds,
    )
    .map_err(Into::into)
}

fn tool_import_files(state: &ServerState, args: &ToolArgs) -> Result<Value, ToolError> {
    args.check_allowed(&[
        "paths",
        "folder_id",
        "move",
        "transform_spec",
        "dry_run",
        "plan_id",
    ])?;
    let paths = args.required_batch_strings("paths")?;
    let folder_id = args.required_i64("folder_id")?;
    let move_files = args.optional_bool("move")?.unwrap_or(false);
    let transform_spec = match args.raw.get("transform_spec") {
        None | Some(Value::Null) => None,
        Some(value) => Some(
            serde_json::from_value::<TransformSpec>(value.clone()).map_err(|error| {
                ToolError::InvalidParams(format!(
                    "'transform_spec' must be a TransformSpec object: {error}"
                ))
            })?,
        ),
    };
    let (dry_run, plan_id) = parse_mcp_plan_arguments(args)?;
    commands::execute(
        &state.global,
        &Command::Import(ImportArgs {
            paths,
            folder_id,
            move_files,
            transform_spec,
            dry_run,
            plan_id,
        }),
    )
    .map_err(Into::into)
}

fn tool_move_files(state: &ServerState, args: &ToolArgs) -> Result<Value, ToolError> {
    args.check_allowed(&["file_ids", "destination_folder_id", "dry_run", "plan_id"])?;
    let ids = args.required_batch_ids("file_ids")?;
    let to = args.required_i64("destination_folder_id")?;
    let (dry_run, plan_id) = parse_mcp_plan_arguments(args)?;
    commands::execute(
        &state.global,
        &Command::Move(MoveArgs {
            ids,
            to,
            dry_run,
            plan_id,
        }),
    )
    .map_err(Into::into)
}

fn tool_trash_files(state: &ServerState, args: &ToolArgs) -> Result<Value, ToolError> {
    args.check_allowed(&["file_ids", "dry_run", "plan_id"])?;
    let ids = args.required_batch_ids("file_ids")?;
    let (dry_run, plan_id) = parse_mcp_plan_arguments(args)?;
    commands::execute(
        &state.global,
        &Command::Trash(TrashArgs {
            ids,
            dry_run,
            plan_id,
        }),
    )
    .map_err(Into::into)
}

fn tool_cull_files(state: &ServerState, args: &ToolArgs) -> Result<Value, ToolError> {
    args.check_allowed(&["stack_id", "min_rating", "dry_run", "plan_id"])?;
    let stack_id = args.required_string("stack_id")?;
    if stack_id.trim().is_empty() {
        return Err(ToolError::InvalidParams(
            "'stack_id' must not be empty".to_string(),
        ));
    }
    let min_rating = args.required_i64("min_rating")?;
    if !(1..=10).contains(&min_rating) {
        return Err(ToolError::Domain(CliError::domain(
            "invalid_rating",
            format!("min_rating must be between 1 and 10, got {min_rating}"),
        )));
    }
    let (dry_run, plan_id) = parse_mcp_plan_arguments(args)?;
    commands::execute(
        &state.global,
        &Command::Cull(CullArgs {
            stack_id,
            min_rating: min_rating as u8,
            dry_run,
            plan_id,
        }),
    )
    .map_err(Into::into)
}

fn parse_output_plan_flags(args: &ToolArgs) -> Result<(bool, Option<String>), ToolError> {
    let dry_run = args.optional_bool("dry_run")?.unwrap_or(false);
    let plan_id = args.optional_string("plan_id")?;
    let plan_id = match plan_id {
        Some(id) if id.trim().is_empty() => {
            return Err(ToolError::Domain(CliError::usage(
                "'plan_id' must not be empty",
            )))
        }
        some => some,
    };
    if dry_run && plan_id.is_some() {
        return Err(ToolError::Domain(CliError::usage(
            "'plan_id' and 'dry_run: true' cannot be combined",
        )));
    }
    Ok((dry_run, plan_id))
}

fn parse_output_wait_mode(args: &ToolArgs) -> Result<RunMode, ToolError> {
    let wait_seconds = args
        .optional_usize("wait_seconds")?
        .map(|value| value as u64);
    match wait_seconds {
        None => Ok(RunMode::Detached),
        Some(seconds) if seconds == 0 || seconds > cli_jobs::MAX_JOB_WAIT_SECONDS => {
            Err(ToolError::Domain(CliError::usage(format!(
                "'wait_seconds' must be between 1 and {}",
                cli_jobs::MAX_JOB_WAIT_SECONDS
            ))))
        }
        Some(seconds) => Ok(RunMode::Wait(seconds)),
    }
}

fn optional_positive_u32(args: &ToolArgs, key: &str) -> Result<Option<u32>, ToolError> {
    let Some(value) = args.optional_i64(key)? else {
        return Ok(None);
    };
    if value <= 0 || value > u32::MAX as i64 {
        return Err(ToolError::InvalidParams(format!(
            "'{key}' must be a positive integer"
        )));
    }
    Ok(Some(value as u32))
}

fn optional_quality(
    args: &ToolArgs,
    key: &str,
    default: Option<u8>,
) -> Result<Option<u8>, ToolError> {
    let Some(value) = args.optional_i64(key)? else {
        return Ok(default);
    };
    if !(1..=100).contains(&value) {
        return Err(ToolError::InvalidParams(format!(
            "'{key}' must be between 1 and 100"
        )));
    }
    Ok(Some(value as u8))
}

fn parse_mcp_usage<T>(result: Result<T, CliError>) -> Result<T, ToolError> {
    result.map_err(|error| ToolError::InvalidParams(error.message))
}

fn tool_transform_files(state: &ServerState, args: &ToolArgs) -> Result<Value, ToolError> {
    args.check_allowed(&[
        "file_ids",
        "format",
        "out",
        "max_edge",
        "quality",
        "metadata_policy",
        "overwrite",
        "dry_run",
        "plan_id",
        "wait_seconds",
    ])?;
    let ids = args.required_batch_ids("file_ids")?;
    let format = parse_mcp_usage(parse_transform_format(&args.required_string("format")?))?;
    let out_text = args.required_string("out")?;
    if out_text.trim().is_empty() {
        return Err(ToolError::InvalidParams(
            "'out' must not be empty".to_string(),
        ));
    }
    let max_edge = optional_positive_u32(args, "max_edge")?;
    let quality = optional_quality(args, "quality", None)?;
    let metadata_policy = match args.optional_string("metadata_policy")? {
        Some(value) => parse_mcp_usage(parse_metadata_policy(&value))?,
        None => Default::default(),
    };
    let overwrite = args.optional_bool("overwrite")?.unwrap_or(false);
    let (dry_run, plan_id) = parse_output_plan_flags(args)?;
    let mode = parse_output_wait_mode(args)?;
    let command_args = TransformArgs {
        ids,
        format,
        out: PathBuf::from(out_text),
        quality,
        max_edge,
        scale_percent: None,
        align_multiple: None,
        target_size_kb: None,
        metadata_policy,
        overwrite,
        dry_run,
        plan_id,
        detach: false,
    };
    output_ops::run_transform(&state.global, &command_args, mode).map_err(Into::into)
}

fn tool_export_files(state: &ServerState, args: &ToolArgs) -> Result<Value, ToolError> {
    args.check_allowed(&[
        "file_ids",
        "format",
        "out",
        "quality",
        "privacy",
        "sidecar",
        "filename_template",
        "max_edge",
        "overwrite",
        "dry_run",
        "plan_id",
        "wait_seconds",
    ])?;
    let ids = args.required_batch_ids("file_ids")?;
    let format = parse_mcp_usage(parse_export_format(&args.required_string("format")?))?;
    let out_text = args.required_string("out")?;
    if out_text.trim().is_empty() {
        return Err(ToolError::InvalidParams(
            "'out' must not be empty".to_string(),
        ));
    }
    let quality = optional_quality(args, "quality", Some(85))?.unwrap_or(85);
    let privacy = match args.optional_string("privacy")? {
        Some(value) => parse_mcp_usage(parse_privacy_mode(&value))?,
        None => Default::default(),
    };
    let sidecar = match args.optional_string("sidecar")? {
        Some(value) => parse_mcp_usage(parse_sidecar_mode(&value))?,
        None => Default::default(),
    };
    let filename_template = args
        .optional_string("filename_template")?
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_EXPORT_TEMPLATE.to_string());
    let max_edge = optional_positive_u32(args, "max_edge")?;
    let overwrite = args.optional_bool("overwrite")?.unwrap_or(false);
    let (dry_run, plan_id) = parse_output_plan_flags(args)?;
    let mode = parse_output_wait_mode(args)?;
    let command_args = ExportArgs {
        ids,
        format,
        out: PathBuf::from(out_text),
        quality,
        privacy,
        sidecar,
        filename_template,
        max_edge,
        overwrite,
        dry_run,
        plan_id,
        detach: false,
    };
    output_ops::run_export(&state.global, &command_args, mode).map_err(Into::into)
}

fn tool_export_manifest(state: &ServerState, args: &ToolArgs) -> Result<Value, ToolError> {
    args.check_allowed(&["file_ids", "out", "format", "overwrite"])?;
    let ids = args.required_id_array("file_ids", 1, MAX_ITEMS_PER_CALL)?;
    if ids.len() > MAX_MANIFEST_IDS {
        return Err(ToolError::Domain(CliError::payload_too_large(format!(
            "'file_ids' accepts at most {MAX_MANIFEST_IDS} ids for a manifest"
        ))));
    }
    let out_text = args.required_string("out")?;
    if out_text.trim().is_empty() {
        return Err(ToolError::InvalidParams(
            "'out' must not be empty".to_string(),
        ));
    }
    let format = match args.optional_string("format")? {
        Some(value) => Some(parse_mcp_usage(parse_manifest_format(&value))?),
        None => None,
    };
    let overwrite = args.optional_bool("overwrite")?.unwrap_or(false);
    output_ops::run_export_manifest(
        &state.global,
        &ExportManifestArgs {
            ids,
            out: PathBuf::from(out_text),
            format,
            overwrite,
        },
    )
    .map_err(Into::into)
}

fn ensure_job_authority(state: &ServerState, job: &JobRecord) -> Result<(), ToolError> {
    match job.library_id.as_deref() {
        Some(library) if library == state.library_id => {}
        None => {}
        Some(other) => {
            return Err(ToolError::Domain(CliError::refused(
                "library_not_allowed",
                format!(
                    "job '{}' belongs to library '{other}', not the pinned '{}'",
                    job.id, state.library_id
                ),
            )))
        }
    }
    let mut required = Vec::with_capacity(job.required_permissions.len());
    for name in &job.required_permissions {
        let Some(permission) = Permission::parse(name) else {
            return Err(ToolError::Domain(CliError::refused(
                "permission_denied",
                format!("job '{}' records unknown permission '{name}'", job.id),
            )));
        };
        required.push(permission);
    }
    let missing = state.permissions.missing(&required);
    if !missing.is_empty() {
        return Err(ToolError::Domain(CliError::refused(
            "permission_denied",
            format!(
                "job '{}' requires its full recorded permission set: {}; this server was started without {}",
                job.id,
                missing_permissions_text(&required),
                missing_permissions_text(&missing)
            ),
        )));
    }
    Ok(())
}

fn tool_list_jobs(state: &ServerState, args: &ToolArgs) -> Result<Value, ToolError> {
    args.check_allowed(&["limit", "type", "state"])?;
    let limit = parse_limit(args, "limit", 50, 200)?;
    let job_type = args.optional_string("type")?;
    let state_filter = args.optional_string("state")?;
    if let Some(value) = &state_filter {
        if !storage_jobs::JOB_STATES.contains(&value.as_str()) {
            return Err(ToolError::InvalidParams(format!(
                "'state' expects one of {}; got '{value}'",
                storage_jobs::JOB_STATES.join(", ")
            )));
        }
    }
    commands::execute(
        &state.global,
        &Command::JobsList(JobsListArgs {
            limit,
            job_type,
            state: state_filter,
        }),
    )
    .map_err(Into::into)
}

fn tool_get_job(state: &ServerState, args: &ToolArgs) -> Result<Value, ToolError> {
    args.check_allowed(&["job_id"])?;
    let job_id = args.required_string("job_id")?;
    commands::execute(
        &state.global,
        &Command::JobsStatus(JobsStatusArgs { id: job_id }),
    )
    .map_err(Into::into)
}

fn tool_cancel_job(state: &ServerState, args: &ToolArgs) -> Result<Value, ToolError> {
    args.check_allowed(&["job_id"])?;
    let job_id = args.required_string("job_id")?;
    let job = {
        let db = state.open_pinned_db()?;
        storage_jobs::get_job(&db, &job_id)?.ok_or_else(|| {
            CliError::not_found("job_not_found", format!("no job with id '{job_id}'"))
        })?
    };
    ensure_job_authority(state, &job)?;
    let db = state.open_pinned_write_db()?;
    let updated = storage_jobs::request_cancel(&db, &job_id)?.ok_or_else(|| {
        CliError::not_found("job_not_found", format!("no job with id '{job_id}'"))
    })?;
    Ok(json!({
        "job": updated,
        "cancel_requested": updated.cancel_requested,
    }))
}

fn tool_resume_job(state: &ServerState, args: &ToolArgs) -> Result<Value, ToolError> {
    args.check_allowed(&["job_id", "wait_seconds"])?;
    let job_id = args.required_string("job_id")?;
    let wait_seconds = args
        .optional_usize("wait_seconds")?
        .map(|value| value as u64);
    if let Some(timeout) = wait_seconds {
        if timeout == 0 || timeout > cli_jobs::MAX_JOB_WAIT_SECONDS {
            return Err(CliError::usage(format!(
                "'wait_seconds' must be between 1 and {}",
                cli_jobs::MAX_JOB_WAIT_SECONDS
            ))
            .into());
        }
    }
    let job = {
        let db = state.open_pinned_db()?;
        storage_jobs::get_job(&db, &job_id)?.ok_or_else(|| {
            CliError::not_found("job_not_found", format!("no job with id '{job_id}'"))
        })?
    };
    ensure_job_authority(state, &job)?;
    if !cli_jobs::is_resumable(&job.job_type) {
        return Err(CliError::conflict(
            "job_not_resumable",
            format!("job type '{}' cannot be resumed", job.job_type),
        )
        .into());
    }
    {
        let db = state.open_pinned_write_db()?;
        if storage_jobs::requeue_job(&db, &job_id)?.is_none() {
            return Err(CliError::conflict(
                "job_not_resumable",
                format!(
                    "job '{job_id}' is '{}' and cannot be re-queued (only interrupted, failed or cancelled jobs can resume)",
                    job.state
                ),
            )
            .into());
        }
    }
    let worker_pid = cli_jobs::spawn_worker(&state.global, &job_id)?;
    let deadline = wait_seconds
        .map(|seconds| std::time::Instant::now() + std::time::Duration::from_secs(seconds));
    loop {
        let db = state.open_pinned_db()?;
        let current = storage_jobs::get_job(&db, &job_id)?.ok_or_else(|| {
            CliError::not_found("job_not_found", format!("no job with id '{job_id}'"))
        })?;
        if storage_jobs::TERMINAL_STATES.contains(&current.state.as_str()) {
            return Ok(json!({
                "job": current,
                "detached": true,
                "worker_pid": worker_pid,
                "timed_out": false,
            }));
        }
        match deadline {
            Some(deadline) if std::time::Instant::now() >= deadline => {
                return Ok(json!({
                    "job": current,
                    "detached": true,
                    "worker_pid": worker_pid,
                    "timed_out": true,
                }));
            }
            None => {
                // No inline wait requested: return the handle by default.
                return Ok(json!({
                    "job": current,
                    "detached": true,
                    "worker_pid": worker_pid,
                    "timed_out": false,
                }));
            }
            Some(_) => std::thread::sleep(std::time::Duration::from_millis(100)),
        }
    }
}

fn tool_tag_files(state: &ServerState, args: &ToolArgs, untag: bool) -> Result<Value, ToolError> {
    args.check_allowed(&["tag", "file_ids"])?;
    let tag = args.required_tag("tag")?;
    let ids = args.required_batch_ids("file_ids")?;
    let command = if untag {
        Command::FilesUntag(TagFilesArgs { tag, ids })
    } else {
        Command::FilesTag(TagFilesArgs { tag, ids })
    };
    commands::execute(&state.global, &command).map_err(Into::into)
}

fn tool_tag_files_add(state: &ServerState, args: &ToolArgs) -> Result<Value, ToolError> {
    tool_tag_files(state, args, false)
}

fn tool_tag_files_remove(state: &ServerState, args: &ToolArgs) -> Result<Value, ToolError> {
    tool_tag_files(state, args, true)
}

fn tool_create_album(state: &ServerState, args: &ToolArgs) -> Result<Value, ToolError> {
    args.check_allowed(&["name", "description"])?;
    let name = args.required_string("name")?;
    let description = args.optional_string("description")?;
    commands::execute(
        &state.global,
        &Command::AlbumsCreate(AlbumCreateArgs { name, description }),
    )
    .map_err(Into::into)
}

fn tool_rename_album(state: &ServerState, args: &ToolArgs) -> Result<Value, ToolError> {
    args.check_allowed(&["album_id", "name"])?;
    let album_id = args.required_i64("album_id")?;
    let name = args.required_string("name")?;
    commands::execute(
        &state.global,
        &Command::AlbumsRename(AlbumRenameArgs { id: album_id, name }),
    )
    .map_err(Into::into)
}

fn tool_delete_album(state: &ServerState, args: &ToolArgs) -> Result<Value, ToolError> {
    args.check_allowed(&["album_id"])?;
    let album_id = args.required_i64("album_id")?;
    commands::execute(
        &state.global,
        &Command::AlbumsDelete(AlbumDeleteArgs { id: album_id }),
    )
    .map_err(Into::into)
}

fn tool_album_files(
    state: &ServerState,
    args: &ToolArgs,
    remove: bool,
) -> Result<Value, ToolError> {
    args.check_allowed(&["album_id", "file_ids"])?;
    let album_id = args.required_i64("album_id")?;
    let ids = args.required_batch_ids("file_ids")?;
    let command = if remove {
        Command::AlbumsRemove(AlbumFilesArgs { album_id, ids })
    } else {
        Command::AlbumsAdd(AlbumFilesArgs { album_id, ids })
    };
    commands::execute(&state.global, &command).map_err(Into::into)
}

fn tool_add_files_to_album(state: &ServerState, args: &ToolArgs) -> Result<Value, ToolError> {
    tool_album_files(state, args, false)
}

fn tool_remove_files_from_album(state: &ServerState, args: &ToolArgs) -> Result<Value, ToolError> {
    tool_album_files(state, args, true)
}

fn tool_set_rating(state: &ServerState, args: &ToolArgs) -> Result<Value, ToolError> {
    args.check_allowed(&["file_ids", "rating"])?;
    let ids = args.required_batch_ids("file_ids")?;
    let rating = args.required_i64("rating")?;
    if !(0..=10).contains(&rating) {
        return Err(ToolError::Domain(CliError::domain(
            "invalid_rating",
            format!("rating must be 1-10, or 0 to clear, got {rating}"),
        )));
    }
    commands::execute(
        &state.global,
        &Command::Rate(RateArgs {
            ids,
            rating: rating as u8,
        }),
    )
    .map_err(Into::into)
}

fn tool_set_favorite(state: &ServerState, args: &ToolArgs) -> Result<Value, ToolError> {
    args.check_allowed(&["file_ids", "favorite"])?;
    let ids = args.required_batch_ids("file_ids")?;
    let favorite = args
        .optional_bool("favorite")?
        .ok_or_else(|| ToolError::InvalidParams("missing required argument 'favorite'".into()))?;
    commands::execute(
        &state.global,
        &Command::Favorite(FlagArgs { ids, on: favorite }),
    )
    .map_err(Into::into)
}

fn tool_set_nsfw(state: &ServerState, args: &ToolArgs) -> Result<Value, ToolError> {
    args.check_allowed(&["file_ids", "nsfw"])?;
    let ids = args.required_batch_ids("file_ids")?;
    let nsfw = args
        .optional_bool("nsfw")?
        .ok_or_else(|| ToolError::InvalidParams("missing required argument 'nsfw'".into()))?;
    commands::execute(&state.global, &Command::Nsfw(FlagArgs { ids, on: nsfw })).map_err(Into::into)
}

fn tool_library_info(state: &ServerState, args: &ToolArgs) -> Result<Value, ToolError> {
    args.check_allowed(&[])?;
    let mut data = commands::execute(&state.global, &Command::Info)?;
    if let Some(object) = data.as_object_mut() {
        object.insert(
            "granted_permissions".into(),
            json!(state.permissions.names()),
        );
        object.insert("allowed_tools".into(), json!(state.allowed_tools()));
        object.insert("library_pinned".into(), json!(true));
        let allowed: Vec<Value> = state
            .allowed_libraries
            .iter()
            .map(|handle| {
                json!({
                    "name": handle.name,
                    "library_id": handle.library_id,
                    "database_path": handle.database_path.to_string_lossy(),
                    "aliases": handle.aliases,
                })
            })
            .collect();
        object.insert("allowed_libraries".into(), json!(allowed));
        object.insert(
            "library_scope".into(),
            json!(if state.allowed_libraries.len() > 1 {
                "allowed_set"
            } else {
                "pinned"
            }),
        );
    }
    Ok(data)
}

fn tool_library_stats(state: &ServerState, args: &ToolArgs) -> Result<Value, ToolError> {
    args.check_allowed(&["limit"])?;
    let limit = parse_limit(args, "limit", 20, 100)?;
    commands::execute(&state.global, &Command::Stats(StatsArgs { limit })).map_err(Into::into)
}

fn tool_list_folders(state: &ServerState, args: &ToolArgs) -> Result<Value, ToolError> {
    args.check_allowed(&[])?;
    commands::execute(&state.global, &Command::Folders).map_err(Into::into)
}

fn tool_list_tags(state: &ServerState, args: &ToolArgs) -> Result<Value, ToolError> {
    args.check_allowed(&[])?;
    commands::execute(&state.global, &Command::Tags).map_err(Into::into)
}

fn tool_list_albums(state: &ServerState, args: &ToolArgs) -> Result<Value, ToolError> {
    args.check_allowed(&[])?;
    commands::execute(&state.global, &Command::Albums).map_err(Into::into)
}

fn tool_list_models(state: &ServerState, args: &ToolArgs) -> Result<Value, ToolError> {
    args.check_allowed(&[])?;
    commands::execute(&state.global, &Command::Models).map_err(Into::into)
}

fn tool_search_files(state: &ServerState, args: &ToolArgs) -> Result<Value, ToolError> {
    args.check_allowed(&[
        "query",
        "folder_id",
        "album_id",
        "tag",
        "favorite",
        "nsfw",
        "include_nsfw",
        "stack_id",
        "limit",
        "offset",
        "cursor",
        "sort",
        "direction",
    ])?;
    let query = args.optional_string("query")?.unwrap_or_default();
    let folder_id = args.optional_i64("folder_id")?;
    let album_id = args.optional_i64("album_id")?;
    let tag = args.optional_string("tag")?;
    let favorite = args.optional_bool("favorite")?.unwrap_or(false);
    let nsfw = args.optional_bool("nsfw")?;
    let include_nsfw = args.optional_bool("include_nsfw")?.unwrap_or(false);
    let stack_id = args.optional_string("stack_id")?;
    let limit = parse_limit(args, "limit", DEFAULT_LIMIT, MAX_LIMIT)?;
    let offset = args.optional_usize("offset")?;
    let cursor = args.optional_cursor("cursor")?;
    if cursor.is_some() && offset.is_some() {
        return Err(ToolError::InvalidParams(
            "'cursor' and 'offset' cannot be combined".into(),
        ));
    }
    let sort = match args.optional_string("sort")? {
        Some(value) => Some(parse_sort_arg(&value)?),
        None => None,
    };
    let direction = match args.optional_string("direction")? {
        Some(value) => Some(parse_direction_arg(&value)?),
        None => None,
    };

    commands::execute(
        &state.global,
        &Command::Search(SearchArgs {
            query,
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
            semantic: None,
            model: None,
        }),
    )
    .map_err(Into::into)
}

fn tool_get_file(state: &ServerState, args: &ToolArgs) -> Result<Value, ToolError> {
    args.check_allowed(&["file_id", "raw"])?;
    let file_id = args.required_i64("file_id")?;
    let raw = args.optional_bool("raw")?.unwrap_or(false);
    let data = commands::execute(
        &state.global,
        &Command::Show(ShowArgs {
            ids: vec![file_id],
            raw,
        }),
    )?;
    let file = data
        .get("files")
        .and_then(Value::as_array)
        .and_then(|files| files.first())
        .cloned()
        .ok_or_else(|| {
            ToolError::Domain(CliError::domain(
                "serialization_error",
                "show command returned no file",
            ))
        })?;
    Ok(json!({ "file": file }))
}

fn tool_get_files(state: &ServerState, args: &ToolArgs) -> Result<Value, ToolError> {
    args.check_allowed(&["file_ids", "raw"])?;
    let file_ids = args.required_id_array("file_ids", 1, MAX_GET_FILES)?;
    let raw = args.optional_bool("raw")?.unwrap_or(false);
    commands::execute(
        &state.global,
        &Command::Show(ShowArgs { ids: file_ids, raw }),
    )
    .map_err(Into::into)
}

fn tool_resolve_path(state: &ServerState, args: &ToolArgs) -> Result<Value, ToolError> {
    args.check_allowed(&["query"])?;
    let query = args.required_string("query")?;
    if query.trim().is_empty() {
        return Err(ToolError::InvalidParams("'query' must not be empty".into()));
    }
    commands::execute(&state.global, &Command::Resolve(ResolveArgs { query })).map_err(Into::into)
}

fn tool_find_duplicates(state: &ServerState, args: &ToolArgs) -> Result<Value, ToolError> {
    args.check_allowed(&["include_nsfw", "limit"])?;
    let include_nsfw = args.optional_bool("include_nsfw")?.unwrap_or(false);
    let limit = parse_limit(args, "limit", DEFAULT_LIMIT, MAX_LIMIT)?;
    let db = state.open_pinned_db()?;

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
        let files = commands::build_dtos(&db, files, false)?;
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

fn tool_compare_files(state: &ServerState, args: &ToolArgs) -> Result<Value, ToolError> {
    args.check_allowed(&["file_ids", "include_raw"])?;
    let file_ids = args.required_id_array("file_ids", 2, MAX_COMPARE_FILES)?;
    let include_raw = args.optional_bool("include_raw")?.unwrap_or(false);
    let db = state.open_pinned_db()?;
    crate::relations::compare_files_value(&db, &file_ids, include_raw).map_err(Into::into)
}

fn tool_get_related_files(state: &ServerState, args: &ToolArgs) -> Result<Value, ToolError> {
    args.check_allowed(&["file_id", "include_nsfw"])?;
    let file_id = args.required_i64("file_id")?;
    let include_nsfw = args.optional_bool("include_nsfw")?.unwrap_or(false);
    crate::relations::related(
        &state.global,
        &RelatedArgs {
            file_id,
            include_nsfw,
        },
    )
    .map_err(Into::into)
}

fn tool_add_relation(state: &ServerState, args: &ToolArgs) -> Result<Value, ToolError> {
    args.check_allowed(&["from_file_id", "to_file_id", "kind", "note"])?;
    let from_id = args.required_i64("from_file_id")?;
    let to_id = args.required_i64("to_file_id")?;
    let kind_text = args.required_string("kind")?;
    let kind = omera_domain::RelationKind::parse(&kind_text).ok_or_else(|| {
        ToolError::InvalidParams(format!(
            "'kind' must be one of: {}",
            omera_domain::RelationKind::list()
        ))
    })?;
    let note = args.optional_string("note")?;
    commands::execute(
        &state.global,
        &Command::RelationsAdd(RelationAddArgs {
            from_id,
            to_id,
            kind,
            note,
        }),
    )
    .map_err(Into::into)
}

fn tool_remove_relation(state: &ServerState, args: &ToolArgs) -> Result<Value, ToolError> {
    args.check_allowed(&["relation_id", "from_file_id", "to_file_id", "kind"])?;
    let relation_id = args.optional_i64("relation_id")?;
    let from_id = args.optional_i64("from_file_id")?;
    let to_id = args.optional_i64("to_file_id")?;
    let kind = match args.optional_string("kind")? {
        Some(value) => Some(omera_domain::RelationKind::parse(&value).ok_or_else(|| {
            ToolError::InvalidParams(format!(
                "'kind' must be one of: {}",
                omera_domain::RelationKind::list()
            ))
        })?),
        None => None,
    };
    if relation_id.is_some() && (from_id.is_some() || to_id.is_some() || kind.is_some()) {
        return Err(ToolError::InvalidParams(
            "'relation_id' cannot be combined with 'from_file_id', 'to_file_id' or 'kind'".into(),
        ));
    }
    if relation_id.is_none() && (from_id.is_none() || to_id.is_none() || kind.is_none()) {
        return Err(ToolError::InvalidParams(
            "provide 'relation_id' or all of 'from_file_id', 'to_file_id' and 'kind'".into(),
        ));
    }
    commands::execute(
        &state.global,
        &Command::RelationsRemove(RelationRemoveArgs {
            relation_id,
            from_id,
            to_id,
            kind,
        }),
    )
    .map_err(Into::into)
}

fn tool_list_relations(state: &ServerState, args: &ToolArgs) -> Result<Value, ToolError> {
    args.check_allowed(&["file_id"])?;
    let file_id = args.optional_i64("file_id")?;
    commands::execute(
        &state.global,
        &Command::RelationsList(crate::args::RelationsListArgs { file_id }),
    )
    .map_err(Into::into)
}

fn tool_get_taxonomy(state: &ServerState, args: &ToolArgs) -> Result<Value, ToolError> {
    args.check_allowed(&["file_id"])?;
    let file_id = args.required_i64("file_id")?;
    commands::execute(
        &state.global,
        &Command::TaxonomyList(TaxonomyListArgs { file_id }),
    )
    .map_err(Into::into)
}

fn tool_list_taxonomy_values(state: &ServerState, args: &ToolArgs) -> Result<Value, ToolError> {
    args.check_allowed(&["dimension"])?;
    let dimension = match args.optional_string("dimension")? {
        Some(value) => Some(
            omera_domain::TaxonomyDimension::parse(&value).ok_or_else(|| {
                ToolError::InvalidParams(format!(
                    "'dimension' must be one of: {}",
                    omera_domain::TaxonomyDimension::list()
                ))
            })?,
        ),
        None => None,
    };
    commands::execute(
        &state.global,
        &Command::TaxonomyValues(TaxonomyValuesArgs { dimension }),
    )
    .map_err(Into::into)
}

fn tool_set_taxonomy(state: &ServerState, args: &ToolArgs) -> Result<Value, ToolError> {
    args.check_allowed(&[
        "file_ids",
        "character",
        "costume",
        "expression",
        "action",
        "style",
    ])?;
    let ids = args.required_batch_ids("file_ids")?;
    let character = args.optional_string("character")?;
    let costume = args.optional_string("costume")?;
    let expression = args.optional_string("expression")?;
    let action = args.optional_string("action")?;
    let style = args.optional_string("style")?;
    if character.is_none()
        && costume.is_none()
        && expression.is_none()
        && action.is_none()
        && style.is_none()
    {
        return Err(ToolError::InvalidParams(
            "provide at least one of 'character', 'costume', 'expression', 'action' or 'style'"
                .into(),
        ));
    }
    commands::execute(
        &state.global,
        &Command::TaxonomySet(TaxonomySetArgs {
            ids,
            character,
            costume,
            expression,
            action,
            style,
        }),
    )
    .map_err(Into::into)
}

fn tool_clear_taxonomy(state: &ServerState, args: &ToolArgs) -> Result<Value, ToolError> {
    args.check_allowed(&["file_ids", "dimension"])?;
    let ids = args.required_batch_ids("file_ids")?;
    let dimension = match args.optional_string("dimension")? {
        Some(value) => Some(
            omera_domain::TaxonomyDimension::parse(&value).ok_or_else(|| {
                ToolError::InvalidParams(format!(
                    "'dimension' must be one of: {}",
                    omera_domain::TaxonomyDimension::list()
                ))
            })?,
        ),
        None => None,
    };
    commands::execute(
        &state.global,
        &Command::TaxonomyClear(TaxonomyClearArgs { ids, dimension }),
    )
    .map_err(Into::into)
}

fn tool_list_projects(state: &ServerState, args: &ToolArgs) -> Result<Value, ToolError> {
    args.check_allowed(&[])?;
    commands::execute(&state.global, &Command::ProjectsList).map_err(Into::into)
}

fn tool_get_project(state: &ServerState, args: &ToolArgs) -> Result<Value, ToolError> {
    args.check_allowed(&["project_id"])?;
    let selector = args.required_string("project_id")?;
    commands::execute(
        &state.global,
        &Command::ProjectShow(ProjectShowArgs { selector }),
    )
    .map_err(Into::into)
}

fn tool_import_metadata(state: &ServerState, args: &ToolArgs) -> Result<Value, ToolError> {
    args.check_allowed(&["records", "overwrite", "dry_run"])?;
    let records = match args.raw.get("records") {
        Some(Value::Array(records)) => records.clone(),
        Some(_) => {
            return Err(ToolError::InvalidParams(
                "'records' must be an array of record objects".into(),
            ))
        }
        None => {
            return Err(ToolError::InvalidParams(
                "missing required argument 'records'".into(),
            ))
        }
    };
    if records.len() > MAX_ITEMS_PER_CALL {
        return Err(ToolError::Domain(CliError::payload_too_large(format!(
            "at most {MAX_ITEMS_PER_CALL} records are accepted per call"
        ))));
    }
    let overwrite = args.optional_bool("overwrite")?.unwrap_or(false);
    let dry_run = args.optional_bool("dry_run")?.unwrap_or(false);
    crate::metadata_import::import_records_value(&state.global, records, overwrite, dry_run)
        .map_err(Into::into)
}

fn tool_list_versions(state: &ServerState, args: &ToolArgs) -> Result<Value, ToolError> {
    args.check_allowed(&["file_id", "include_nsfw"])?;
    let file_id = args.required_i64("file_id")?;
    let include_nsfw = args.optional_bool("include_nsfw")?.unwrap_or(false);
    commands::execute(
        &state.global,
        &Command::VersionsList(VersionsListArgs {
            file_id,
            include_nsfw,
        }),
    )
    .map_err(Into::into)
}

fn tool_add_version(state: &ServerState, args: &ToolArgs) -> Result<Value, ToolError> {
    args.check_allowed(&["anchor_file_id", "file_id", "label"])?;
    let anchor_id = args.required_i64("anchor_file_id")?;
    let file_id = args.required_i64("file_id")?;
    let label = args.optional_string("label")?;
    commands::execute(
        &state.global,
        &Command::VersionsAdd(VersionAddArgs {
            anchor_id,
            file_id,
            label,
        }),
    )
    .map_err(Into::into)
}

fn tool_mark_final_version(state: &ServerState, args: &ToolArgs) -> Result<Value, ToolError> {
    args.check_allowed(&["file_id"])?;
    let file_id = args.required_i64("file_id")?;
    commands::execute(
        &state.global,
        &Command::VersionsFinal(VersionTargetArgs { file_id }),
    )
    .map_err(Into::into)
}

fn tool_unmark_final_version(state: &ServerState, args: &ToolArgs) -> Result<Value, ToolError> {
    args.check_allowed(&["file_id"])?;
    let file_id = args.required_i64("file_id")?;
    commands::execute(
        &state.global,
        &Command::VersionsUnmark(VersionTargetArgs { file_id }),
    )
    .map_err(Into::into)
}

fn tool_remove_version(state: &ServerState, args: &ToolArgs) -> Result<Value, ToolError> {
    args.check_allowed(&["file_id"])?;
    let file_id = args.required_i64("file_id")?;
    commands::execute(
        &state.global,
        &Command::VersionsRemove(VersionTargetArgs { file_id }),
    )
    .map_err(Into::into)
}

fn tool_compare_versions(state: &ServerState, args: &ToolArgs) -> Result<Value, ToolError> {
    args.check_allowed(&["file_id", "file_ids", "include_raw"])?;
    let include_raw = args.optional_bool("include_raw")?.unwrap_or(false);
    let file_id = args.optional_i64("file_id")?;
    let ids = match args.raw.get("file_ids") {
        None | Some(Value::Null) => Vec::new(),
        Some(_) => args.required_id_array("file_ids", 2, MAX_COMPARE_FILES)?,
    };
    if ids.is_empty() && file_id.is_none() {
        return Err(ToolError::InvalidParams(
            "provide 'file_id' or 'file_ids'".into(),
        ));
    }
    if !ids.is_empty() && file_id.is_some() {
        return Err(ToolError::InvalidParams(
            "'file_id' and 'file_ids' cannot be combined".into(),
        ));
    }
    crate::versions::compare_versions(&state.global, file_id, &ids, include_raw).map_err(Into::into)
}

fn preview_edge_arg(
    args: &ToolArgs,
    key: &str,
    default: u32,
    min: u32,
    max: u32,
    kind: &str,
) -> Result<u32, ToolError> {
    let Some(value) = args.optional_usize(key)? else {
        return Ok(default);
    };
    let value = u32::try_from(value).unwrap_or(u32::MAX);
    if value < min {
        return Err(ToolError::InvalidParams(format!(
            "'{key}' must be between {min} and {max}"
        )));
    }
    if value > max {
        return Err(ToolError::Domain(CliError::payload_too_large(format!(
            "{kind} max edge is capped at {max} px"
        ))));
    }
    Ok(value)
}

fn tool_get_thumbnail(
    state: &ServerState,
    args: &ToolArgs,
) -> Result<ImageToolResponse, ToolError> {
    args.check_allowed(&["file_id", "max_edge", "include_nsfw"])?;
    let file_id = args.required_i64("file_id")?;
    let include_nsfw = args.optional_bool("include_nsfw")?.unwrap_or(false);
    let max_edge = preview_edge_arg(
        args,
        "max_edge",
        DEFAULT_THUMBNAIL_EDGE,
        MIN_THUMBNAIL_EDGE,
        MAX_THUMBNAIL_EDGE,
        "thumbnail",
    )?;
    let db = state.open_pinned_db()?;
    let file = preview::require_file(&db, file_id)?;
    preview::ensure_preview_nsfw_allowed(std::slice::from_ref(&file), include_nsfw)?;
    let rendered = preview::render_thumbnail(&state.data_dir, &file, max_edge, PreviewFormat::Png)?;
    let mime_type = rendered.mime_type();
    let width = rendered.width;
    let height = rendered.height;
    let byte_len = rendered.bytes.len();
    let file_dto = commands::build_dtos(&db, vec![file], false)?
        .into_iter()
        .next()
        .ok_or_else(|| {
            ToolError::Domain(CliError::domain(
                "serialization_error",
                "thumbnail file DTO missing",
            ))
        })?;
    let metadata = json!({
        "file_id": file_dto.file.id,
        "asset_id": file_dto.asset_id,
        "library_id": file_dto.library_id,
        "root_id": file_dto.root_id,
        "relative_path": file_dto.relative_path,
        "is_nsfw": file_dto.file.is_nsfw,
        "file": file_dto,
        "image": {
            "mime_type": mime_type,
            "format": PreviewFormat::Png.name(),
            "width": width,
            "height": height,
            "bytes": byte_len,
            "max_edge": max_edge,
        },
    });
    Ok(ImageToolResponse {
        metadata,
        images: vec![EncodedImage {
            bytes: rendered.bytes,
            mime_type,
        }],
    })
}

fn tool_get_contact_sheet(
    state: &ServerState,
    args: &ToolArgs,
) -> Result<ImageToolResponse, ToolError> {
    args.check_allowed(&["file_ids", "columns", "max_edge", "include_nsfw"])?;
    let ids = args.optional_id_array("file_ids")?.ok_or_else(|| {
        ToolError::InvalidParams("missing required argument 'file_ids'".to_string())
    })?;
    if ids.is_empty() {
        return Err(ToolError::InvalidParams(
            "'file_ids' must contain at least 1 file id".to_string(),
        ));
    }
    if ids.len() > MAX_CONTACT_SHEET_IMAGES {
        return Err(ToolError::Domain(CliError::payload_too_large(format!(
            "contact sheets accept at most {MAX_CONTACT_SHEET_IMAGES} images per call"
        ))));
    }
    let columns = match args.optional_usize("columns")? {
        None => DEFAULT_CONTACT_SHEET_COLUMNS,
        Some(0) => {
            return Err(ToolError::InvalidParams(format!(
                "'columns' must be between 1 and {MAX_CONTACT_SHEET_COLUMNS}"
            )))
        }
        Some(columns) if columns > MAX_CONTACT_SHEET_COLUMNS => {
            return Err(ToolError::InvalidParams(format!(
                "'columns' must be between 1 and {MAX_CONTACT_SHEET_COLUMNS}"
            )))
        }
        Some(columns) => columns,
    };
    let max_edge = preview_edge_arg(
        args,
        "max_edge",
        DEFAULT_CONTACT_SHEET_EDGE,
        MIN_CONTACT_SHEET_EDGE,
        MAX_CONTACT_SHEET_EDGE,
        "contact sheet",
    )?;
    let include_nsfw = args.optional_bool("include_nsfw")?.unwrap_or(false);
    let db = state.open_pinned_db()?;
    let mut files = Vec::with_capacity(ids.len());
    for id in &ids {
        files.push(preview::require_file(&db, *id)?);
    }
    preview::ensure_preview_nsfw_allowed(&files, include_nsfw)?;
    let sheet = preview::render_contact_sheet(
        &state.data_dir,
        &files,
        columns,
        max_edge,
        PreviewFormat::Jpeg,
    )?;
    let dtos = commands::build_dtos(&db, files.clone(), false)?;
    let mut items = Vec::with_capacity(files.len());
    for ((file, dto), tile) in files.iter().zip(dtos).zip(sheet.tiles.iter()) {
        let model = file
            .metadata
            .as_ref()
            .and_then(|metadata| metadata.model_name.clone());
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
    let mime_type = sheet.image.mime_type();
    let width = sheet.image.width;
    let height = sheet.image.height;
    let byte_len = sheet.image.bytes.len();
    let metadata = json!({
        "image": {
            "mime_type": mime_type,
            "format": PreviewFormat::Jpeg.name(),
            "width": width,
            "height": height,
            "bytes": byte_len,
            "max_edge": max_edge,
        },
        "columns": sheet.columns,
        "rows": sheet.rows,
        "cell_size": sheet.cell_size,
        "margin": sheet.margin,
        "gap": sheet.gap,
        "items": items,
    });
    Ok(ImageToolResponse {
        metadata,
        images: vec![EncodedImage {
            bytes: sheet.image.bytes,
            mime_type,
        }],
    })
}

fn tool_get_asset_availability(state: &ServerState, args: &ToolArgs) -> Result<Value, ToolError> {
    args.check_allowed(&["file_ids"])?;
    let ids = args.required_id_array("file_ids", 1, MAX_ITEMS_PER_CALL)?;
    crate::lfs::availability_for_ids(&state.global, &AssetsIdArgs { ids }).map_err(Into::into)
}

fn tool_fetch_assets(state: &ServerState, args: &ToolArgs) -> Result<Value, ToolError> {
    args.check_allowed(&["file_ids"])?;
    let ids = args.required_id_array("file_ids", 1, MAX_ITEMS_PER_CALL)?;
    crate::lfs::fetch_ids(&state.global, &AssetsIdArgs { ids }).map_err(Into::into)
}

fn optional_f64_arg(args: &ToolArgs, key: &str) -> Result<Option<f64>, ToolError> {
    match args.raw.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value
            .as_f64()
            .map(Some)
            .ok_or_else(|| ToolError::InvalidParams(format!("'{key}' must be a number"))),
    }
}

fn parse_threshold_arg(args: &ToolArgs, key: &str) -> Result<Option<f32>, ToolError> {
    let Some(value) = optional_f64_arg(args, key)? else {
        return Ok(None);
    };
    if !value.is_finite() || !(0.0..=1.0).contains(&value) {
        return Err(ToolError::InvalidParams(format!(
            "'{key}' must be between 0 and 1"
        )));
    }
    Ok(Some(value as f32))
}

fn conditional_autotag_permissions(args: &ToolArgs) -> Result<Vec<Permission>, ToolError> {
    let write = args.optional_bool("write")?.unwrap_or(false);
    if write {
        Ok(vec![Permission::Models, Permission::Organize])
    } else {
        Ok(vec![Permission::Models])
    }
}

fn tool_semantic_search(state: &ServerState, args: &ToolArgs) -> Result<Value, ToolError> {
    args.check_allowed(&[
        "query",
        "folder_id",
        "album_id",
        "tag",
        "favorite",
        "nsfw",
        "include_nsfw",
        "stack_id",
        "model",
        "limit",
        "offset",
    ])?;
    let query = args.required_string("query")?;
    if query.trim().is_empty() {
        return Err(ToolError::InvalidParams(
            "'query' must not be empty".to_string(),
        ));
    }
    let folder_id = args.optional_i64("folder_id")?;
    let album_id = args.optional_i64("album_id")?;
    let tag = args.optional_string("tag")?;
    let favorite = args.optional_bool("favorite")?.unwrap_or(false);
    let nsfw = args.optional_bool("nsfw")?;
    let include_nsfw = args.optional_bool("include_nsfw")?.unwrap_or(false);
    let stack_id = args.optional_string("stack_id")?;
    let model = args.optional_string("model")?;
    let limit = parse_limit(args, "limit", DEFAULT_LIMIT, MAX_LIMIT)?;
    let offset = args.optional_usize("offset")?;
    commands::execute(
        &state.global,
        &Command::Search(SearchArgs {
            query: String::new(),
            folder_id,
            album_id,
            tag,
            favorite,
            nsfw,
            include_nsfw,
            stack_id,
            limit,
            offset,
            cursor: None,
            sort: None,
            direction: None,
            semantic: Some(query),
            model,
        }),
    )
    .map_err(Into::into)
}

fn tool_similar_files(state: &ServerState, args: &ToolArgs) -> Result<Value, ToolError> {
    args.check_allowed(&["file_id", "model", "limit", "threshold", "include_nsfw"])?;
    let file_id = args.required_i64("file_id")?;
    let model = args.optional_string("model")?;
    let limit = parse_limit(args, "limit", DEFAULT_LIMIT, MAX_LIMIT)?;
    let threshold = match optional_f64_arg(args, "threshold")? {
        Some(value) if !value.is_finite() || !(-1.0..=1.0).contains(&value) => {
            return Err(ToolError::InvalidParams(
                "'threshold' must be between -1 and 1".to_string(),
            ))
        }
        Some(value) => Some(value as f32),
        None => None,
    };
    let include_nsfw = args.optional_bool("include_nsfw")?.unwrap_or(false);
    commands::execute(
        &state.global,
        &Command::Similar(SimilarArgs {
            file_id,
            model,
            limit,
            threshold,
            include_nsfw,
        }),
    )
    .map_err(Into::into)
}

fn tool_embeddings_status(state: &ServerState, args: &ToolArgs) -> Result<Value, ToolError> {
    args.check_allowed(&["model"])?;
    let model = args.optional_string("model")?;
    commands::execute(
        &state.global,
        &Command::EmbeddingsStatus(EmbeddingsStatusArgs { model }),
    )
    .map_err(Into::into)
}

fn tool_index_embeddings(state: &ServerState, args: &ToolArgs) -> Result<Value, ToolError> {
    args.check_allowed(&["folder_id", "model", "wait_seconds"])?;
    let folder_id = args.optional_i64("folder_id")?;
    let model = args.optional_string("model")?;
    let mode = parse_output_wait_mode(args)?;
    inference::run_embeddings_index(
        &state.global,
        &EmbeddingsIndexArgs {
            folder_id,
            model,
            detach: false,
        },
        mode,
    )
    .map_err(Into::into)
}

fn tool_autotag_files(state: &ServerState, args: &ToolArgs) -> Result<Value, ToolError> {
    args.check_allowed(&[
        "file_ids",
        "model",
        "threshold",
        "character_threshold",
        "write",
        "wait_seconds",
    ])?;
    let ids = args.required_batch_ids("file_ids")?;
    let model = args.optional_string("model")?;
    let threshold = parse_threshold_arg(args, "threshold")?;
    let character_threshold = parse_threshold_arg(args, "character_threshold")?;
    let write = args.optional_bool("write")?.unwrap_or(false);
    let mode = parse_output_wait_mode(args)?;
    inference::run_autotag(
        &state.global,
        &AutotagArgs {
            ids,
            model,
            threshold,
            character_threshold,
            write,
            detach: false,
        },
        mode,
    )
    .map_err(Into::into)
}

fn tool_download_model(state: &ServerState, args: &ToolArgs) -> Result<Value, ToolError> {
    args.check_allowed(&["model_id", "mirror"])?;
    if state.global.read_only {
        return Err(ToolError::Domain(CliError::refused(
            "read_only",
            "download_model is refused with --read-only",
        )));
    }
    let model_id = args.required_string("model_id")?;
    if model_id.trim().is_empty() {
        return Err(ToolError::InvalidParams(
            "'model_id' must not be empty".to_string(),
        ));
    }
    let mirror = args
        .optional_string("mirror")?
        .unwrap_or_else(|| "auto".to_string());
    if !inference::TAGGER_MIRRORS.contains(&mirror.as_str()) {
        return Err(ToolError::InvalidParams(format!(
            "'mirror' expects auto, modelscope, hf-mirror or huggingface; got '{mirror}'"
        )));
    }
    commands::execute(
        &state.global,
        &Command::ModelsDownload(ModelsDownloadArgs {
            id: model_id,
            mirror,
        }),
    )
    .map_err(Into::into)
}

fn schema_semantic_search() -> Value {
    let mut properties = Map::new();
    properties.insert(
        "query".into(),
        string_property("Natural-language semantic query encoded by the embedding model."),
    );
    properties.insert(
        "folder_id".into(),
        integer_property("Restrict to a folder id."),
    );
    properties.insert(
        "album_id".into(),
        integer_property("Restrict to an album id."),
    );
    properties.insert(
        "tag".into(),
        string_property("Restrict to a tag id or exact tag name."),
    );
    properties.insert(
        "favorite".into(),
        boolean_property("Restrict to favorites."),
    );
    properties.insert(
        "nsfw".into(),
        boolean_property("Explicit NSFW filter; nsfw=true requires include_nsfw=true."),
    );
    properties.insert(
        "include_nsfw".into(),
        boolean_property("Include NSFW items instead of excluding them by default."),
    );
    properties.insert(
        "stack_id".into(),
        string_property("Restrict to members of a stack id."),
    );
    properties.insert(
        "model".into(),
        string_property("Optional embedding model id or model directory."),
    );
    properties.insert(
        "limit".into(),
        json!({
            "type": "integer",
            "minimum": 1,
            "maximum": MAX_LIMIT,
            "default": DEFAULT_LIMIT,
        }),
    );
    properties.insert(
        "offset".into(),
        json!({
            "type": "integer",
            "minimum": 0,
            "description": "Offset into the ranked semantic results (max 2000).",
        }),
    );
    object_schema(properties, &["query"])
}

fn schema_similar_files() -> Value {
    let mut properties = Map::new();
    properties.insert(
        "file_id".into(),
        integer_property("Source file id with a stored embedding."),
    );
    properties.insert(
        "model".into(),
        string_property("Optional embedding model id or model directory."),
    );
    properties.insert(
        "limit".into(),
        json!({
            "type": "integer",
            "minimum": 1,
            "maximum": MAX_LIMIT,
            "default": DEFAULT_LIMIT,
        }),
    );
    properties.insert(
        "threshold".into(),
        json!({
            "type": "number",
            "minimum": -1.0,
            "maximum": 1.0,
            "description": "Optional minimum cosine similarity.",
        }),
    );
    properties.insert(
        "include_nsfw".into(),
        boolean_property("Include NSFW items instead of excluding them by default."),
    );
    object_schema(properties, &["file_id"])
}

fn schema_embeddings_status() -> Value {
    let mut properties = Map::new();
    properties.insert(
        "model".into(),
        string_property("Optional embedding model id to report on."),
    );
    object_schema(properties, &[])
}

fn schema_index_embeddings() -> Value {
    let mut properties = Map::new();
    properties.insert(
        "folder_id".into(),
        integer_property("Restrict indexing to one folder id."),
    );
    properties.insert(
        "model".into(),
        string_property("Optional embedding model id or model directory."),
    );
    properties.insert(
        "wait_seconds".into(),
        json!({
            "type": "integer",
            "minimum": 1,
            "maximum": cli_jobs::MAX_JOB_WAIT_SECONDS,
            "description": "Wait inline for up to this many seconds; otherwise return a detached job handle.",
        }),
    );
    object_schema(properties, &[])
}

fn schema_autotag_files() -> Value {
    let mut properties = Map::new();
    properties.insert(
        "file_ids".into(),
        id_array_property("File ids to tag (1 to 10000 per call)."),
    );
    properties.insert(
        "model".into(),
        string_property("Optional WD14 model directory, model.onnx path, or installed model id."),
    );
    properties.insert(
        "threshold".into(),
        json!({
            "type": "number",
            "minimum": 0.0,
            "maximum": 1.0,
            "description": "General tag confidence threshold (default 0.35).",
        }),
    );
    properties.insert(
        "character_threshold".into(),
        json!({
            "type": "number",
            "minimum": 0.0,
            "maximum": 1.0,
            "description": "Character tag confidence threshold (default 0.85).",
        }),
    );
    properties.insert(
        "write".into(),
        boolean_property("Attach predicted tags to files using the app's mapping rules (also requires the organize permission)."),
    );
    properties.insert(
        "wait_seconds".into(),
        json!({
            "type": "integer",
            "minimum": 1,
            "maximum": cli_jobs::MAX_JOB_WAIT_SECONDS,
            "description": "Wait inline for up to this many seconds; otherwise return a detached job handle.",
        }),
    );
    object_schema(properties, &["file_ids"])
}

fn schema_download_model() -> Value {
    let mut properties = Map::new();
    properties.insert(
        "model_id".into(),
        string_property("Embedding model id from the manifest or a WD14 tagger model id (for example wd-v1-4-convnext-tagger-v2)."),
    );
    properties.insert(
        "mirror".into(),
        json!({
            "type": "string",
            "enum": ["auto", "modelscope", "hf-mirror", "huggingface"],
            "default": "auto",
            "description": "Download mirror preference for WD14 tagger models.",
        }),
    );
    object_schema(properties, &["model_id"])
}

static TOOLS: &[ToolSpec] = &[
    ToolSpec {
        name: "library_info",
        description: "Show the pinned library's path, schema version, counts, model directories and the permissions/tools granted to this MCP server.",
        base_permissions: &[Permission::Read],
        conditional_permissions: None,
        read_only: true,
        destructive: false,
        input_schema: no_arguments_schema,
        handler: ToolHandler::Json(tool_library_info),
    },
    ToolSpec {
        name: "library_stats",
        description: "Library counts, missing file count and prompt keyword/value insights.",
        base_permissions: &[Permission::Read],
        conditional_permissions: None,
        read_only: true,
        destructive: false,
        input_schema: schema_library_stats,
        handler: ToolHandler::Json(tool_library_stats),
    },
    ToolSpec {
        name: "list_folders",
        description: "List registered folders with root ids and file counts.",
        base_permissions: &[Permission::Read],
        conditional_permissions: None,
        read_only: true,
        destructive: false,
        input_schema: no_arguments_schema,
        handler: ToolHandler::Json(tool_list_folders),
    },
    ToolSpec {
        name: "list_tags",
        description: "List tags with file counts.",
        base_permissions: &[Permission::Read],
        conditional_permissions: None,
        read_only: true,
        destructive: false,
        input_schema: no_arguments_schema,
        handler: ToolHandler::Json(tool_list_tags),
    },
    ToolSpec {
        name: "list_albums",
        description: "List albums with file counts.",
        base_permissions: &[Permission::Read],
        conditional_permissions: None,
        read_only: true,
        destructive: false,
        input_schema: no_arguments_schema,
        handler: ToolHandler::Json(tool_list_albums),
    },
    ToolSpec {
        name: "list_models",
        description: "List checkpoint models recorded in metadata and installed local inference model directories.",
        base_permissions: &[Permission::Read],
        conditional_permissions: None,
        read_only: true,
        destructive: false,
        input_schema: no_arguments_schema,
        handler: ToolHandler::Json(tool_list_models),
    },
    ToolSpec {
        name: "search_files",
        description: "Search files with the structured query grammar, filters, cursor/offset paging and sorting. NSFW files are excluded by default; use include_nsfw=true to opt in.",
        base_permissions: &[Permission::Read],
        conditional_permissions: None,
        read_only: true,
        destructive: false,
        input_schema: schema_search_files,
        handler: ToolHandler::Json(tool_search_files),
    },
    ToolSpec {
        name: "get_file",
        description: "Get full metadata and stable asset identity fields for one file.",
        base_permissions: &[Permission::Read],
        conditional_permissions: None,
        read_only: true,
        destructive: false,
        input_schema: schema_get_file,
        handler: ToolHandler::Json(tool_get_file),
    },
    ToolSpec {
        name: "get_files",
        description: "Get metadata and stable asset identity fields for a bounded batch of up to 100 files.",
        base_permissions: &[Permission::Read],
        conditional_permissions: None,
        read_only: true,
        destructive: false,
        input_schema: schema_get_files,
        handler: ToolHandler::Json(tool_get_files),
    },
    ToolSpec {
        name: "resolve_path",
        description: "Resolve a file id, absolute path, or path/name query to matching file records.",
        base_permissions: &[Permission::Read],
        conditional_permissions: None,
        read_only: true,
        destructive: false,
        input_schema: schema_resolve_path,
        handler: ToolHandler::Json(tool_resolve_path),
    },
    ToolSpec {
        name: "find_duplicates",
        description: "Group present files by content_sha256, report duplicate groups and list files without a hash. NSFW files are excluded unless include_nsfw=true.",
        base_permissions: &[Permission::Read],
        conditional_permissions: None,
        read_only: true,
        destructive: false,
        input_schema: schema_find_duplicates,
        handler: ToolHandler::Json(tool_find_duplicates),
    },
    ToolSpec {
        name: "compare_files",
        description: "Compare metadata, generation parameters and file attributes across 2 to 10 files (including related versions).",
        base_permissions: &[Permission::Read],
        conditional_permissions: None,
        read_only: true,
        destructive: false,
        input_schema: schema_compare_files,
        handler: ToolHandler::Json(tool_compare_files),
    },
    ToolSpec {
        name: "get_related_files",
        description: "List stack members and explicit asset relations (original, transparent, pixel, psd, final, derived, edit, version) for a file. NSFW related files are excluded unless include_nsfw=true.",
        base_permissions: &[Permission::Read],
        conditional_permissions: None,
        read_only: true,
        destructive: false,
        input_schema: schema_get_related_files,
        handler: ToolHandler::Json(tool_get_related_files),
    },
    ToolSpec {
        name: "add_relation",
        description: "Create an explicit relation between two assets keyed by stable asset_id (survives rescans and moves).",
        base_permissions: &[Permission::Organize],
        conditional_permissions: None,
        read_only: false,
        destructive: false,
        input_schema: schema_add_relation,
        handler: ToolHandler::Json(tool_add_relation),
    },
    ToolSpec {
        name: "remove_relation",
        description: "Remove an explicit asset relation by relation id or by (from_file_id, to_file_id, kind).",
        base_permissions: &[Permission::Organize],
        conditional_permissions: None,
        read_only: false,
        destructive: true,
        input_schema: schema_remove_relation,
        handler: ToolHandler::Json(tool_remove_relation),
    },
    ToolSpec {
        name: "list_relations",
        description: "List explicit asset relations, optionally restricted to relations touching one file's asset.",
        base_permissions: &[Permission::Read],
        conditional_permissions: None,
        read_only: true,
        destructive: false,
        input_schema: schema_list_relations,
        handler: ToolHandler::Json(tool_list_relations),
    },
    ToolSpec {
        name: "get_taxonomy",
        description: "Show an asset's structured IP character taxonomy attributes (character, costume, expression, action, style).",
        base_permissions: &[Permission::Read],
        conditional_permissions: None,
        read_only: true,
        destructive: false,
        input_schema: schema_get_taxonomy,
        handler: ToolHandler::Json(tool_get_taxonomy),
    },
    ToolSpec {
        name: "list_taxonomy_values",
        description: "List distinct taxonomy values with file counts, optionally filtered to one dimension.",
        base_permissions: &[Permission::Read],
        conditional_permissions: None,
        read_only: true,
        destructive: false,
        input_schema: schema_list_taxonomy_values,
        handler: ToolHandler::Json(tool_list_taxonomy_values),
    },
    ToolSpec {
        name: "set_taxonomy",
        description: "Set structured taxonomy attributes (character, costume, expression, action, style) on up to 10000 files; empty string clears a dimension.",
        base_permissions: &[Permission::Organize],
        conditional_permissions: None,
        read_only: false,
        destructive: false,
        input_schema: schema_set_taxonomy,
        handler: ToolHandler::Json(tool_set_taxonomy),
    },
    ToolSpec {
        name: "clear_taxonomy",
        description: "Clear all taxonomy attributes or one dimension on up to 10000 files.",
        base_permissions: &[Permission::Organize],
        conditional_permissions: None,
        read_only: false,
        destructive: false,
        input_schema: schema_clear_taxonomy,
        handler: ToolHandler::Json(tool_clear_taxonomy),
    },
    ToolSpec {
        name: "list_projects",
        description: "List multi-file project assets (Live2D models, generic project manifests) with member counts and linked media counts.",
        base_permissions: &[Permission::Read],
        conditional_permissions: None,
        read_only: true,
        destructive: false,
        input_schema: schema_list_projects,
        handler: ToolHandler::Json(tool_list_projects),
    },
    ToolSpec {
        name: "get_project",
        description: "Show one project asset by project id, asset id or manifest path, including member files with roles and linked media rows.",
        base_permissions: &[Permission::Read],
        conditional_permissions: None,
        read_only: true,
        destructive: false,
        input_schema: schema_get_project,
        handler: ToolHandler::Json(tool_get_project),
    },
    ToolSpec {
        name: "import_metadata",
        description: "Import external generation records from JSON for images without embedded prompts, matching by file_id, asset_id or content_sha256. Existing embedded metadata is skipped unless overwrite=true; per-item unmatched/ambiguous/invalid outcomes.",
        base_permissions: &[Permission::Organize],
        conditional_permissions: None,
        read_only: false,
        destructive: false,
        input_schema: schema_import_metadata,
        handler: ToolHandler::Json(tool_import_metadata),
    },
    ToolSpec {
        name: "list_versions",
        description: "List an asset's version group history with labels and the final marker. NSFW members are excluded unless include_nsfw=true.",
        base_permissions: &[Permission::Read],
        conditional_permissions: None,
        read_only: true,
        destructive: false,
        input_schema: schema_list_versions,
        handler: ToolHandler::Json(tool_list_versions),
    },
    ToolSpec {
        name: "compare_versions",
        description: "Compare a file with its group's final (or other) version, or compare explicit file_ids using the shared comparison semantics.",
        base_permissions: &[Permission::Read],
        conditional_permissions: None,
        read_only: true,
        destructive: false,
        input_schema: schema_compare_versions,
        handler: ToolHandler::Json(tool_compare_versions),
    },
    ToolSpec {
        name: "add_version",
        description: "Add a file as a version in the anchor file's version group.",
        base_permissions: &[Permission::Organize],
        conditional_permissions: None,
        read_only: false,
        destructive: false,
        input_schema: schema_add_version,
        handler: ToolHandler::Json(tool_add_version),
    },
    ToolSpec {
        name: "mark_final_version",
        description: "Mark an asset as its version group's final version (clears the previous final marker).",
        base_permissions: &[Permission::Organize],
        conditional_permissions: None,
        read_only: false,
        destructive: false,
        input_schema: schema_version_target,
        handler: ToolHandler::Json(tool_mark_final_version),
    },
    ToolSpec {
        name: "unmark_final_version",
        description: "Clear an asset's final marker while keeping it in its version group.",
        base_permissions: &[Permission::Organize],
        conditional_permissions: None,
        read_only: false,
        destructive: false,
        input_schema: schema_version_target,
        handler: ToolHandler::Json(tool_unmark_final_version),
    },
    ToolSpec {
        name: "remove_version",
        description: "Remove an asset from its version group (never deletes files).",
        base_permissions: &[Permission::Organize],
        conditional_permissions: None,
        read_only: false,
        destructive: true,
        input_schema: schema_version_target,
        handler: ToolHandler::Json(tool_remove_version),
    },
    ToolSpec {
        name: "get_thumbnail",
        description: "Render one bounded PNG thumbnail (max edge 512 px) and return MCP image content plus file metadata. Requires the preview permission; NSFW media requires include_nsfw=true.",
        base_permissions: &[Permission::Preview],
        conditional_permissions: None,
        read_only: true,
        destructive: false,
        input_schema: schema_get_thumbnail,
        handler: ToolHandler::Image(tool_get_thumbnail),
    },
    ToolSpec {
        name: "get_contact_sheet",
        description: "Render up to 25 numbered thumbnails into one bounded JPEG contact sheet (max edge 2048 px, default 4 columns) and return MCP image content plus the index-to-file/asset mapping. Requires the preview permission; NSFW media requires include_nsfw=true.",
        base_permissions: &[Permission::Preview],
        conditional_permissions: None,
        read_only: true,
        destructive: false,
        input_schema: schema_get_contact_sheet,
        handler: ToolHandler::Image(tool_get_contact_sheet),
    },
    ToolSpec {
        name: "tag_files",
        description: "Attach an existing tag (by name or id) to up to 10000 files. Per-item outcomes; tagging an already-tagged file is a no-op success.",
        base_permissions: &[Permission::Organize],
        conditional_permissions: None,
        read_only: false,
        destructive: false,
        input_schema: schema_tag_files,
        handler: ToolHandler::Json(tool_tag_files_add),
    },
    ToolSpec {
        name: "untag_files",
        description: "Detach a tag (by name or id) from up to 10000 files. Per-item outcomes.",
        base_permissions: &[Permission::Organize],
        conditional_permissions: None,
        read_only: false,
        destructive: false,
        input_schema: schema_tag_files,
        handler: ToolHandler::Json(tool_tag_files_remove),
    },
    ToolSpec {
        name: "create_album",
        description: "Create a user album with an optional description.",
        base_permissions: &[Permission::Organize],
        conditional_permissions: None,
        read_only: false,
        destructive: false,
        input_schema: schema_create_album,
        handler: ToolHandler::Json(tool_create_album),
    },
    ToolSpec {
        name: "rename_album",
        description: "Rename a user album.",
        base_permissions: &[Permission::Organize],
        conditional_permissions: None,
        read_only: false,
        destructive: false,
        input_schema: schema_rename_album,
        handler: ToolHandler::Json(tool_rename_album),
    },
    ToolSpec {
        name: "delete_album",
        description: "Delete a user album and its membership rows. Files and media are never deleted.",
        base_permissions: &[Permission::Organize],
        conditional_permissions: None,
        read_only: false,
        destructive: true,
        input_schema: schema_delete_album,
        handler: ToolHandler::Json(tool_delete_album),
    },
    ToolSpec {
        name: "add_files_to_album",
        description: "Add up to 10000 present files to a user album. Per-item outcomes; already-present files are no-op successes.",
        base_permissions: &[Permission::Organize],
        conditional_permissions: None,
        read_only: false,
        destructive: false,
        input_schema: schema_album_files,
        handler: ToolHandler::Json(tool_add_files_to_album),
    },
    ToolSpec {
        name: "remove_files_from_album",
        description: "Remove up to 10000 files from a user album. Files and media are never deleted.",
        base_permissions: &[Permission::Organize],
        conditional_permissions: None,
        read_only: false,
        destructive: false,
        input_schema: schema_album_files,
        handler: ToolHandler::Json(tool_remove_files_from_album),
    },
    ToolSpec {
        name: "set_rating",
        description: "Set a ten-point rating (1-10) on up to 10000 files; rating 0 clears the rating. Per-item outcomes.",
        base_permissions: &[Permission::Organize],
        conditional_permissions: None,
        read_only: false,
        destructive: false,
        input_schema: schema_set_rating,
        handler: ToolHandler::Json(tool_set_rating),
    },
    ToolSpec {
        name: "set_favorite",
        description: "Set or clear the favorite flag on up to 10000 files. Per-item outcomes.",
        base_permissions: &[Permission::Organize],
        conditional_permissions: None,
        read_only: false,
        destructive: false,
        input_schema: schema_set_favorite,
        handler: ToolHandler::Json(tool_set_favorite),
    },
    ToolSpec {
        name: "set_nsfw",
        description: "Set or clear the NSFW flag on up to 10000 files. Per-item outcomes.",
        base_permissions: &[Permission::Organize],
        conditional_permissions: None,
        read_only: false,
        destructive: false,
        input_schema: schema_set_nsfw,
        handler: ToolHandler::Json(tool_set_nsfw),
    },
    ToolSpec {
        name: "list_jobs",
        description: "List persisted background jobs newest first, optionally filtered by type and state. Reports owner-dead jobs as interrupted.",
        base_permissions: &[Permission::Read],
        conditional_permissions: None,
        read_only: true,
        destructive: false,
        input_schema: schema_list_jobs,
        handler: ToolHandler::Json(tool_list_jobs),
    },
    ToolSpec {
        name: "get_job",
        description: "Get one persisted job's state, progress, checkpoint, parameters, result and recorded required permission set.",
        base_permissions: &[Permission::Read],
        conditional_permissions: None,
        read_only: true,
        destructive: false,
        input_schema: schema_job_id,
        handler: ToolHandler::Json(tool_get_job),
    },
    ToolSpec {
        name: "cancel_job",
        description: "Request cooperative cancellation of a job. Requires the job's full recorded permission set and the pinned library.",
        base_permissions: &[Permission::Read],
        conditional_permissions: None,
        read_only: false,
        destructive: false,
        input_schema: schema_job_id,
        handler: ToolHandler::Json(tool_cancel_job),
    },
    ToolSpec {
        name: "resume_job",
        description: "Re-queue an interrupted, failed or cancelled resumable job and start a detached worker. Requires the job's full recorded permission set and the pinned library; optional wait_seconds waits inline.",
        base_permissions: &[Permission::Read],
        conditional_permissions: None,
        read_only: false,
        destructive: false,
        input_schema: schema_resume_job,
        handler: ToolHandler::Json(tool_resume_job),
    },
    ToolSpec {
        name: "add_folder",
        description: "Register a folder using the app's validation rules: link (read-only), managed vault or pipeline. Rejects missing paths, non-directories and duplicates.",
        base_permissions: &[Permission::Ingest],
        conditional_permissions: None,
        read_only: false,
        destructive: false,
        input_schema: schema_add_folder,
        handler: ToolHandler::Json(tool_add_folder),
    },
    ToolSpec {
        name: "scan_folder",
        description: "Queue a reconciliation scan for one folder or all folders. Returns a detached job handle by default; optional wait_seconds waits inline for up to 300 seconds.",
        base_permissions: &[Permission::Ingest],
        conditional_permissions: None,
        read_only: false,
        destructive: false,
        input_schema: schema_scan_folder,
        handler: ToolHandler::Json(tool_scan_folder),
    },
    ToolSpec {
        name: "import_files",
        description: "Import external files into a managed vault folder using the app's publication rules. Move-import additionally requires the move permission. Dry-run by default; returns a plan that must be executed with dry_run=false and plan_id.",
        base_permissions: &[Permission::Ingest],
        conditional_permissions: Some(conditional_import_permissions),
        read_only: false,
        destructive: true,
        input_schema: schema_import_files,
        handler: ToolHandler::Json(tool_import_files),
    },
    ToolSpec {
        name: "move_files",
        description: "Move up to 10000 files to another folder with linked-folder and shared-sidecar protection. Dry-run by default; returns a plan that must be executed with dry_run=false and plan_id.",
        base_permissions: &[Permission::Move],
        conditional_permissions: None,
        read_only: false,
        destructive: true,
        input_schema: schema_move_files,
        handler: ToolHandler::Json(tool_move_files),
    },
    ToolSpec {
        name: "trash_files",
        description: "Send up to 10000 files to the OS trash (never a permanent delete) with linked-folder and shared-sidecar protection. Dry-run by default; returns a plan that must be executed with dry_run=false and plan_id.",
        base_permissions: &[Permission::Trash],
        conditional_permissions: None,
        read_only: false,
        destructive: true,
        input_schema: schema_trash_files,
        handler: ToolHandler::Json(tool_trash_files),
    },
    ToolSpec {
        name: "cull_files",
        description: "Trash stack draft candidates below min_rating, mirroring cull_stack_drafts: the hero and files at/above the threshold are never selected. This is not a gallery-wide rating cull. Dry-run by default; returns a plan that must be executed with dry_run=false and plan_id.",
        base_permissions: &[Permission::Trash],
        conditional_permissions: None,
        read_only: false,
        destructive: true,
        input_schema: schema_cull_files,
        handler: ToolHandler::Json(tool_cull_files),
    },
    ToolSpec {
        name: "transform_files",
        description: "Transform up to 10000 managed-vault files into an explicit output directory using the app's transform rules; originals are never modified. Existing destinations need overwrite: true plus a conflict plan. Runs as a job (detached handle by default; wait_seconds waits inline).",
        base_permissions: &[Permission::Export],
        conditional_permissions: None,
        read_only: false,
        destructive: true,
        input_schema: schema_transform_files,
        handler: ToolHandler::Json(tool_transform_files),
    },
    ToolSpec {
        name: "export_files",
        description: "Export up to 10000 files into an explicit output directory using the app's filename/format/privacy rules and report per-item output paths. Existing destinations need overwrite: true plus a conflict plan. Runs as a job (detached handle by default; wait_seconds waits inline).",
        base_permissions: &[Permission::Export],
        conditional_permissions: None,
        read_only: false,
        destructive: true,
        input_schema: schema_export_files,
        handler: ToolHandler::Json(tool_export_files),
    },
    ToolSpec {
        name: "export_manifest",
        description: "Write a JSON or CSV manifest of asset identity fields (file_id, asset_id, library_id, root_id, relative_path, content_sha256, availability, storage_backend) for 1 to 100 files.",
        base_permissions: &[Permission::Export],
        conditional_permissions: None,
        read_only: false,
        destructive: true,
        input_schema: schema_export_manifest,
        handler: ToolHandler::Json(tool_export_manifest),
    },
    ToolSpec {
        name: "get_asset_availability",
        description: "Report live availability (local, missing, remote_only), storage backend (local or git_lfs), content hash and Git LFS pointer state for up to 10000 file ids.",
        base_permissions: &[Permission::Read],
        conditional_permissions: None,
        read_only: true,
        destructive: false,
        input_schema: schema_get_asset_availability,
        handler: ToolHandler::Json(tool_get_asset_availability),
    },
    ToolSpec {
        name: "fetch_assets",
        description: "Explicitly materialize Git LFS pointer assets into local files, verifying the pointer's SHA-256 object id and size, then refresh availability.",
        base_permissions: &[Permission::Ingest],
        conditional_permissions: None,
        read_only: false,
        destructive: false,
        input_schema: schema_fetch_assets,
        handler: ToolHandler::Json(tool_fetch_assets),
    },
    ToolSpec {
        name: "semantic_search",
        description: "Text-to-image semantic search over stored embeddings using the configured/installed embedding model. Supports the same folder/album/tag/favorite/NSFW filters as search_files; NSFW items are excluded unless include_nsfw=true.",
        base_permissions: &[Permission::Read],
        conditional_permissions: None,
        read_only: true,
        destructive: false,
        input_schema: schema_semantic_search,
        handler: ToolHandler::Json(tool_semantic_search),
    },
    ToolSpec {
        name: "similar_files",
        description: "Find visually similar files for a file with a stored embedding, ordered by cosine similarity, with optional threshold and NSFW filtering.",
        base_permissions: &[Permission::Read],
        conditional_permissions: None,
        read_only: true,
        destructive: false,
        input_schema: schema_similar_files,
        handler: ToolHandler::Json(tool_similar_files),
    },
    ToolSpec {
        name: "embeddings_status",
        description: "Report the configured/installed embedding model, expected directory, and indexed/unindexed counts per stored model.",
        base_permissions: &[Permission::Read],
        conditional_permissions: None,
        read_only: true,
        destructive: false,
        input_schema: schema_embeddings_status,
        handler: ToolHandler::Json(tool_embeddings_status),
    },
    ToolSpec {
        name: "index_embeddings",
        description: "Index image embeddings for a library or one folder as a resumable job with batched commits. Returns a detached job handle by default; wait_seconds waits inline.",
        base_permissions: &[Permission::Models],
        conditional_permissions: None,
        read_only: false,
        destructive: false,
        input_schema: schema_index_embeddings,
        handler: ToolHandler::Json(tool_index_embeddings),
    },
    ToolSpec {
        name: "autotag_files",
        description: "Run local WD14 auto-tagging on up to 10000 files. Without write it only reports predictions; with write it applies predicted tags and additionally requires the organize permission. Runs as a job (detached handle by default; wait_seconds waits inline).",
        base_permissions: &[Permission::Models],
        conditional_permissions: Some(conditional_autotag_permissions),
        read_only: false,
        destructive: false,
        input_schema: schema_autotag_files,
        handler: ToolHandler::Json(tool_autotag_files),
    },
    ToolSpec {
        name: "download_model",
        description: "Explicitly download a vetted embedding model or a WD14 tagger model into the shared app-data model directories with size/checksum verification. Never starts implicitly; blocked in read-only sessions.",
        base_permissions: &[Permission::Models],
        conditional_permissions: None,
        read_only: false,
        destructive: false,
        input_schema: schema_download_model,
        handler: ToolHandler::Json(tool_download_model),

    },
];

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn state(read_only: bool) -> ServerState {
        let global = GlobalOptions::default();
        let permissions = if read_only {
            PermissionSet::read_only()
        } else {
            PermissionSet::from_requested(&BTreeSet::new())
        };
        ServerState {
            global,
            library_id: "library-test".into(),
            data_dir: PathBuf::new(),
            permissions,
            allowed_libraries: vec![LibraryHandle {
                library_id: "library-test".into(),
                database_path: PathBuf::new(),
                data_dir: PathBuf::new(),
                aliases: vec!["active".into(), "default".into(), "library-test".into()],
                name: Some("test".into()),
            }],
        }
    }

    fn mock_tool(
        name: &'static str,
        base_permissions: &'static [Permission],
        conditional_permissions: Option<ConditionalPermissionFn>,
        handler: JsonToolHandler,
    ) -> ToolSpec {
        ToolSpec {
            name,
            description: "mock",
            base_permissions,
            conditional_permissions,
            read_only: true,
            destructive: false,
            input_schema: no_arguments_schema,
            handler: ToolHandler::Json(handler),
        }
    }

    fn ok_handler(_: &ServerState, _: &ToolArgs) -> Result<Value, ToolError> {
        Ok(json!({ "ok": true }))
    }

    fn no_args_handler(state: &ServerState, args: &ToolArgs) -> Result<Value, ToolError> {
        args.check_allowed(&[])?;
        ok_handler(state, args)
    }

    fn require_preview_when_images(args: &ToolArgs) -> Result<Vec<Permission>, ToolError> {
        if args.optional_bool("include_images")?.unwrap_or(false) {
            Ok(vec![Permission::Preview])
        } else {
            Ok(Vec::new())
        }
    }

    fn test_state_with(permissions: &[Permission]) -> ServerState {
        ServerState {
            global: GlobalOptions::default(),
            library_id: "library-test".into(),
            data_dir: PathBuf::new(),
            permissions: PermissionSet::with_permissions(permissions.iter().copied()),
            allowed_libraries: vec![LibraryHandle {
                library_id: "library-test".into(),
                database_path: PathBuf::new(),
                data_dir: PathBuf::new(),
                aliases: vec!["active".into(), "default".into(), "library-test".into()],
                name: Some("test".into()),
            }],
        }
    }

    #[test]
    fn tools_list_filters_by_permissions_and_annotations_match() {
        let registry = [
            mock_tool("read_tool", &[Permission::Read], None, ok_handler),
            mock_tool("preview_tool", &[Permission::Preview], None, ok_handler),
            mock_tool(
                "move_import",
                &[Permission::Ingest, Permission::Move],
                None,
                ok_handler,
            ),
        ];
        let read_only = PermissionSet::read_only();
        let listed = list_tools_result(&registry, &read_only);
        let names: Vec<&str> = listed["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|tool| tool["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, vec!["read_tool"]);
        assert_eq!(listed["tools"][0]["annotations"]["readOnlyHint"], true);
        assert_eq!(listed["tools"][0]["annotations"]["destructiveHint"], false);

        let preview = PermissionSet::with_permissions([Permission::Preview]);
        let listed = list_tools_result(&registry, &preview);
        let names: Vec<&str> = listed["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|tool| tool["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, vec!["read_tool", "preview_tool"]);
    }

    #[test]
    fn unpermitted_known_tool_returns_permission_denied_result() {
        let registry = [mock_tool(
            "preview_tool",
            &[Permission::Preview],
            None,
            ok_handler,
        )];
        let state = test_state_with(&[Permission::Read]);
        let outcome = dispatch_tool_call(&registry, &state, "preview_tool", Map::new());
        let error = match outcome {
            Err(CallError::Tool(error)) => error,
            _ => panic!("expected permission_denied tool error"),
        };
        assert_eq!(error.code, "permission_denied");
        assert!(error.message.contains("preview"));
    }

    #[test]
    fn unknown_tool_is_a_protocol_invalid_params_error() {
        let registry = [mock_tool(
            "read_tool",
            &[Permission::Read],
            None,
            ok_handler,
        )];
        let state = test_state_with(&[Permission::Read]);
        let error = match dispatch_tool_call(&registry, &state, "secrets_tool", Map::new()) {
            Err(CallError::Protocol(error)) => error,
            _ => panic!("expected unknown-tool protocol error"),
        };
        assert_eq!(error.code, JSONRPC_INVALID_PARAMS);
    }

    #[test]
    fn combined_permissions_are_enforced_on_tool_calls() {
        let registry = [
            mock_tool(
                "move_import",
                &[Permission::Ingest, Permission::Move],
                None,
                ok_handler,
            ),
            mock_tool(
                "compare_images",
                &[Permission::Read],
                Some(require_preview_when_images),
                ok_handler,
            ),
        ];

        let ingest_only = test_state_with(&[Permission::Ingest]);
        let error = match dispatch_tool_call(&registry, &ingest_only, "move_import", Map::new()) {
            Err(CallError::Tool(error)) => error,
            _ => panic!("expected missing move permission"),
        };
        assert_eq!(error.code, "permission_denied");
        assert!(error.message.contains("move"));

        let ingest_and_move = test_state_with(&[Permission::Ingest, Permission::Move]);
        assert!(dispatch_tool_call(&registry, &ingest_and_move, "move_import", Map::new()).is_ok());

        let read_only = test_state_with(&[Permission::Read]);
        let mut arguments = Map::new();
        arguments.insert("include_images".into(), json!(true));
        let error =
            match dispatch_tool_call(&registry, &read_only, "compare_images", arguments.clone()) {
                Err(CallError::Tool(error)) => error,
                _ => panic!("expected preview permission denial for image compare"),
            };
        assert_eq!(error.code, "permission_denied");
        assert!(error.message.contains("preview"));

        let with_preview = test_state_with(&[Permission::Preview]);
        assert!(dispatch_tool_call(&registry, &with_preview, "compare_images", arguments).is_ok());
    }

    #[test]
    fn library_selector_rejects_other_libraries_and_accepts_pinned_names() {
        let registry = [mock_tool(
            "read_tool",
            &[Permission::Read],
            None,
            ok_handler,
        )];
        let state = test_state_with(&[Permission::Read]);

        let mut arguments = Map::new();
        arguments.insert("library".into(), json!("other"));
        let error = match dispatch_tool_call(&registry, &state, "read_tool", arguments) {
            Err(CallError::Tool(error)) => error,
            _ => panic!("expected library_not_allowed"),
        };
        assert_eq!(error.code, "library_not_allowed");

        for accepted in ["active", "default", "library-test"] {
            let mut arguments = Map::new();
            arguments.insert("library".into(), json!(accepted));
            assert!(dispatch_tool_call(&registry, &state, "read_tool", arguments).is_ok());
        }
    }

    #[test]
    fn malformed_arguments_are_protocol_invalid_params_errors() {
        let registry = [mock_tool(
            "read_tool",
            &[Permission::Read],
            None,
            no_args_handler,
        )];
        let state = test_state_with(&[Permission::Read]);
        let mut arguments = Map::new();
        arguments.insert("unexpected".into(), json!(1));
        let error = match dispatch_tool_call(&registry, &state, "read_tool", arguments) {
            Err(CallError::Protocol(error)) => error,
            _ => panic!("expected invalid params protocol error"),
        };
        assert_eq!(error.code, JSONRPC_INVALID_PARAMS);
    }

    #[test]
    fn read_only_flag_wins_over_allow_when_starting_permissions() {
        // The permission set construction mirrors ServerState::start.
        let requested = BTreeSet::from([Permission::Preview, Permission::Export]);
        assert!(PermissionSet::from_requested(&requested).allows(Permission::Preview));
        let read_only = PermissionSet::read_only();
        assert!(!read_only.allows(Permission::Preview));
        assert!(read_only.allows(Permission::Read));
        let _ = state(true);
    }

    #[test]
    fn parse_and_handle_unknown_method_and_notifications() {
        let state = test_state_with(&[Permission::Read]);
        let notification = json!({
            "jsonrpc": "2.0",
            "method": "notifications/initialized",
        });
        assert!(state.handle_message(notification, TOOLS).is_none());

        let request = json!({
            "jsonrpc": "2.0",
            "id": 7,
            "method": "does/not/exist",
        });
        let response = state.handle_message(request, TOOLS).unwrap();
        assert_eq!(response["id"], 7);
        assert_eq!(response["error"]["code"], JSONRPC_METHOD_NOT_FOUND);

        let parse_error = state.handle_line("{not json").unwrap();
        assert_eq!(parse_error["error"]["code"], JSONRPC_PARSE_ERROR);
    }

    #[test]
    fn initialize_negotiates_supported_protocol_version() {
        let state = test_state_with(&[Permission::Read]);
        let request = json!({
            "jsonrpc": "2.0",
            "id": "init-1",
            "method": "initialize",
            "params": { "protocolVersion": "2025-03-26", "capabilities": {}, "clientInfo": {"name":"test","version":"1"} }
        });
        let response = state.handle_message(request, TOOLS).unwrap();
        assert_eq!(response["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(
            response["result"]["capabilities"]["tools"]["listChanged"],
            false
        );
        assert_eq!(response["result"]["serverInfo"]["name"], "omera-cli");

        let unknown_version = json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "initialize",
            "params": { "protocolVersion": "2099-01-01" }
        });
        let response = state.handle_message(unknown_version, TOOLS).unwrap();
        assert_eq!(
            response["result"]["protocolVersion"],
            DEFAULT_PROTOCOL_VERSION
        );
    }

    #[test]
    fn compare_and_duplicate_search_helpers_validate_bounds() {
        let args = ToolArgs {
            raw: Map::from_iter([("file_ids".to_string(), json!([1, 2]))]),
        };
        assert_eq!(
            args.required_id_array("file_ids", 2, 10).unwrap(),
            vec![1, 2]
        );
        let too_many = ToolArgs {
            raw: Map::from_iter([(
                "file_ids".to_string(),
                json!((1..=101).collect::<Vec<i64>>()),
            )]),
        };
        assert!(too_many.required_id_array("file_ids", 1, 100).is_err());
        let bad_type = ToolArgs {
            raw: Map::from_iter([("file_ids".to_string(), json!(["x"]))]),
        };
        assert!(bad_type.required_id_array("file_ids", 1, 100).is_err());
    }
}
