//! S3, WebDAV, and LocalPath Cloud Backup & Restore Engine.

use std::fs::{self, File};
use std::io::{Cursor, Read, Write};
use std::path::Path;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::Engine;
use omera_domain::{
    CloudBackupConfig, CloudBackupResult, CloudPingResult, CloudRestoreResult, CloudSnapshotMeta,
    CloudStorageProvider,
};
use omera_scan::transfer::TransferControl;
use omera_storage::Database;
use sha2::{Digest, Sha256};
use zip::write::SimpleFileOptions;
use zip::{ZipArchive, ZipWriter};

fn media_transfer_agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(2))
        .timeout_read(Duration::from_secs(2))
        .timeout_write(Duration::from_secs(2))
        .build()
}

// -----------------------------------------------------------------------------
// Cryptographic & SigV4 Utilities
// -----------------------------------------------------------------------------

/// Pure-Rust HMAC-SHA256 implementation using `sha2::Sha256`.
pub fn hmac_sha256(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut k = [0u8; 64];
    if key.len() > 64 {
        let hash = Sha256::digest(key);
        k[..32].copy_from_slice(&hash);
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let mut ipad = [0x36u8; 64];
    let mut opad = [0x5cu8; 64];
    for i in 0..64 {
        ipad[i] ^= k[i];
        opad[i] ^= k[i];
    }
    let mut inner = Sha256::new();
    inner.update(ipad);
    inner.update(data);
    let inner_hash = inner.finalize();

    let mut outer = Sha256::new();
    outer.update(opad);
    outer.update(inner_hash);
    outer.finalize().to_vec()
}

pub(crate) fn sha256_hex(data: &[u8]) -> String {
    let hash = Sha256::digest(data);
    hex::encode(hash)
}

fn format_iso8601_basic(time: SystemTime) -> (String, String) {
    let secs = time
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let days = secs / 86400;
    let day_secs = secs % 86400;
    let hours = day_secs / 3600;
    let minutes = (day_secs % 3600) / 60;
    let seconds = day_secs % 60;

    let mut year = 1970;
    let mut rem_days = days;
    loop {
        let days_in_year = if (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0) {
            366
        } else {
            365
        };
        if rem_days >= days_in_year {
            rem_days -= days_in_year;
            year += 1;
        } else {
            break;
        }
    }
    let is_leap = (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0);
    let days_per_month = [
        31,
        if is_leap { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    let mut month = 1;
    for &d in &days_per_month {
        if rem_days >= d {
            rem_days -= d;
            month += 1;
        } else {
            break;
        }
    }
    let day = rem_days + 1;

    let date_str = format!("{year:04}{month:02}{day:02}");
    let datetime_str = format!("{year:04}{month:02}{day:02}T{hours:02}{minutes:02}{seconds:02}Z");
    (date_str, datetime_str)
}

// -----------------------------------------------------------------------------
// S3 REST Client (AWS SigV4)
// -----------------------------------------------------------------------------

pub(crate) type S3ObjectHeadMeta = (u64, Option<String>, Option<String>);

pub(crate) struct S3Client<'a> {
    pub(crate) endpoint: &'a str,
    pub(crate) bucket: &'a str,
    pub(crate) region: &'a str,
    pub(crate) access_key: &'a str,
    pub(crate) secret_key: &'a str,
    pub(crate) prefix: &'a str,
}

impl<'a> S3Client<'a> {
    pub(crate) fn from_config(config: &'a CloudBackupConfig) -> Result<Self, String> {
        let endpoint = config
            .s3_endpoint
            .as_deref()
            .ok_or_else(|| "S3 endpoint URL is required".to_string())?
            .trim_end_matches('/');
        let bucket = config
            .s3_bucket
            .as_deref()
            .ok_or_else(|| "S3 bucket name is required".to_string())?;
        let region = config.s3_region.as_deref().unwrap_or("us-east-1");
        let access_key = config
            .s3_access_key
            .as_deref()
            .ok_or_else(|| "S3 access key is required".to_string())?;
        let secret_key = config
            .s3_secret_key
            .as_deref()
            .ok_or_else(|| "S3 secret key is required".to_string())?;
        let prefix = config.s3_prefix.as_deref().unwrap_or("").trim_matches('/');

        Ok(Self {
            endpoint,
            bucket,
            region,
            access_key,
            secret_key,
            prefix,
        })
    }

    pub(crate) fn object_key(&self, filename: &str) -> String {
        let clean = filename.trim_start_matches('/');
        if self.prefix.is_empty() {
            clean.to_string()
        } else {
            format!("{}/{}", self.prefix, clean)
        }
    }

    pub(crate) fn sign_request(
        &self,
        method: &str,
        path: &str,
        query: &str,
        payload: &[u8],
    ) -> (String, Vec<(String, String)>) {
        self.sign_request_ext(method, path, query, payload, &[])
    }

    pub(crate) fn sign_request_ext(
        &self,
        method: &str,
        path: &str,
        query: &str,
        payload: &[u8],
        extra_headers: &[(&str, &str)],
    ) -> (String, Vec<(String, String)>) {
        self.sign_request_hash(method, path, query, &sha256_hex(payload), extra_headers)
    }

    fn sign_request_hash(
        &self,
        method: &str,
        path: &str,
        query: &str,
        payload_hash: &str,
        extra_headers: &[(&str, &str)],
    ) -> (String, Vec<(String, String)>) {
        let (date_str, datetime_str) = format_iso8601_basic(SystemTime::now());

        let url_parsed = self
            .endpoint
            .trim_start_matches("https://")
            .trim_start_matches("http://");
        let host = url_parsed.split('/').next().unwrap_or(url_parsed);

        let payload_hash = payload_hash.to_owned();

        let canonical_uri = if path.starts_with('/') {
            path.to_string()
        } else {
            format!("/{path}")
        };

        let mut all_signed: Vec<(String, String)> = vec![
            ("host".to_string(), host.to_string()),
            ("x-amz-content-sha256".to_string(), payload_hash.clone()),
            ("x-amz-date".to_string(), datetime_str.clone()),
        ];
        for (k, v) in extra_headers {
            all_signed.push((k.to_lowercase(), v.trim().to_string()));
        }
        all_signed.sort_by(|a, b| a.0.cmp(&b.0));

        let mut canonical_headers = String::new();
        let mut signed_headers_parts = Vec::new();
        for (k, v) in &all_signed {
            canonical_headers.push_str(&format!("{k}:{v}\n"));
            signed_headers_parts.push(k.as_str());
        }
        let signed_headers = signed_headers_parts.join(";");

        let canonical_request = format!(
            "{method}\n{canonical_uri}\n{query}\n{canonical_headers}\n{signed_headers}\n{payload_hash}"
        );
        let canonical_request_hash = sha256_hex(canonical_request.as_bytes());

        let credential_scope = format!("{date_str}/{}/s3/aws4_request", self.region);
        let string_to_sign = format!(
            "AWS4-HMAC-SHA256\n{datetime_str}\n{credential_scope}\n{canonical_request_hash}"
        );

        let k_secret = format!("AWS4{}", self.secret_key);
        let k_date = hmac_sha256(k_secret.as_bytes(), date_str.as_bytes());
        let k_region = hmac_sha256(&k_date, self.region.as_bytes());
        let k_service = hmac_sha256(&k_region, b"s3");
        let k_signing = hmac_sha256(&k_service, b"aws4_request");

        let signature = hex::encode(hmac_sha256(&k_signing, string_to_sign.as_bytes()));

        let auth_header = format!(
            "AWS4-HMAC-SHA256 Credential={}/{credential_scope}, SignedHeaders={signed_headers}, Signature={signature}",
            self.access_key
        );

        let mut headers = vec![
            ("Host".to_string(), host.to_string()),
            ("x-amz-date".to_string(), datetime_str),
            ("x-amz-content-sha256".to_string(), payload_hash),
            ("Authorization".to_string(), auth_header),
        ];
        for (k, v) in extra_headers {
            headers.push((k.to_string(), v.to_string()));
        }

        let target_url = if query.is_empty() {
            format!("{}{canonical_uri}", self.endpoint)
        } else {
            format!("{}{canonical_uri}?{query}", self.endpoint)
        };

        (target_url, headers)
    }

    pub fn ping(&self) -> Result<u64, String> {
        let start = Instant::now();
        let path = format!("/{}", self.bucket);
        let (url, headers) = self.sign_request("GET", &path, "location", &[]);

        let mut req = ureq::get(&url);
        for (k, v) in headers {
            req = req.set(&k, &v);
        }

        let resp = req.call().map_err(|e| format!("S3 ping failed: {e}"))?;
        if resp.status() >= 200 && resp.status() < 300 {
            Ok(start.elapsed().as_millis() as u64)
        } else {
            Err(format!("S3 ping returned HTTP status {}", resp.status()))
        }
    }

    pub(crate) fn put_object_stream(
        &self,
        key: &str,
        source: impl Read,
        length: u64,
        digest: &str,
        checksum: Option<&str>,
    ) -> Result<(), String> {
        let path = format!("/{}/{}", self.bucket, key);
        let extra = if let Some(sha) = checksum {
            vec![("x-amz-meta-sha256", sha)]
        } else {
            vec![]
        };
        let (url, headers) = self.sign_request_hash("PUT", &path, "", digest, &extra);

        let mut req = media_transfer_agent()
            .put(&url)
            .set("Content-Length", &length.to_string());
        for (k, v) in headers {
            req = req.set(&k, &v);
        }

        let resp = req
            .send(source)
            .map_err(|e| format!("S3 PUT failed: {e}"))?;
        if resp.status() >= 200 && resp.status() < 300 {
            Ok(())
        } else {
            Err(format!("S3 PUT returned status {}", resp.status()))
        }
    }

    pub(crate) fn head_object(&self, key: &str) -> Result<Option<S3ObjectHeadMeta>, String> {
        let path = format!("/{}/{}", self.bucket, key);
        let (url, headers) = self.sign_request("HEAD", &path, "", &[]);

        let mut req = media_transfer_agent()
            .head(&url)
            .timeout(Duration::from_secs(2));
        for (k, v) in headers {
            req = req.set(&k, &v);
        }

        match req.call() {
            Ok(resp) => {
                let len = resp
                    .header("Content-Length")
                    .and_then(|s| s.parse::<u64>().ok())
                    .unwrap_or(0);
                let etag = resp.header("ETag").map(|s| s.trim_matches('"').to_string());
                let sha = resp.header("x-amz-meta-sha256").map(|s| s.to_string());
                Ok(Some((len, etag, sha)))
            }
            Err(ureq::Error::Status(404, _)) => Ok(None),
            Err(e) => Err(format!("S3 HEAD failed: {e}")),
        }
    }

    pub fn get_object(&self, filename: &str) -> Result<Vec<u8>, String> {
        let key = self.object_key(filename);
        let path = format!("/{}/{}", self.bucket, key);
        let (url, headers) = self.sign_request("GET", &path, "", &[]);

        let mut req = ureq::get(&url);
        for (k, v) in headers {
            req = req.set(&k, &v);
        }

        let resp = req.call().map_err(|e| format!("S3 GET failed: {e}"))?;
        if resp.status() >= 200 && resp.status() < 300 {
            let mut reader = resp.into_reader();
            let mut bytes = Vec::new();
            reader
                .read_to_end(&mut bytes)
                .map_err(|e| format!("Failed to read S3 response body: {e}"))?;
            Ok(bytes)
        } else {
            Err(format!("S3 GET returned status {}", resp.status()))
        }
    }

    pub fn list_snapshots(&self) -> Result<Vec<String>, String> {
        let path = format!("/{}", self.bucket);
        let query = if self.prefix.is_empty() {
            "list-type=2".to_string()
        } else {
            format!("list-type=2&prefix={}", self.prefix)
        };
        let (url, headers) = self.sign_request("GET", &path, &query, &[]);

        let mut req = ureq::get(&url);
        for (k, v) in headers {
            req = req.set(&k, &v);
        }

        let resp = req.call().map_err(|e| format!("S3 list failed: {e}"))?;
        let body = resp
            .into_string()
            .map_err(|e| format!("Failed to read S3 list body: {e}"))?;

        // Extract <Key>...</Key> tags from XML
        let mut keys = Vec::new();
        for chunk in body.split("<Key>") {
            if let Some(key) = chunk.split("</Key>").next() {
                if key.ends_with(".zip")
                    && (key.contains("omera_snapshot") || key.contains("berry_snapshot"))
                {
                    let filename = key.rsplit('/').next().unwrap_or(key).to_string();
                    keys.push(filename);
                }
            }
        }
        keys.sort_by(|a, b| b.cmp(a));
        Ok(keys)
    }
}

// -----------------------------------------------------------------------------
// WebDAV REST Client
// -----------------------------------------------------------------------------

pub(crate) struct WebDavClient<'a> {
    pub(crate) endpoint: &'a str,
    pub(crate) username: &'a str,
    pub(crate) password: &'a str,
}

impl<'a> WebDavClient<'a> {
    pub(crate) fn from_config(config: &'a CloudBackupConfig) -> Result<Self, String> {
        let endpoint = config
            .webdav_endpoint
            .as_deref()
            .ok_or_else(|| "WebDAV endpoint URL is required".to_string())?
            .trim_end_matches('/');
        let username = config.webdav_username.as_deref().unwrap_or("");
        let password = config.webdav_password.as_deref().unwrap_or("");

        Ok(Self {
            endpoint,
            username,
            password,
        })
    }

    pub(crate) fn auth_header(&self) -> Option<String> {
        if self.username.is_empty() {
            None
        } else {
            let cred = format!("{}:{}", self.username, self.password);
            let encoded = base64::engine::general_purpose::STANDARD.encode(cred.as_bytes());
            Some(format!("Basic {encoded}"))
        }
    }

    pub fn ping(&self) -> Result<u64, String> {
        let start = Instant::now();
        let mut req = ureq::request("PROPFIND", self.endpoint).set("Depth", "0");
        if let Some(auth) = self.auth_header() {
            req = req.set("Authorization", &auth);
        }

        match req.call() {
            Ok(resp) if resp.status() == 200 || resp.status() == 207 => {
                Ok(start.elapsed().as_millis() as u64)
            }
            Ok(resp) => Err(format!("WebDAV ping status: {}", resp.status())),
            Err(ureq::Error::Status(status, _)) if status == 207 || status == 200 => {
                Ok(start.elapsed().as_millis() as u64)
            }
            Err(e) => Err(format!("WebDAV connection failed: {e}")),
        }
    }

    pub(crate) fn head_object(
        &self,
        relative_path: &str,
    ) -> Result<Option<(u64, Option<String>)>, String> {
        let clean = relative_path.trim_start_matches('/');
        let url = format!("{}/{}", self.endpoint, clean);
        let mut req = media_transfer_agent()
            .head(&url)
            .timeout(Duration::from_secs(2));
        if let Some(auth) = self.auth_header() {
            req = req.set("Authorization", &auth);
        }

        match req.call() {
            Ok(resp) => {
                let len = resp
                    .header("Content-Length")
                    .and_then(|s| s.parse::<u64>().ok())
                    .unwrap_or(0);
                let etag = resp.header("ETag").map(|s| s.trim_matches('"').to_string());
                Ok(Some((len, etag)))
            }
            Err(ureq::Error::Status(404, _)) => Ok(None),
            Err(e) => Err(format!("WebDAV HEAD failed: {e}")),
        }
    }

    fn ensure_collection_with_control(
        &self,
        relative_dir: &str,
        control: Option<&TransferControl>,
    ) -> Result<(), String> {
        let clean = relative_dir.trim_matches('/');
        if clean.is_empty() {
            return Ok(());
        }
        let parts: Vec<&str> = clean.split('/').collect();
        let mut current = String::new();
        for part in parts {
            if let Some(control) = control {
                control.check_cancelled().map_err(|e| e.to_string())?;
            }
            if current.is_empty() {
                current = part.to_string();
            } else {
                current = format!("{current}/{part}");
            }
            let url = format!("{}/{}", self.endpoint, current);
            let mut req = media_transfer_agent()
                .request("MKCOL", &url)
                .timeout(Duration::from_secs(2));
            if let Some(auth) = self.auth_header() {
                req = req.set("Authorization", &auth);
            }
            let _ = req.call(); // 405 Method Not Allowed means collection already exists
            if let Some(control) = control {
                control.check_cancelled().map_err(|e| e.to_string())?;
            }
        }
        Ok(())
    }

    pub(crate) fn put_object_stream(
        &self,
        relative_path: &str,
        source: impl Read,
        length: u64,
        control: Option<&TransferControl>,
    ) -> Result<(), String> {
        let clean = relative_path.trim_start_matches('/');
        if let Some(idx) = clean.rfind('/') {
            let parent_dir = &clean[..idx];
            self.ensure_collection_with_control(parent_dir, control)?;
        }
        let url = format!("{}/{}", self.endpoint, clean);
        let mut req = media_transfer_agent()
            .put(&url)
            .set("Content-Length", &length.to_string());
        if let Some(auth) = self.auth_header() {
            req = req.set("Authorization", &auth);
        }

        let resp = req
            .send(source)
            .map_err(|e| format!("WebDAV upload failed: {e}"))?;
        if resp.status() >= 200 && resp.status() < 300 {
            Ok(())
        } else {
            Err(format!("WebDAV PUT returned status: {}", resp.status()))
        }
    }

    pub fn get_object(&self, filename: &str) -> Result<Vec<u8>, String> {
        let mut bytes = Vec::new();
        self.get_object_stream(filename)?
            .read_to_end(&mut bytes)
            .map_err(|e| format!("Failed to read WebDAV payload: {e}"))?;
        Ok(bytes)
    }

    pub(crate) fn get_object_stream(
        &self,
        filename: &str,
    ) -> Result<Box<dyn Read + Send + Sync>, String> {
        let url = format!("{}/{}", self.endpoint, filename);
        let mut req = media_transfer_agent().get(&url);
        if let Some(auth) = self.auth_header() {
            req = req.set("Authorization", &auth);
        }

        let resp = req
            .call()
            .map_err(|e| format!("WebDAV download failed: {e}"))?;
        if resp.status() >= 200 && resp.status() < 300 {
            Ok(resp.into_reader())
        } else {
            Err(format!("WebDAV GET returned status: {}", resp.status()))
        }
    }

    pub fn list_snapshots(&self) -> Result<Vec<String>, String> {
        let mut req = ureq::request("PROPFIND", self.endpoint).set("Depth", "1");
        if let Some(auth) = self.auth_header() {
            req = req.set("Authorization", &auth);
        }

        let resp = req
            .call()
            .map_err(|e| format!("WebDAV listing failed: {e}"))?;
        let body = resp
            .into_string()
            .map_err(|e| format!("Failed to parse WebDAV response: {e}"))?;

        let mut keys = Vec::new();
        for chunk in body.split("<d:href>") {
            if let Some(href) = chunk.split("</d:href>").next() {
                let trimmed = href.trim_matches('/');
                if let Some(filename) = trimmed.rsplit('/').next() {
                    if filename.ends_with(".zip")
                        && (filename.contains("omera_snapshot")
                            || filename.contains("berry_snapshot"))
                    {
                        keys.push(filename.to_string());
                    }
                }
            }
        }
        keys.sort_by(|a, b| b.cmp(a));
        Ok(keys)
    }
}

// -----------------------------------------------------------------------------
// High-Level Backup and Restore Operations
// -----------------------------------------------------------------------------

/// Test connection to configured cloud backup provider.
pub fn test_cloud_connection(config: &CloudBackupConfig) -> CloudPingResult {
    match config.provider {
        CloudStorageProvider::LocalPath => {
            let path_str = config.local_path.as_deref().unwrap_or("");
            if path_str.trim().is_empty() {
                return CloudPingResult {
                    success: false,
                    latency_ms: 0,
                    message: "Local path is not specified".to_string(),
                };
            }
            let start = Instant::now();
            let path = Path::new(path_str);
            if !path.exists() {
                if let Err(e) = fs::create_dir_all(path) {
                    return CloudPingResult {
                        success: false,
                        latency_ms: start.elapsed().as_millis() as u64,
                        message: format!("Cannot create local destination directory: {e}"),
                    };
                }
            }
            CloudPingResult {
                success: true,
                latency_ms: start.elapsed().as_millis() as u64,
                message: format!("Local directory accessible: {path_str}"),
            }
        }
        CloudStorageProvider::WebDav => match WebDavClient::from_config(config) {
            Ok(client) => match client.ping() {
                Ok(latency_ms) => CloudPingResult {
                    success: true,
                    latency_ms,
                    message: format!("WebDAV connected successfully ({latency_ms}ms)"),
                },
                Err(err) => CloudPingResult {
                    success: false,
                    latency_ms: 0,
                    message: err,
                },
            },
            Err(err) => CloudPingResult {
                success: false,
                latency_ms: 0,
                message: err,
            },
        },
        CloudStorageProvider::S3 => match S3Client::from_config(config) {
            Ok(client) => match client.ping() {
                Ok(latency_ms) => CloudPingResult {
                    success: true,
                    latency_ms,
                    message: format!("S3 bucket connected successfully ({latency_ms}ms)"),
                },
                Err(err) => CloudPingResult {
                    success: false,
                    latency_ms: 0,
                    message: err,
                },
            },
            Err(err) => CloudPingResult {
                success: false,
                latency_ms: 0,
                message: err,
            },
        },
    }
}

/// Creates a complete point-in-time library snapshot archive and uploads it to the chosen provider.
pub fn create_cloud_snapshot(
    db: &Database,
    config: &CloudBackupConfig,
    temp_dir: &Path,
    description: Option<String>,
) -> Result<CloudBackupResult, String> {
    let start_time = Instant::now();
    let now_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    let (date_str, _) = format_iso8601_basic(SystemTime::now());
    let snapshot_id = format!(
        "omera_snapshot_{date_str}_{now_secs}_{}",
        uuid::Uuid::new_v4()
    );
    let filename = format!("{snapshot_id}.zip");

    // A private spool owns every staging file, including ordinary error cleanup.
    let spool = tempfile::Builder::new()
        .prefix(".omera-backup-")
        .tempdir_in(temp_dir)
        .map_err(|e| format!("Failed to stage snapshot: {e}"))?;
    let temp_db_path = spool.path().join("omera.db");
    db.backup_database(&temp_db_path.to_string_lossy())
        .map_err(|e| format!("SQLite VACUUM INTO backup failed: {e}"))?;
    let library_id = db
        .meta_get("library_id")
        .map_err(|e| format!("Failed to read library identity: {e}"))?
        .filter(|id| !id.trim().is_empty());
    let stats = Database::connect(&temp_db_path)
        .and_then(|snapshot| snapshot.get_database_stats())
        .map_err(|e| format!("Failed to validate snapshot stats: {e}"))?;

    // 2. Build metadata manifest
    let manifest = CloudSnapshotMeta {
        snapshot_id: snapshot_id.clone(),
        filename: filename.clone(),
        size_bytes: 0, // updated below
        created_at: now_secs,
        file_count: stats.file_count,
        folder_count: stats.folder_count,
        tag_count: stats.tag_count,
        album_count: stats.album_count,
        description,
        berry_version: env!("CARGO_PKG_VERSION").to_string(),
        omera_version: Some(env!("CARGO_PKG_VERSION").to_string()),
        library_id,
    };
    let manifest_bytes = serde_json::to_vec_pretty(&manifest)
        .map_err(|e| format!("Failed to serialize snapshot manifest: {e}"))?;

    // Zip the stable SQLite snapshot to disk; library size does not become a Vec.
    let archive_path = spool.path().join("snapshot.zip");
    {
        let archive_file =
            File::create(&archive_path).map_err(|e| format!("Failed to stage archive: {e}"))?;
        let mut zip = ZipWriter::new(archive_file);
        let zip_opts =
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        zip.start_file("manifest.json", zip_opts)
            .map_err(|e| format!("Failed to start manifest in zip: {e}"))?;
        zip.write_all(&manifest_bytes)
            .map_err(|e| format!("Failed to write manifest in zip: {e}"))?;
        zip.start_file("omera.db", zip_opts)
            .map_err(|e| format!("Failed to start omera.db in zip: {e}"))?;
        let mut snapshot = File::open(&temp_db_path)
            .map_err(|e| format!("Failed to open SQLite snapshot: {e}"))?;
        std::io::copy(&mut snapshot, &mut zip)
            .map_err(|e| format!("Failed to archive SQLite snapshot: {e}"))?;
        zip.finish()
            .and_then(|archive| {
                archive
                    .sync_all()
                    .map(|_| archive)
                    .map_err(zip::result::ZipError::Io)
            })
            .map_err(|e| format!("Failed to finish zip bundle: {e}"))?;
    }
    let length = fs::metadata(&archive_path)
        .map_err(|e| e.to_string())?
        .len();
    let mut final_manifest = manifest;
    final_manifest.size_bytes = length;
    let transfer = TransferControl::new(
        0,
        std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
    );
    let mut lease = transfer.acquire().map_err(|e| e.to_string())?;
    let open_archive = || File::open(&archive_path).map_err(|e| e.to_string());

    // 4. Upload to target cloud provider
    match config.provider {
        CloudStorageProvider::LocalPath => {
            let target_dir = config
                .local_path
                .as_deref()
                .ok_or_else(|| "Local path is not configured".to_string())?;
            let dest_dir = Path::new(target_dir);
            fs::create_dir_all(dest_dir)
                .map_err(|e| format!("Failed to create destination dir: {e}"))?;
            let out_file = dest_dir.join(&filename);
            let mut staged =
                tempfile::NamedTempFile::new_in(dest_dir).map_err(|e| e.to_string())?;
            lease
                .copy(open_archive()?, staged.as_file_mut())
                .map_err(|e| e.to_string())?;
            staged.as_file().sync_all().map_err(|e| e.to_string())?;
            staged
                .persist_noclobber(&out_file)
                .map_err(|e| format!("Failed to publish snapshot without overwrite: {e}"))?;
        }
        CloudStorageProvider::WebDav => {
            let client = WebDavClient::from_config(config)?;
            client.put_object_stream(
                &filename,
                lease.reader_exact(open_archive()?, length),
                length,
                Some(&transfer),
            )?;
        }
        CloudStorageProvider::S3 => {
            let client = S3Client::from_config(config)?;
            let digest = lease.hash(open_archive()?).map_err(|e| e.to_string())?;
            client.put_object_stream(
                &client.object_key(&filename),
                lease.reader_exact(open_archive()?, length),
                length,
                &digest,
                None,
            )?;
        }
    }

    Ok(CloudBackupResult {
        success: true,
        snapshot: Some(final_manifest),
        duration_ms: start_time.elapsed().as_millis() as u64,
        error: None,
    })
}

/// Lists all available snapshot archives from the chosen provider.
pub fn list_cloud_snapshots(config: &CloudBackupConfig) -> Result<Vec<CloudSnapshotMeta>, String> {
    match config.provider {
        CloudStorageProvider::LocalPath => {
            let dir_str = config
                .local_path
                .as_deref()
                .ok_or_else(|| "Local path is not configured".to_string())?;
            let dir = Path::new(dir_str);
            if !dir.exists() {
                return Ok(Vec::new());
            }

            let mut snapshots = Vec::new();
            for entry in fs::read_dir(dir).map_err(|e| format!("Failed to read dir: {e}"))? {
                let entry = entry.map_err(|e| format!("Dir entry error: {e}"))?;
                let path = entry.path();
                if path.is_file() && path.extension().and_then(|s| s.to_str()) == Some("zip") {
                    let file_name = path
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or_default();
                    if file_name.contains("omera_snapshot") || file_name.contains("berry_snapshot")
                    {
                        if let Ok(meta) = extract_manifest_from_zip_file(&path) {
                            snapshots.push(meta);
                        }
                    }
                }
            }
            snapshots.sort_by_key(|b| std::cmp::Reverse(b.created_at));
            Ok(snapshots)
        }
        CloudStorageProvider::WebDav => {
            let client = WebDavClient::from_config(config)?;
            let filenames = client.list_snapshots()?;
            let mut snapshots = Vec::new();
            for fname in filenames {
                if let Ok(data) = client.get_object(&fname) {
                    if let Ok(meta) = extract_manifest_from_zip_bytes(&data) {
                        snapshots.push(meta);
                    }
                }
            }
            snapshots.sort_by_key(|b| std::cmp::Reverse(b.created_at));
            Ok(snapshots)
        }
        CloudStorageProvider::S3 => {
            let client = S3Client::from_config(config)?;
            let filenames = client.list_snapshots()?;
            let mut snapshots = Vec::new();
            for fname in filenames {
                if let Ok(data) = client.get_object(&fname) {
                    if let Ok(meta) = extract_manifest_from_zip_bytes(&data) {
                        snapshots.push(meta);
                    }
                }
            }
            snapshots.sort_by_key(|b| std::cmp::Reverse(b.created_at));
            Ok(snapshots)
        }
    }
}

/// Restores a snapshot database into the active SQLite database path.
///
/// The snapshot must belong to the active library. The manifest's `library_id`
/// and the database inside the archive are both checked: a different library
/// is always refused, and a snapshot without a recorded identity is accepted
/// only with explicit confirmation (`allow_unverified`).
pub fn restore_cloud_snapshot(
    active_db_path: &Path,
    config: &CloudBackupConfig,
    snapshot_filename: &str,
    allow_unverified: bool,
) -> Result<CloudRestoreResult, String> {
    let start_time = Instant::now();

    // 1. Download/read the snapshot archive bytes
    let zip_bytes = match config.provider {
        CloudStorageProvider::LocalPath => {
            let dir_str = config
                .local_path
                .as_deref()
                .ok_or_else(|| "Local path is not configured".to_string())?;
            let archive_path = Path::new(dir_str).join(snapshot_filename);
            fs::read(&archive_path)
                .map_err(|e| format!("Failed to read local snapshot file: {e}"))?
        }
        CloudStorageProvider::WebDav => {
            let client = WebDavClient::from_config(config)?;
            client.get_object(snapshot_filename)?
        }
        CloudStorageProvider::S3 => {
            let client = S3Client::from_config(config)?;
            client.get_object(snapshot_filename)?
        }
    };

    // 2. Unpack and extract omera.db (with legacy fallback to berry.db)
    let mut archive = ZipArchive::new(Cursor::new(&zip_bytes))
        .map_err(|e| format!("Failed to parse zip archive: {e}"))?;

    // The manifest records which library produced the snapshot. Check it
    // before unpacking the database so a mismatched archive is refused early.
    let manifest_library_id = archive
        .by_name("manifest.json")
        .ok()
        .and_then(|mut file| {
            let mut json_str = String::new();
            file.read_to_string(&mut json_str).ok()?;
            serde_json::from_str::<CloudSnapshotMeta>(&json_str).ok()
        })
        .and_then(|meta| meta.library_id)
        .filter(|id| !id.trim().is_empty());

    let db_entry_name = if archive.file_names().any(|n| n == "omera.db") {
        "omera.db"
    } else if archive.file_names().any(|n| n == "berry.db") {
        "berry.db"
    } else {
        return Err("Snapshot archive does not contain omera.db or berry.db".to_string());
    };

    let mut db_entry = archive
        .by_name(db_entry_name)
        .map_err(|e| format!("Failed to locate {db_entry_name} in snapshot: {e}"))?;

    let mut restored_db_bytes = Vec::new();
    db_entry
        .read_to_end(&mut restored_db_bytes)
        .map_err(|e| format!("Failed to unpack database from snapshot: {e}"))?;

    // 3. Write to temporary staging database, validate stats, and stage restore safely
    let temp_dir = tempfile::tempdir_in(
        active_db_path
            .parent()
            .ok_or_else(|| "Missing active database directory".to_string())?,
    )
    .map_err(|e| format!("Failed to create temporary directory for restore: {e}"))?;
    let temp_unpacked_path = temp_dir.path().join("unpacked.db");
    fs::write(&temp_unpacked_path, &restored_db_bytes)
        .map_err(|e| format!("Failed to write unpacked database: {e}"))?;

    let restored_file_count = match Database::connect(&temp_unpacked_path) {
        Ok(db_check) => match db_check.get_database_stats() {
            Ok(stats) => stats.file_count,
            Err(e) => {
                return Err(format!("Restored database integrity check failed: {e}"));
            }
        },
        Err(e) => {
            return Err(format!("Cannot open restored SQLite database: {e}"));
        }
    };

    // The manifest and the database inside the archive must agree on the
    // library identity. A manifest that names another library is refused even
    // with explicit confirmation; when only the manifest carries an identity
    // (older archives may lack the manifest entry) stage_restore below still
    // compares the database identity.
    let active_library_id = omera_storage::library_location::read_library_id(active_db_path)?
        .filter(|id| !id.trim().is_empty());
    if let (Some(manifest_id), Some(active_id)) =
        (manifest_library_id.as_deref(), active_library_id.as_deref())
    {
        if !manifest_id.eq_ignore_ascii_case(active_id) {
            return Err(format!(
                "[{}] This snapshot belongs to library {manifest_id}, but the active library is {active_id}. Restore was refused and no data was changed.",
                omera_storage::recovery::LIBRARY_MISMATCH_CODE
            ));
        }
    }

    // 4. Route through the safe staged recovery lifecycle.
    // This validates database integrity, schema version, foreign key constraints,
    // library identity, and creates an atomic pending-restore database without
    // clobbering active connections or WAL. The pending restore will be safely
    // applied at startup/restart via `apply_pending_restore`.
    omera_storage::recovery::stage_restore(&temp_unpacked_path, active_db_path, allow_unverified)?;

    Ok(CloudRestoreResult {
        success: true,
        restored_files_count: restored_file_count,
        duration_ms: start_time.elapsed().as_millis() as u64,
        error: None,
    })
}

fn extract_manifest_from_zip_bytes(bytes: &[u8]) -> Result<CloudSnapshotMeta, String> {
    let mut archive =
        ZipArchive::new(Cursor::new(bytes)).map_err(|e| format!("Invalid zip archive: {e}"))?;
    let mut file = archive
        .by_name("manifest.json")
        .map_err(|_| "Missing manifest.json".to_string())?;
    let mut json_str = String::new();
    file.read_to_string(&mut json_str)
        .map_err(|e| format!("Failed to read manifest: {e}"))?;
    serde_json::from_str(&json_str).map_err(|e| format!("Corrupt manifest json: {e}"))
}

fn extract_manifest_from_zip_file(path: &Path) -> Result<CloudSnapshotMeta, String> {
    let file = File::open(path).map_err(|e| format!("Open error: {e}"))?;
    let mut archive = ZipArchive::new(file).map_err(|e| format!("Zip error: {e}"))?;
    let mut manifest_file = archive
        .by_name("manifest.json")
        .map_err(|_| "Missing manifest.json".to_string())?;
    let mut json_str = String::new();
    manifest_file
        .read_to_string(&mut json_str)
        .map_err(|e| format!("Failed to read manifest: {e}"))?;
    serde_json::from_str(&json_str).map_err(|e| format!("Corrupt manifest: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_hmac_sha256_rfc4231_vector() {
        // RFC 4231 Test Case 1:
        // Key = 0x0b repeated 20 times
        // Data = "Hi There"
        // Digest = 0xb0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7
        let key = vec![0x0bu8; 20];
        let data = b"Hi There";
        let hmac = hmac_sha256(&key, data);
        assert_eq!(
            hex::encode(hmac),
            "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
        );
    }

    #[test]
    fn test_snapshot_meta_serde_backwards_compatible() {
        let legacy_json = r#"{
            "snapshot_id": "berry_snapshot_2026-09-21_120000",
            "filename": "berry_snapshot_2026-09-21_120000.zip",
            "size_bytes": 1024,
            "created_at": 1726920000,
            "file_count": 42,
            "folder_count": 3,
            "tag_count": 5,
            "album_count": 2,
            "description": "Legacy backup",
            "berry_version": "0.2.1"
        }"#;

        let meta: CloudSnapshotMeta = serde_json::from_str(legacy_json).unwrap();
        assert_eq!(meta.snapshot_id, "berry_snapshot_2026-09-21_120000");
        assert_eq!(meta.berry_version, "0.2.1");
        assert_eq!(meta.omera_version, None);

        let new_meta = CloudSnapshotMeta {
            snapshot_id: "omera_snapshot_2026-09-24_120000".into(),
            filename: "omera_snapshot_2026-09-24_120000.zip".into(),
            size_bytes: 2048,
            created_at: 1727180000,
            file_count: 50,
            folder_count: 4,
            tag_count: 6,
            album_count: 3,
            description: None,
            berry_version: "0.3.0".into(),
            omera_version: Some("0.3.0".into()),
            library_id: None,
        };
        let serialized = serde_json::to_string(&new_meta).unwrap();
        assert!(serialized.contains("omera_version"));
        let deserialized: CloudSnapshotMeta = serde_json::from_str(&serialized).unwrap();
        assert_eq!(deserialized.omera_version.as_deref(), Some("0.3.0"));
    }

    #[test]
    fn snapshots_preserve_wal_data_have_unique_names_and_clean_staging() {
        let root = tempfile::tempdir().unwrap();
        let staging = root.path().join("staging");
        let destination = root.path().join("backups");
        fs::create_dir(&staging).unwrap();
        let db = Database::connect(&root.path().join("active.db")).unwrap();
        db.connection()
            .execute("INSERT INTO tags(name) VALUES ('wal_tag')", [])
            .unwrap();
        let config = CloudBackupConfig {
            local_path: Some(destination.to_string_lossy().into()),
            ..Default::default()
        };
        let first = create_cloud_snapshot(&db, &config, &staging, None)
            .unwrap()
            .snapshot
            .unwrap();
        let second = create_cloud_snapshot(&db, &config, &staging, None)
            .unwrap()
            .snapshot
            .unwrap();
        assert_ne!(first.filename, second.filename);
        assert_eq!(fs::read_dir(&staging).unwrap().count(), 0);
        assert_eq!(fs::read_dir(&destination).unwrap().count(), 2);
        assert_eq!(first.tag_count, 1);
        let archive_path = destination.join(&first.filename);
        assert_eq!(first.size_bytes, fs::metadata(&archive_path).unwrap().len());
        let mut archive = ZipArchive::new(File::open(archive_path).unwrap()).unwrap();
        assert_eq!(archive.len(), 2);
        let restored_path = root.path().join("restored.db");
        std::io::copy(
            &mut archive.by_name("omera.db").unwrap(),
            &mut File::create(&restored_path).unwrap(),
        )
        .unwrap();
        let restored = Database::connect(&restored_path).unwrap();
        assert_eq!(
            restored.get_database_stats().unwrap().tag_count,
            first.tag_count
        );
        assert_eq!(db.get_database_stats().unwrap().tag_count, 1);
    }

    #[test]
    fn failed_snapshot_target_preserves_existing_file_and_cleans_private_spool() {
        let root = tempfile::tempdir().unwrap();
        let staging = root.path().join("staging");
        fs::create_dir(&staging).unwrap();
        let db = Database::connect(&root.path().join("active.db")).unwrap();
        let target = root.path().join("existing-file");
        fs::write(&target, b"preserved").unwrap();
        let config = CloudBackupConfig {
            local_path: Some(target.to_string_lossy().into()),
            ..Default::default()
        };
        assert!(create_cloud_snapshot(&db, &config, &staging, None).is_err());
        assert_eq!(fs::read(target).unwrap(), b"preserved");
        assert_eq!(fs::read_dir(staging).unwrap().count(), 0);
        assert!(db.get_database_stats().is_ok());
    }

    #[test]
    fn snapshot_streaming_uploads_retain_provider_paths_and_content_lengths() {
        for provider in [CloudStorageProvider::S3, CloudStorageProvider::WebDav] {
            let mut server = mockito::Server::new();
            let path = if provider == CloudStorageProvider::S3 {
                r"^/bucket/backups/omera_snapshot_.*\.zip$"
            } else {
                r"^/omera_snapshot_.*\.zip$"
            };
            let upload = server
                .mock("PUT", mockito::Matcher::Regex(path.into()))
                .match_header(
                    "content-length",
                    mockito::Matcher::Regex("^[1-9][0-9]*$".into()),
                )
                .with_status(201)
                .create();
            let root = tempfile::tempdir().unwrap();
            let db = Database::connect(&root.path().join("active.db")).unwrap();
            let config = CloudBackupConfig {
                provider,
                s3_endpoint: Some(server.url()),
                s3_bucket: Some("bucket".into()),
                s3_access_key: Some("fixture-key".into()),
                s3_secret_key: Some("fixture-secret".into()),
                s3_prefix: Some("backups/".into()),
                webdav_endpoint: Some(server.url()),
                ..Default::default()
            };
            assert!(
                create_cloud_snapshot(&db, &config, root.path(), None)
                    .unwrap()
                    .success
            );
            upload.assert();
            assert!(!fs::read_dir(root.path()).unwrap().any(|entry| entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".omera-backup-")));
        }
    }

    fn local_config(dir: &Path) -> CloudBackupConfig {
        CloudBackupConfig {
            provider: CloudStorageProvider::LocalPath,
            local_path: Some(dir.to_string_lossy().to_string()),
            ..Default::default()
        }
    }

    /// Write a snapshot archive with an optional manifest and a database.
    fn write_snapshot_archive(
        dir: &Path,
        filename: &str,
        manifest: Option<&CloudSnapshotMeta>,
        db_bytes: &[u8],
        db_entry: &str,
    ) -> String {
        let snapshot_path = dir.join(filename);
        let mut zip_buffer = Vec::new();
        {
            let mut zip = ZipWriter::new(Cursor::new(&mut zip_buffer));
            let zip_opts =
                SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
            if let Some(meta) = manifest {
                zip.start_file("manifest.json", zip_opts).unwrap();
                zip.write_all(&serde_json::to_vec(meta).unwrap()).unwrap();
            }
            zip.start_file(db_entry, zip_opts).unwrap();
            zip.write_all(db_bytes).unwrap();
            zip.finish().unwrap();
        }
        fs::write(&snapshot_path, &zip_buffer).unwrap();
        filename.to_string()
    }

    fn manifest_for(filename: &str, library_id: Option<&str>) -> CloudSnapshotMeta {
        CloudSnapshotMeta {
            snapshot_id: filename.trim_end_matches(".zip").to_string(),
            filename: filename.to_string(),
            size_bytes: 0,
            created_at: 0,
            file_count: 0,
            folder_count: 0,
            tag_count: 0,
            album_count: 0,
            description: None,
            berry_version: "test".into(),
            omera_version: Some("test".into()),
            library_id: library_id.map(str::to_string),
        }
    }

    #[test]
    fn test_restore_cloud_snapshot_stages_recovery_without_overwriting_active() {
        let dir = tempfile::tempdir().unwrap();
        let active_db = dir.path().join("omera.db");
        let live_db = Database::connect(&active_db).unwrap();
        live_db
            .connection()
            .execute("INSERT INTO tags(name) VALUES ('live_tag')", [])
            .unwrap();
        let active_library_id = live_db.meta_get("library_id").unwrap();

        // Create a snapshot archive of the same library containing 'cloud_tag'
        let backup_db_path = dir.path().join("backup.db");
        let backup_db = Database::connect(&backup_db_path).unwrap();
        backup_db
            .connection()
            .execute("INSERT INTO tags(name) VALUES ('cloud_tag')", [])
            .unwrap();
        backup_db
            .connection()
            .execute(
                "UPDATE meta SET value = ?1 WHERE key = 'library_id'",
                [active_library_id.as_deref().unwrap()],
            )
            .unwrap();
        drop(backup_db);

        let backup_bytes = fs::read(&backup_db_path).unwrap();
        let snapshot_filename = "omera_snapshot_test.zip";
        write_snapshot_archive(
            dir.path(),
            snapshot_filename,
            None,
            &backup_bytes,
            "omera.db",
        );

        let config = local_config(dir.path());

        // Execute restore_cloud_snapshot
        let res = restore_cloud_snapshot(&active_db, &config, snapshot_filename, false).unwrap();
        assert!(res.success);

        // Crucial verification: live database connection and contents are NOT clobbered!
        // The active db still contains live_tag because restore is staged.
        assert_eq!(live_db.list_tags().unwrap()[0].name, "live_tag");

        // The staged pending restore exists:
        let pending = active_db.with_extension("pending-restore.db");
        assert!(pending.exists(), "Pending restore database must exist");

        // After closing live connection, apply_pending_restore applies the snapshot safely
        drop(live_db);
        omera_storage::recovery::apply_pending_restore(&active_db).unwrap();

        // The active database now has the restored content
        let reopened = Database::connect(&active_db).unwrap();
        assert_eq!(reopened.list_tags().unwrap()[0].name, "cloud_tag");
    }

    #[test]
    fn cloud_restore_refuses_snapshot_from_another_library() {
        let dir = tempfile::tempdir().unwrap();
        let active_db = dir.path().join("studio.omera.db");
        let live_db = Database::connect(&active_db).unwrap();
        live_db
            .connection()
            .execute("INSERT INTO tags(name) VALUES ('live_tag')", [])
            .unwrap();
        let active_id = live_db.meta_get("library_id").unwrap().unwrap();

        let other_db_path = dir.path().join("other.omera.db");
        let other_db = Database::connect(&other_db_path).unwrap();
        other_db
            .connection()
            .execute("INSERT INTO tags(name) VALUES ('other_tag')", [])
            .unwrap();
        let other_id = other_db.meta_get("library_id").unwrap().unwrap();
        assert_ne!(active_id, other_id);
        drop(other_db);
        let other_bytes = fs::read(&other_db_path).unwrap();

        // Matching manifest, foreign database: refused by identity check.
        let filename = "omera_snapshot_foreign.zip";
        write_snapshot_archive(
            dir.path(),
            filename,
            Some(&manifest_for(filename, Some(&other_id))),
            &other_bytes,
            "omera.db",
        );
        let error = restore_cloud_snapshot(&active_db, &local_config(dir.path()), filename, true)
            .unwrap_err();
        assert!(error.contains("LIBRARY_MISMATCH"), "{error}");

        // Manifest names the active library but the archive holds another
        // library's database: still refused before staging.
        let lying = "omera_snapshot_lying.zip";
        write_snapshot_archive(
            dir.path(),
            lying,
            Some(&manifest_for(lying, Some(&active_id))),
            &other_bytes,
            "omera.db",
        );
        let error =
            restore_cloud_snapshot(&active_db, &local_config(dir.path()), lying, true).unwrap_err();
        assert!(error.contains("LIBRARY_MISMATCH"), "{error}");

        assert!(!active_db.with_extension("pending-restore.db").exists());
        assert_eq!(live_db.list_tags().unwrap()[0].name, "live_tag");
    }

    #[test]
    fn cloud_restore_requires_confirmation_for_snapshot_without_library_identity() {
        let dir = tempfile::tempdir().unwrap();
        let active_db = dir.path().join("omera.db");
        let live_db = Database::connect(&active_db).unwrap();

        let legacy_db_path = dir.path().join("legacy.db");
        let legacy_db = Database::connect(&legacy_db_path).unwrap();
        legacy_db
            .connection()
            .execute("DELETE FROM meta WHERE key = 'library_id'", [])
            .unwrap();
        legacy_db
            .connection()
            .execute("INSERT INTO tags(name) VALUES ('legacy_tag')", [])
            .unwrap();
        drop(legacy_db);
        let legacy_bytes = fs::read(&legacy_db_path).unwrap();

        let filename = "berry_snapshot_legacy.zip";
        write_snapshot_archive(
            dir.path(),
            filename,
            Some(&manifest_for(filename, None)),
            &legacy_bytes,
            "berry.db",
        );

        let error = restore_cloud_snapshot(&active_db, &local_config(dir.path()), filename, false)
            .unwrap_err();
        assert!(error.contains("RESTORE_UNVERIFIED"), "{error}");
        assert!(!active_db.with_extension("pending-restore.db").exists());

        let result =
            restore_cloud_snapshot(&active_db, &local_config(dir.path()), filename, true).unwrap();
        assert!(result.success);
        drop(live_db);
        omera_storage::recovery::apply_pending_restore(&active_db).unwrap();
        let reopened = Database::connect(&active_db).unwrap();
        assert_eq!(reopened.list_tags().unwrap()[0].name, "legacy_tag");
    }

    #[test]
    fn cloud_snapshot_manifest_records_library_identity() {
        let root = tempfile::tempdir().unwrap();
        let staging = root.path().join("staging");
        let destination = root.path().join("backups");
        fs::create_dir(&staging).unwrap();
        let db = Database::connect(&root.path().join("omera.db")).unwrap();
        let library_id = db.meta_get("library_id").unwrap().unwrap();
        let config = CloudBackupConfig {
            local_path: Some(destination.to_string_lossy().into()),
            ..Default::default()
        };
        let snapshot = create_cloud_snapshot(&db, &config, &staging, None)
            .unwrap()
            .snapshot
            .unwrap();
        assert_eq!(snapshot.library_id.as_deref(), Some(library_id.as_str()));
        let listed = list_cloud_snapshots(&config).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].library_id.as_deref(), Some(library_id.as_str()));
    }
}
