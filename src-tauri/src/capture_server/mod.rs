//! The loopback capture endpoint (`/v1/capture`).
//!
//! Security boundary, not a convenience:
//!
//! - bound to `127.0.0.1` only, and started only when the user enables capture;
//! - every request needs a per-install pairing token whose secret lives in the
//!   OS credential store, with revocation and a last-used timestamp;
//! - the body is capped at 64 MiB before and during the read;
//! - the bytes are sniffed and must agree with the declared content type;
//! - writes go only into a managed vault, never a linked folder;
//! - the URL path resolves the host and refuses every private, loopback and
//!   link-local address, including after redirects.

pub mod policy;
pub mod token;

use std::net::{Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use axum::extract::{DefaultBodyLimit, Multipart, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use omera_domain::Container;
use omera_scan::ingest::{
    ingest_bytes, resolve_destination, CaptureVault, DuplicatePolicy, IngestBytes, IngestChannel,
    IngestOutcome, IngestRequest, IngestStatus,
};
use omera_storage::Database;
use serde::{Deserialize, Serialize};

use policy::{
    acceptable_content_type, declared_length_within_cap, declared_type_matches,
    extension_supported, validate_capture_url, CaptureRejection, MAX_BODY_BYTES,
    MIN_EXTENSION_VERSION, URL_FETCH_TIMEOUT,
};
use token::PairingStore;

/// Result of one capture request, returned to the extension.
#[derive(Debug, Clone, Serialize)]
pub struct CaptureResponse {
    /// Protocol version served.
    pub version: u32,
    /// Minimum extension version still accepted.
    pub min_extension_version: &'static str,
    /// What happened to each item.
    pub items: Vec<IngestOutcome>,
    /// Whether the bytes matched an existing library item.
    pub duplicate: bool,
}

/// Error body the extension shows in its toast.
#[derive(Debug, Clone, Serialize)]
pub struct CaptureError {
    /// Stable code (`missing_token`, `too_large`, …).
    pub code: &'static str,
    /// Human-readable reason.
    pub message: String,
    /// Minimum extension version, included in an `outdated_extension` answer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_extension_version: Option<&'static str>,
}

impl CaptureRejection {
    /// The HTTP response for this rejection.
    pub fn response(&self) -> Response {
        let status = match self {
            Self::MissingToken | Self::InvalidToken => StatusCode::UNAUTHORIZED,
            Self::OutdatedExtension => StatusCode::UPGRADE_REQUIRED,
            Self::TooLarge => StatusCode::PAYLOAD_TOO_LARGE,
            Self::UnsupportedType | Self::UnsupportedContent => StatusCode::UNSUPPORTED_MEDIA_TYPE,
            Self::ForbiddenUrl(_) => StatusCode::BAD_REQUEST,
            Self::BadDestination(_) => StatusCode::UNPROCESSABLE_ENTITY,
        };
        let body = CaptureError {
            code: self.code(),
            message: self.message(),
            min_extension_version: matches!(self, Self::OutdatedExtension)
                .then_some(MIN_EXTENSION_VERSION),
        };
        (status, Json(body)).into_response()
    }
}

/// What the server can reach.
#[derive(Clone)]
pub struct CaptureContext {
    /// Path to the SQLite database; each request opens its own connection.
    pub database_path: PathBuf,
    /// Pairing tokens, cached in memory from the credential store.
    pub pairings: Arc<PairingStore>,
}

impl CaptureContext {
    /// Build a context, loading pairing secrets from the credential store.
    pub fn new(database_path: PathBuf) -> Result<Self, String> {
        let database = Database::connect(&database_path).map_err(|error| error.to_string())?;
        let pairings = PairingStore::load(
            database
                .list_capture_pairings()
                .map_err(|e| e.to_string())?,
        );
        Ok(Self {
            database_path,
            pairings: Arc::new(pairings),
        })
    }

    fn database(&self) -> Result<Database, String> {
        Database::connect(&self.database_path).map_err(|error| error.to_string())
    }
}

/// The running listener.
pub struct CaptureServer {
    shutdown: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
    /// The address actually bound; always loopback.
    pub address: SocketAddr,
}

impl CaptureServer {
    /// Bind `127.0.0.1:port` and serve until [`stop`](Self::stop).
    ///
    /// A port of `0` asks the OS for a free port and reports the real one.
    pub fn start(context: CaptureContext, port: u16) -> Result<Self, String> {
        let app = router(Arc::new(AppState { context }));
        let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
        let listener = std::net::TcpListener::bind(address)
            .map_err(|error| format!("Could not bind 127.0.0.1:{port}: {error}"))?;
        let bound = listener.local_addr().map_err(|error| error.to_string())?;
        if !bound.ip().is_loopback() {
            return Err("The capture listener bound a non-loopback address".to_string());
        }
        listener
            .set_nonblocking(true)
            .map_err(|error| error.to_string())?;

        let shutdown = Arc::new(AtomicBool::new(false));
        let shutdown_thread = shutdown.clone();
        let thread = std::thread::Builder::new()
            .name("omera-capture".to_string())
            .spawn(move || {
                let runtime = match tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(2)
                    .enable_all()
                    .build()
                {
                    Ok(runtime) => runtime,
                    Err(error) => {
                        eprintln!("capture endpoint runtime failed: {error}");
                        return;
                    }
                };
                runtime.block_on(async move {
                    let listener = match tokio::net::TcpListener::from_std(listener) {
                        Ok(listener) => listener,
                        Err(error) => {
                            eprintln!("capture endpoint listener failed: {error}");
                            return;
                        }
                    };
                    let server = axum::serve(listener, app).with_graceful_shutdown(async move {
                        while !shutdown_thread.load(Ordering::SeqCst) {
                            tokio::time::sleep(Duration::from_millis(100)).await;
                        }
                    });
                    if let Err(error) = server.await {
                        eprintln!("capture endpoint stopped: {error}");
                    }
                });
            })
            .map_err(|error| format!("Could not start the capture thread: {error}"))?;

        Ok(Self {
            shutdown,
            thread: Some(thread),
            address: bound,
        })
    }

    /// Ask the listener to stop and wait briefly for its thread.
    pub fn stop(mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

struct AppState {
    context: CaptureContext,
}

fn router(state: Arc<AppState>) -> Router {
    Router::new()
        .route("/v1/health", get(health))
        .route(
            "/v1/capture",
            post(capture_upload).options(capture_preflight),
        )
        .route(
            "/v1/capture/url",
            post(capture_url).options(capture_preflight),
        )
        .route("/v1/folders", get(folders).options(capture_preflight))
        // The cap applies to the whole body, including multipart framing.
        .layer(DefaultBodyLimit::max(MAX_BODY_BYTES as usize))
        .with_state(state)
}

#[derive(Debug, Serialize)]
struct Health {
    version: u32,
    min_extension_version: &'static str,
    ok: bool,
}

async fn health(headers: HeaderMap) -> Response {
    // The extension popup reads this from its own origin, so it needs the same
    // CORS acknowledgement the capture routes send. No token: the answer
    // carries no library data and the endpoint is loopback-only.
    let mut response = Json(Health {
        version: policy::ENDPOINT_VERSION,
        min_extension_version: MIN_EXTENSION_VERSION,
        ok: true,
    })
    .into_response();
    apply_cors(&mut response, &headers);
    response
}

async fn capture_preflight(headers: HeaderMap) -> Response {
    let mut response = StatusCode::NO_CONTENT.into_response();
    apply_cors(&mut response, &headers);
    response
}

/// The folders the extension may choose as a destination.
///
/// Only managed vaults are listed: capture cannot write into a linked folder,
/// so offering one would produce a destination the endpoint then refuses. No
/// token is required, and the answer is a name/id list only — no paths, no
/// counts, no library data.
async fn folders(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    let mut response = folders_inner(&state).await;
    apply_cors(&mut response, &headers);
    response
}

async fn folders_inner(state: &AppState) -> Response {
    let database = match state.context.database() {
        Ok(database) => database,
        Err(error) => return internal(error),
    };
    let listing = match database.list_folders() {
        Ok(folders) => folders
            .into_iter()
            .filter(|folder| folder.folder_type == "managed")
            .map(|folder| FolderChoice {
                id: folder.id,
                name: std::path::Path::new(&folder.path)
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| folder.path.clone()),
            })
            .collect(),
        Err(error) => return internal(error.to_string()),
    };
    Json(FolderList { folders: listing }).into_response()
}

#[derive(Debug, Serialize)]
struct FolderChoice {
    id: i64,
    name: String,
}

#[derive(Debug, Serialize)]
struct FolderList {
    folders: Vec<FolderChoice>,
}

/// CORS for the extension origin only.
///
/// The pairing token is the actual authentication; this is defense in depth.
fn apply_cors(response: &mut Response, request: &HeaderMap) {
    let origin = request
        .get("origin")
        .and_then(|value| value.to_str().ok())
        .filter(|value| {
            value.starts_with("chrome-extension://") || value.starts_with("extension://")
        })
        .and_then(|value| HeaderValue::from_str(value).ok());
    if let Some(origin) = origin {
        let headers = response.headers_mut();
        headers.insert("access-control-allow-origin", origin);
        headers.insert(
            "access-control-allow-methods",
            HeaderValue::from_static("GET, POST, OPTIONS"),
        );
        headers.insert(
            "access-control-allow-headers",
            HeaderValue::from_static("authorization, content-type, x-omera-version, x-omera-source-url, x-omera-source-title"),
        );
        headers.insert("vary", HeaderValue::from_static("origin"));
    }
    // Chrome's Private Network Access requires an explicit acknowledgement
    // before a page may reach a loopback address.
    response.headers_mut().insert(
        "access-control-allow-private-network",
        HeaderValue::from_static("true"),
    );
}

/// Query parameters shared by both capture routes.
#[derive(Debug, Deserialize)]
struct CaptureQuery {
    /// Destination folder id; omitted means the Inbox.
    folder_id: Option<i64>,
    /// `keep` stores another copy; anything else reuses an existing match.
    duplicate: Option<String>,
}

impl CaptureQuery {
    fn policy(&self) -> DuplicatePolicy {
        match self.duplicate.as_deref() {
            Some("keep") => DuplicatePolicy::KeepCopy,
            _ => DuplicatePolicy::ReuseExisting,
        }
    }
}

/// Headers that carry provenance from the browser.
struct Provenance {
    source_url: Option<String>,
    source_title: Option<String>,
}

impl Provenance {
    fn from_headers(headers: &HeaderMap) -> Self {
        let read = |name: &str| {
            headers
                .get(name)
                .and_then(|value| value.to_str().ok())
                .map(|value| value.chars().take(2048).collect::<String>())
        };
        Self {
            source_url: read("x-omera-source-url"),
            source_title: read("x-omera-source-title"),
        }
    }
}

async fn capture_upload(
    State(state): State<Arc<AppState>>,
    Query(query): Query<CaptureQuery>,
    headers: HeaderMap,
    multipart: Multipart,
) -> Response {
    let mut response = capture_upload_inner(&state, &query, &headers, multipart).await;
    apply_cors(&mut response, &headers);
    response
}

async fn capture_upload_inner(
    state: &AppState,
    query: &CaptureQuery,
    headers: &HeaderMap,
    mut multipart: Multipart,
) -> Response {
    let declared = headers
        .get("content-length")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok());
    if !declared_length_within_cap(declared) {
        return CaptureRejection::TooLarge.response();
    }
    let database = match state.context.database() {
        Ok(database) => database,
        Err(error) => return internal(error),
    };
    if let Err(rejection) = authorize(&state.context, &database, headers) {
        return rejection.response();
    }
    let destination = match resolve_destination(&database, query.folder_id) {
        Ok(destination) => destination,
        Err(error) => return CaptureRejection::BadDestination(error).response(),
    };

    while let Ok(Some(field)) = multipart.next_field().await {
        let name = field.name().unwrap_or_default().to_string();
        if name != "file" && name != "image" {
            continue;
        }
        let content_type = field.content_type().map(str::to_string);
        let filename = field.file_name().unwrap_or("capture").to_string();
        if !acceptable_content_type(content_type.as_deref()) {
            return CaptureRejection::UnsupportedType.response();
        }
        let data = match field.bytes().await {
            Ok(data) => data,
            Err(_) => return CaptureRejection::TooLarge.response(),
        };
        let Some(container) = omera_metadata::detect_container(&data)
            .filter(|container| *container != Container::Txt)
        else {
            return CaptureRejection::UnsupportedContent.response();
        };
        if !declared_type_matches(content_type.as_deref(), container) {
            return CaptureRejection::UnsupportedType.response();
        }
        return store(
            &database,
            &destination,
            query,
            container,
            &filename,
            &data,
            Provenance::from_headers(headers),
        );
    }
    CaptureRejection::UnsupportedContent.response()
}

#[derive(Debug, Deserialize)]
struct UrlPayload {
    /// The page URL whose image should be captured.
    url: String,
}

async fn capture_url(
    State(state): State<Arc<AppState>>,
    Query(query): Query<CaptureQuery>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    let mut response = capture_url_inner(&state, &query, &headers, body).await;
    apply_cors(&mut response, &headers);
    response
}

async fn capture_url_inner(
    state: &AppState,
    query: &CaptureQuery,
    headers: &HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    let payload: UrlPayload = match serde_json::from_slice(&body) {
        Ok(payload) => payload,
        Err(_) => return CaptureRejection::UnsupportedContent.response(),
    };
    let database = match state.context.database() {
        Ok(database) => database,
        Err(error) => return internal(error),
    };
    if let Err(rejection) = authorize(&state.context, &database, headers) {
        return rejection.response();
    }
    // Validate after authentication so an unpaired caller learns nothing about
    // which URLs the endpoint would accept.
    let url = match validate_capture_url(&payload.url) {
        Ok(url) => url,
        Err(rejection) => return rejection.response(),
    };
    let destination = match resolve_destination(&database, query.folder_id) {
        Ok(destination) => destination,
        Err(error) => return CaptureRejection::BadDestination(error).response(),
    };
    let fetched = match fetch_limited(&UreqFetch::new(), url.as_str()) {
        Ok(fetched) => fetched,
        Err(rejection) => return rejection.response(),
    };
    let Some(container) = omera_metadata::detect_container(&fetched.bytes)
        .filter(|container| *container != Container::Txt)
    else {
        return CaptureRejection::UnsupportedContent.response();
    };
    let name = fetched.filename.unwrap_or_else(|| "capture".to_string());
    store(
        &database,
        &destination,
        query,
        container,
        &name,
        &fetched.bytes,
        Provenance {
            source_url: Some(payload.url),
            source_title: Provenance::from_headers(headers).source_title,
        },
    )
}

/// Check the bearer token and the extension's version handshake.
fn authorize(
    context: &CaptureContext,
    database: &Database,
    headers: &HeaderMap,
) -> Result<(), CaptureRejection> {
    let provided = headers
        .get("authorization")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .ok_or(CaptureRejection::MissingToken)?;
    let Some(pairing_id) = context.pairings.matched_id(provided) else {
        return Err(CaptureRejection::InvalidToken);
    };
    let reported = headers
        .get("x-omera-version")
        .and_then(|value| value.to_str().ok());
    if !extension_supported(reported) {
        return Err(CaptureRejection::OutdatedExtension);
    }
    // A last-used timestamp is shown in Settings; failing to write it must not
    // reject an otherwise valid capture.
    let _ = database.touch_capture_pairing(pairing_id);
    Ok(())
}

/// Publish verified bytes and build the response.
fn store(
    database: &Database,
    destination: &(Option<PathBuf>, CaptureVault),
    query: &CaptureQuery,
    container: Container,
    name: &str,
    bytes: &[u8],
    provenance: Provenance,
) -> Response {
    let _ = container;
    let canceled = || false;
    let request = IngestRequest {
        destination_dir: destination.0.as_deref(),
        vault: &destination.1,
        folder_id: query.folder_id,
        channel: IngestChannel::Extension,
        duplicate_policy: query.policy(),
        canceled: &canceled,
    };
    let item = IngestBytes {
        name,
        bytes,
        source_url: provenance.source_url.as_deref(),
        source_title: provenance.source_title.as_deref(),
    };
    match ingest_bytes(database, &request, &item) {
        Ok(outcome) => Json(CaptureResponse {
            version: policy::ENDPOINT_VERSION,
            min_extension_version: MIN_EXTENSION_VERSION,
            duplicate: outcome.status == IngestStatus::Duplicate,
            items: vec![outcome],
        })
        .into_response(),
        Err(error) => internal(error),
    }
}

/// A fetched URL body, bounded in memory.
#[derive(Debug)]
struct Fetched {
    bytes: Vec<u8>,
    filename: Option<String>,
}

/// One HTTP response, already bounded.
struct FetchResponse {
    status: u16,
    location: Option<String>,
    body: Vec<u8>,
    /// The body exceeded the cap and was cut off at `MAX_BODY_BYTES + 1`.
    truncated: bool,
}

/// Transport seam for the URL capture path.
///
/// Split out so the redirect and size rules can be tested without a network or
/// a listener on a private address (which the SSRF guard would refuse).
trait UrlFetch {
    fn get(&self, url: &str) -> Result<FetchResponse, CaptureRejection>;
}

/// The production transport: `ureq`, with redirects disabled so each hop is
/// re-validated by [`fetch_limited`].
struct UreqFetch {
    agent: ureq::Agent,
}

impl UreqFetch {
    fn new() -> Self {
        Self {
            agent: ureq::AgentBuilder::new()
                .redirects(0)
                .timeout(URL_FETCH_TIMEOUT)
                .build(),
        }
    }
}

impl UrlFetch for UreqFetch {
    fn get(&self, url: &str) -> Result<FetchResponse, CaptureRejection> {
        let result = self
            .agent
            .get(url)
            .set("Accept", "image/*,video/*;q=0.9")
            .call();
        let response = match result {
            Ok(response) => response,
            // ureq reports 3xx as an error when redirects are disabled.
            Err(ureq::Error::Status(_, response)) => response,
            Err(_) => {
                return Err(CaptureRejection::ForbiddenUrl(
                    "the image could not be fetched",
                ))
            }
        };
        let status = response.status();
        let location = response.header("location").map(str::to_string);
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(
            &mut std::io::Read::take(response.into_reader(), MAX_BODY_BYTES + 1),
            &mut bytes,
        )
        .map_err(|_| CaptureRejection::ForbiddenUrl("the image could not be read"))?;
        let truncated = bytes.len() as u64 > MAX_BODY_BYTES;
        Ok(FetchResponse {
            status,
            location,
            body: bytes,
            truncated,
        })
    }
}

/// Fetch a URL with the SSRF rules applied at every hop.
///
/// Redirects are followed manually so each target is re-validated, and the body
/// is bounded by the transport so `Content-Length` is never trusted.
fn fetch_limited(fetch: &dyn UrlFetch, raw: &str) -> Result<Fetched, CaptureRejection> {
    let mut url = validate_capture_url(raw)?;
    for _ in 0..=policy::MAX_REDIRECTS {
        let response = fetch.get(url.as_str())?;
        if (300..400).contains(&response.status) {
            let location = response
                .location
                .ok_or(CaptureRejection::ForbiddenUrl("a redirect had no target"))?;
            let next = url
                .join(&location)
                .map_err(|_| CaptureRejection::ForbiddenUrl("a redirect was not a valid URL"))?;
            url = validate_capture_url(next.as_str())?;
            continue;
        }
        if response.truncated {
            return Err(CaptureRejection::TooLarge);
        }
        let filename = url
            .path_segments()
            .and_then(|mut segments| segments.next_back())
            .filter(|segment| !segment.is_empty())
            .map(|segment| segment.to_string());
        return Ok(Fetched {
            bytes: response.body,
            filename,
        });
    }
    Err(CaptureRejection::ForbiddenUrl("too many redirects"))
}

fn internal(message: String) -> Response {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(CaptureError {
            code: "internal",
            message,
            min_extension_version: None,
        }),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn health_reports_the_contract_version() {
        let health = Health {
            version: policy::ENDPOINT_VERSION,
            min_extension_version: MIN_EXTENSION_VERSION,
            ok: true,
        };
        assert_eq!(health.version, 1);
        assert!(health.ok);
    }

    #[test]
    fn cors_allows_only_extension_origins() {
        let mut response = StatusCode::NO_CONTENT.into_response();
        let mut headers = HeaderMap::new();
        headers.insert("origin", HeaderValue::from_static("chrome-extension://abc"));
        apply_cors(&mut response, &headers);
        assert_eq!(
            response
                .headers()
                .get("access-control-allow-origin")
                .unwrap(),
            "chrome-extension://abc"
        );
        assert_eq!(
            response
                .headers()
                .get("access-control-allow-private-network")
                .unwrap(),
            "true"
        );

        let mut page = StatusCode::NO_CONTENT.into_response();
        let mut headers = HeaderMap::new();
        headers.insert("origin", HeaderValue::from_static("https://evil.example"));
        apply_cors(&mut page, &headers);
        assert!(page.headers().get("access-control-allow-origin").is_none());
    }

    #[test]
    fn rejection_statuses_match_their_cause() {
        assert_eq!(
            CaptureRejection::MissingToken.response().status(),
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            CaptureRejection::TooLarge.response().status(),
            StatusCode::PAYLOAD_TOO_LARGE
        );
        assert_eq!(
            CaptureRejection::OutdatedExtension.response().status(),
            StatusCode::UPGRADE_REQUIRED
        );
    }

    #[test]
    fn duplicate_query_defaults_to_reuse() {
        let reuse = CaptureQuery {
            folder_id: None,
            duplicate: None,
        };
        assert_eq!(reuse.policy(), DuplicatePolicy::ReuseExisting);
        let keep = CaptureQuery {
            folder_id: None,
            duplicate: Some("keep".into()),
        };
        assert_eq!(keep.policy(), DuplicatePolicy::KeepCopy);
    }
}

#[cfg(test)]
mod endpoint_tests {
    //! Live tests against a real loopback listener: binding, authentication,
    //! the version handshake, the size cap, type disagreement and the write
    //! path are exercised end to end over a socket.

    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpStream;
    use tempfile::TempDir;

    const PNG: &[u8] = &[
        0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13, b'I', b'H', b'D', b'R',
    ];
    const BOUNDARY: &str = "omera-boundary";

    struct Fixture {
        _temp: TempDir,
        server: CaptureServer,
        token: String,
        database_path: PathBuf,
        folder_id: i64,
        vault_root: PathBuf,
    }

    impl Fixture {
        fn new() -> Self {
            let temp = tempfile::tempdir().unwrap();
            let database_path = temp.path().join("omera.db");
            let database = Database::connect(&database_path).unwrap();
            let vault_root = temp.path().join("vault");
            std::fs::create_dir_all(&vault_root).unwrap();
            let folder = database
                .add_folder_with_mode(
                    vault_root.to_string_lossy().as_ref(),
                    "managed",
                    None,
                    None,
                    None,
                    true,
                )
                .unwrap();
            let store = Arc::new(token::PairingStore::default());
            let token = token::generate_token();
            store.add(1, "keyring:test", &token);
            let context = CaptureContext {
                database_path: database_path.clone(),
                pairings: store,
            };
            let server = CaptureServer::start(context, 0).unwrap();
            Self {
                _temp: temp,
                server,
                token,
                database_path,
                folder_id: folder.id,
                vault_root,
            }
        }

        fn database(&self) -> Database {
            Database::connect(&self.database_path).unwrap()
        }

        fn request(
            &self,
            method: &str,
            path: &str,
            headers: &[(&str, String)],
            body: &[u8],
        ) -> (u16, String) {
            self.request_with_raw_headers(method, path, headers, body.len(), body)
        }

        /// Send a request with an independently chosen `Content-Length`, so a
        /// lying or absent length can be exercised the way a hostile caller
        /// would send one.
        fn request_with_raw_headers(
            &self,
            method: &str,
            path: &str,
            headers: &[(&str, String)],
            content_length: usize,
            body: &[u8],
        ) -> (u16, String) {
            let mut stream = TcpStream::connect(self.server.address).unwrap();
            let mut request = format!(
                "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\nContent-Length: {content_length}\r\n"
            );
            for (name, value) in headers {
                request.push_str(&format!("{name}: {value}\r\n"));
            }
            request.push_str("\r\n");
            stream.write_all(request.as_bytes()).unwrap();
            // The server rejects an oversized/bad request (for example an
            // invalid token) before consuming the body and closes the socket
            // while we are still sending it. Writing every byte can then fail
            // with EPIPE/ECONNRESET on macOS; continue reading the response
            // status the server actually produced instead of unwrapping.
            // Do not half-close before reading: TCP resets can discard the
            // unread response body on macOS.
            if let Err(error) = stream.write_all(body) {
                assert!(
                    matches!(
                        error.kind(),
                        std::io::ErrorKind::BrokenPipe
                            | std::io::ErrorKind::ConnectionReset
                            | std::io::ErrorKind::ConnectionAborted
                    ),
                    "failed to send request: {error}"
                );
            }
            let mut response = String::new();
            if let Err(error) = stream.read_to_string(&mut response) {
                // A reset after the response bytes arrived is still usable;
                // a reset before any bytes is a real failure.
                assert!(
                    !response.is_empty() || error.kind() != std::io::ErrorKind::ConnectionReset,
                    "failed to read response: {error}"
                );
            }
            let status = response
                .split_whitespace()
                .nth(1)
                .and_then(|value| value.parse().ok())
                .unwrap_or(0);
            (status, response)
        }

        fn auth_headers(&self) -> Vec<(&'static str, String)> {
            vec![
                ("Authorization", format!("Bearer {}", self.token)),
                ("X-Omera-Version", "0.9.0".to_string()),
            ]
        }

        fn multipart_body(&self, content_type: &str, bytes: &[u8], filename: &str) -> Vec<u8> {
            let mut body = Vec::new();
            body.extend_from_slice(format!("--{BOUNDARY}\r\n").as_bytes());
            body.extend_from_slice(
                format!(
                    "Content-Disposition: form-data; name=\"file\"; filename=\"{filename}\"\r\n"
                )
                .as_bytes(),
            );
            body.extend_from_slice(format!("Content-Type: {content_type}\r\n\r\n").as_bytes());
            body.extend_from_slice(bytes);
            body.extend_from_slice(format!("\r\n--{BOUNDARY}--\r\n").as_bytes());
            body
        }

        fn multipart(
            &self,
            headers: &mut Vec<(&'static str, String)>,
            content_type: &str,
        ) -> (u16, String) {
            let body = self.multipart_body(content_type, PNG, "shot.png");
            headers.push((
                "Content-Type",
                format!("multipart/form-data; boundary={BOUNDARY}"),
            ));
            self.request("POST", "/v1/capture", headers, &body)
        }

        fn first_indexed_path(&self) -> Option<PathBuf> {
            self.database()
                .search_files(&omera_domain::SearchCriteria::default())
                .unwrap()
                .first()
                .map(|file| PathBuf::from(&file.path))
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            self.server.shutdown.store(true, Ordering::SeqCst);
        }
    }

    #[test]
    fn binds_loopback_and_answers_health() {
        let fixture = Fixture::new();
        assert!(fixture.server.address.ip().is_loopback());
        let (status, body) = fixture.request("GET", "/v1/health", &[], b"");
        assert_eq!(status, 200);
        assert!(body.contains("\"version\":1"));
    }

    #[test]
    fn health_and_folders_answer_cors_for_the_extension_origin() {
        let fixture = Fixture::new();
        let origin = vec![("Origin", "chrome-extension://abc".to_string())];
        let (status, body) = fixture.request("GET", "/v1/health", &origin, b"");
        assert_eq!(status, 200);
        assert!(body.contains("\"min_extension_version\""));

        let (status, body) = fixture.request("GET", "/v1/folders", &origin, b"");
        assert_eq!(status, 200, "{body}");
        assert!(
            body.contains(&format!("\"id\":{}", fixture.folder_id)),
            "{body}"
        );
    }

    #[test]
    fn the_folder_choices_are_managed_vaults_only() {
        let fixture = Fixture::new();
        let linked_path = fixture._temp.path().join("linked-choice");
        std::fs::create_dir_all(&linked_path).unwrap();
        fixture
            .database()
            .add_folder(linked_path.to_string_lossy().as_ref())
            .unwrap();
        let (status, body) = fixture.request("GET", "/v1/folders", &[], b"");
        assert_eq!(status, 200, "{body}");
        assert!(body.contains("\"vault\""), "{body}");
        assert!(!body.contains("linked-choice"), "{body}");
    }

    #[test]
    fn a_request_without_a_token_is_rejected() {
        let fixture = Fixture::new();
        let (status, body) = fixture.multipart(&mut Vec::new(), "image/png");
        assert_eq!(status, 401);
        assert!(body.contains("missing_token"));
    }

    #[test]
    fn a_wrong_token_is_rejected_and_writes_nothing() {
        let fixture = Fixture::new();
        let mut headers: Vec<(&'static str, String)> =
            vec![("Authorization", "Bearer nope".to_string())];
        let (status, body) = fixture.multipart(&mut headers, "image/png");
        assert_eq!(status, 401);
        assert!(body.contains("invalid_token"));
        assert!(fixture.first_indexed_path().is_none());
    }

    #[test]
    fn an_outdated_extension_is_told_the_minimum_version() {
        let fixture = Fixture::new();
        let mut headers: Vec<(&'static str, String)> = vec![
            ("Authorization", format!("Bearer {}", fixture.token)),
            ("X-Omera-Version", "0.8.0".to_string()),
        ];
        let (status, body) = fixture.multipart(&mut headers, "image/png");
        assert_eq!(status, 426);
        assert!(body.contains("outdated_extension"));
        assert!(body.contains(MIN_EXTENSION_VERSION));
    }

    #[test]
    fn a_valid_capture_is_stored_in_the_inbox_and_indexed() {
        let fixture = Fixture::new();
        let mut headers = fixture.auth_headers();
        let (status, body) = fixture.multipart(&mut headers, "image/png");
        assert_eq!(status, 200, "{body}");
        assert!(body.contains("\"status\":\"stored\""));
        let path = fixture
            .first_indexed_path()
            .expect("capture should be indexed");
        assert!(path.ends_with(".omera_inbox/shot.png"), "{path:?}");
        assert!(path.exists());
    }

    #[test]
    fn an_identical_capture_is_a_duplicate_unless_a_copy_is_asked_for() {
        let fixture = Fixture::new();
        let mut headers = fixture.auth_headers();
        fixture.multipart(&mut headers, "image/png");
        let (status, second) = fixture.multipart(&mut headers, "image/png");
        assert_eq!(status, 200);
        assert!(second.contains("\"duplicate\":true"));
        assert_eq!(fixture.database().count_unfiled().unwrap(), 1);

        let body = fixture.multipart_body("image/png", PNG, "shot.png");
        let mut keep_headers = fixture.auth_headers();
        keep_headers.push((
            "Content-Type",
            format!("multipart/form-data; boundary={BOUNDARY}"),
        ));
        let (status, response) =
            fixture.request("POST", "/v1/capture?duplicate=keep", &keep_headers, &body);
        assert_eq!(status, 200, "{response}");
        assert!(response.contains("\"status\":\"stored\""));
        assert_eq!(fixture.database().count_unfiled().unwrap(), 2);
    }

    #[test]
    fn a_declared_type_that_disagrees_with_the_bytes_is_rejected() {
        let fixture = Fixture::new();
        let mut headers = fixture.auth_headers();
        let (status, body) = fixture.multipart(&mut headers, "image/jpeg");
        assert_eq!(status, 415, "{body}");
        assert!(body.contains("unsupported_type"));
        assert!(fixture.first_indexed_path().is_none());
    }

    #[test]
    fn an_oversized_declared_length_is_rejected_before_reading() {
        let fixture = Fixture::new();
        let body = fixture.multipart_body("image/png", PNG, "shot.png");
        let mut headers = fixture.auth_headers();
        headers.push((
            "Content-Type",
            format!("multipart/form-data; boundary={BOUNDARY}"),
        ));
        // The header claims 64 GiB; the bytes sent are small. The endpoint must
        // answer from the header alone, before buffering anything.
        let (status, _) = fixture.request_with_raw_headers(
            "POST",
            "/v1/capture",
            &headers,
            64 * 1024 * 1024 * 1024,
            &body,
        );
        assert_eq!(status, 413);
        assert!(fixture.first_indexed_path().is_none());
    }

    #[test]
    fn a_linked_destination_is_refused_and_nothing_is_written() {
        let fixture = Fixture::new();
        let linked_path = fixture._temp.path().join("linked");
        std::fs::create_dir_all(&linked_path).unwrap();
        let linked = fixture
            .database()
            .add_folder(linked_path.to_string_lossy().as_ref())
            .unwrap();
        let body = fixture.multipart_body("image/png", PNG, "shot.png");
        let mut headers = fixture.auth_headers();
        headers.push((
            "Content-Type",
            format!("multipart/form-data; boundary={BOUNDARY}"),
        ));
        let path = format!("/v1/capture?folder_id={}", linked.id);
        let (status, response) = fixture.request("POST", &path, &headers, &body);
        assert_eq!(status, 422, "{response}");
        assert!(response.contains("bad_destination"));
        assert!(!linked_path.join("shot.png").exists());
    }

    #[test]
    fn a_managed_destination_receives_the_file_beside_it() {
        let fixture = Fixture::new();
        let body = fixture.multipart_body("image/png", PNG, "filed.png");
        let mut headers = fixture.auth_headers();
        headers.push((
            "Content-Type",
            format!("multipart/form-data; boundary={BOUNDARY}"),
        ));
        let path = format!("/v1/capture?folder_id={}", fixture.folder_id);
        let (status, response) = fixture.request("POST", &path, &headers, &body);
        assert_eq!(status, 200, "{response}");
        assert!(fixture.vault_root.join("filed.png").exists());
        assert_eq!(fixture.database().count_unfiled().unwrap(), 0);
    }

    #[test]
    fn the_url_route_refuses_private_targets_before_any_request() {
        let fixture = Fixture::new();
        let mut headers = fixture.auth_headers();
        headers.push(("Content-Type", "application/json".to_string()));
        for url in [
            "http://127.0.0.1/x.png",
            "http://[::1]/x.png",
            "http://169.254.169.254/latest",
            "file:///etc/passwd",
        ] {
            let body = serde_json::json!({ "url": url }).to_string();
            let (status, response) =
                fixture.request("POST", "/v1/capture/url", &headers, body.as_bytes());
            assert_eq!(status, 400, "{url}: {response}");
            assert!(response.contains("forbidden_url"), "{url}: {response}");
        }
    }

    #[test]
    fn provenance_headers_are_recorded_on_the_row() {
        let fixture = Fixture::new();
        let body = fixture.multipart_body("image/png", PNG, "provenance.png");
        let mut headers = fixture.auth_headers();
        headers.push((
            "Content-Type",
            format!("multipart/form-data; boundary={BOUNDARY}"),
        ));
        headers.push(("X-Omera-Source-Url", "https://example.com/ref".to_string()));
        headers.push(("X-Omera-Source-Title", "Reference page".to_string()));
        let (status, response) = fixture.request("POST", "/v1/capture", &headers, &body);
        assert_eq!(status, 200, "{response}");
        let file = fixture
            .database()
            .search_files(&omera_domain::SearchCriteria::default())
            .unwrap()
            .into_iter()
            .next()
            .unwrap();
        assert_eq!(file.source_url.as_deref(), Some("https://example.com/ref"));
        assert_eq!(file.source_title.as_deref(), Some("Reference page"));
        assert_eq!(file.capture_channel.as_deref(), Some("extension"));
    }

    /// A fake transport answering from a fixed script, keyed by URL.
    struct ScriptedFetch {
        responses: Vec<(&'static str, u16, Option<String>, Vec<u8>)>,
    }

    impl UrlFetch for ScriptedFetch {
        fn get(&self, url: &str) -> Result<FetchResponse, CaptureRejection> {
            let (_, status, location, body) = self
                .responses
                .iter()
                .find(|(pattern, _, _, _)| *pattern == url)
                .ok_or(CaptureRejection::ForbiddenUrl("unexpected URL"))?;
            Ok(FetchResponse {
                status: *status,
                location: location.clone(),
                body: body.clone(),
                truncated: body.len() as u64 > MAX_BODY_BYTES,
            })
        }
    }

    #[test]
    fn a_redirect_into_a_private_address_is_refused() {
        let fetch = ScriptedFetch {
            responses: vec![(
                "https://93.184.216.34/a.png",
                302,
                Some("http://169.254.169.254/x".into()),
                vec![],
            )],
        };
        let error = fetch_limited(&fetch, "https://93.184.216.34/a.png").unwrap_err();
        assert!(
            matches!(error, CaptureRejection::ForbiddenUrl(_)),
            "{error:?}"
        );
    }

    #[test]
    fn a_public_redirect_chain_is_followed_within_the_limit() {
        let fetch = ScriptedFetch {
            responses: vec![
                (
                    "https://93.184.216.34/a.png",
                    302,
                    Some("https://93.184.216.35/b.png".into()),
                    vec![],
                ),
                ("https://93.184.216.35/b.png", 200, None, PNG.to_vec()),
            ],
        };
        let fetched = fetch_limited(&fetch, "https://93.184.216.34/a.png").unwrap();
        assert_eq!(fetched.bytes, PNG);
        assert_eq!(fetched.filename.as_deref(), Some("b.png"));
    }

    #[test]
    fn endless_redirects_stop_at_the_limit() {
        let fetch = ScriptedFetch {
            responses: vec![(
                "https://93.184.216.34/a.png",
                302,
                Some("https://93.184.216.34/a.png".into()),
                vec![],
            )],
        };
        let error = fetch_limited(&fetch, "https://93.184.216.34/a.png").unwrap_err();
        assert_eq!(error.code(), "forbidden_url");
    }

    #[test]
    fn an_oversized_fetched_body_is_rejected() {
        struct HugeFetch;
        impl UrlFetch for HugeFetch {
            fn get(&self, _url: &str) -> Result<FetchResponse, CaptureRejection> {
                Ok(FetchResponse {
                    status: 200,
                    location: None,
                    body: vec![0; 8],
                    truncated: true,
                })
            }
        }
        let error = fetch_limited(&HugeFetch, "https://93.184.216.34/big.png").unwrap_err();
        assert_eq!(error.code(), "too_large");
    }

    /// A capture-URL fetch that always answers with the fixture PNG, so the
    /// full route (auth → fetch → sniff → store → provenance) can be tested
    /// without contacting a real remote host.
    struct PngFetch;
    impl UrlFetch for PngFetch {
        fn get(&self, _url: &str) -> Result<FetchResponse, CaptureRejection> {
            Ok(FetchResponse {
                status: 200,
                location: None,
                body: PNG.to_vec(),
                truncated: false,
            })
        }
    }

    fn store_from_url(fixture: &Fixture, fetch: &dyn UrlFetch) -> Response {
        let database = fixture.database();
        let destination = resolve_destination(&database, None).unwrap();
        let query = CaptureQuery {
            folder_id: None,
            duplicate: None,
        };
        let url = validate_capture_url("https://93.184.216.34/ref.png").unwrap();
        let fetched = fetch_limited(fetch, url.as_str()).unwrap();
        let container = omera_metadata::detect_container(&fetched.bytes).unwrap();
        store(
            &database,
            &destination,
            &query,
            container,
            fetched.filename.as_deref().unwrap_or("capture"),
            &fetched.bytes,
            Provenance {
                source_url: Some(url.to_string()),
                source_title: Some("Reference".to_string()),
            },
        )
    }

    #[test]
    fn a_url_capture_records_the_source_page_and_lands_in_the_inbox() {
        let fixture = Fixture::new();
        let response = store_from_url(&fixture, &PngFetch);
        assert_eq!(response.status(), 200);
        let file = fixture
            .database()
            .search_files(&omera_domain::SearchCriteria::default())
            .unwrap()
            .into_iter()
            .next()
            .expect("a stored row");
        assert_eq!(
            file.source_url.as_deref(),
            Some("https://93.184.216.34/ref.png")
        );
        assert_eq!(file.capture_channel.as_deref(), Some("extension"));
        assert_eq!(file.folder_id, None);
    }

    #[test]
    fn the_token_is_never_written_into_the_database() {
        let fixture = Fixture::new();
        drop(fixture);
        let fixture = Fixture::new();
        let pairings = fixture.database().list_capture_pairings().unwrap();
        for pairing in pairings {
            assert!(!pairing.token_ref.contains(&fixture.token));
            assert!(
                pairing.token_ref.starts_with("keyring:") || pairing.token_ref == "keyring:test"
            );
        }
    }
}
