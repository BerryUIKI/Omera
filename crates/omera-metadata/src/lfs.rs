//! Git LFS pointer detection.
//!
//! A repository using Git LFS stores a small text pointer in place of a large
//! media file until it is downloaded:
//!
//! ```text
//! version https://git-lfs.github.com/spec/v1
//! oid sha256:4d7a214614ab2935c943f9e0ff69d22eadbb8f32b1258daaa5e2ca24d17e2393
//! size 12345
//! ```
//!
//! The pointer carries the content's SHA-256 object id and byte size. Omera
//! indexes the pointer as a `remote_only` asset rather than treating its text
//! bytes as an image, and uses the object id to verify an explicit fetch.

use std::io::Read;
use std::path::Path;

/// The canonical Git LFS pointer version line value.
pub const POINTER_VERSION_URL: &str = "https://git-lfs.github.com/spec/v1";

/// Maximum size of a valid pointer file per the Git LFS specification.
pub const MAX_POINTER_BYTES: usize = 1024;

/// Parsed Git LFS pointer metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LfsPointer {
    /// Lowercase hex SHA-256 object id after the `sha256:` prefix.
    pub oid: String,
    /// Expected size of the materialized object in bytes.
    pub size: u64,
}

/// Parse a Git LFS pointer from its bytes.
///
/// Returns `None` when the prefix is not a valid pointer (wrong version,
/// malformed or missing `oid`/`size`, duplicate keys, non-SHA-256 oid or
/// oversized input). `ext-*` extension lines are accepted as the spec allows.
pub fn parse_pointer(bytes: &[u8]) -> Option<LfsPointer> {
    if bytes.is_empty() || bytes.len() > MAX_POINTER_BYTES {
        return None;
    }
    let text = std::str::from_utf8(bytes).ok()?;
    let mut lines = text.lines();
    let version = lines.next()?;
    if version != format!("version {POINTER_VERSION_URL}") {
        return None;
    }
    let mut oid: Option<String> = None;
    let mut size: Option<u64> = None;
    for line in lines {
        if line.is_empty() {
            return None;
        }
        let (key, value) = line.split_once(' ')?;
        match key {
            "oid" if oid.is_none() => {
                let hash = value.strip_prefix("sha256:")?;
                if hash.len() != 64
                    || !hash
                        .bytes()
                        .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
                {
                    return None;
                }
                oid = Some(hash.to_string());
            }
            "size" if size.is_none() => {
                if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
                    return None;
                }
                size = Some(value.parse::<u64>().ok()?);
            }
            key if key.starts_with("ext-") => {}
            _ => return None,
        }
    }
    Some(LfsPointer {
        oid: oid?,
        size: size?,
    })
}

/// Read a file's leading bytes and parse it as a Git LFS pointer.
///
/// Missing or unreadable files yield `Ok(None)`; use [`read_pointer_checked`]
/// when an I/O error should be distinguished from "not a pointer".
pub fn read_pointer(path: &Path) -> std::io::Result<Option<LfsPointer>> {
    let mut file = std::fs::File::open(path)?;
    let mut buffer = [0u8; MAX_POINTER_BYTES + 1];
    let mut filled = 0;
    while filled < buffer.len() {
        let read = file.read(&mut buffer[filled..])?;
        if read == 0 {
            break;
        }
        filled += read;
    }
    if filled > MAX_POINTER_BYTES {
        return Ok(None);
    }
    Ok(parse_pointer(&buffer[..filled]))
}

#[cfg(test)]
mod tests {
    use super::*;

    const OID: &str = "4d7a214614ab2935c943f9e0ff69d22eadbb8f32b1258daaa5e2ca24d17e2393";

    #[test]
    fn parses_a_standard_pointer() {
        let text = format!("version {POINTER_VERSION_URL}\noid sha256:{OID}\nsize 12345\n");
        assert_eq!(
            parse_pointer(text.as_bytes()),
            Some(LfsPointer {
                oid: OID.to_string(),
                size: 12345
            })
        );
    }

    #[test]
    fn rejects_malformed_or_non_pointer_content() {
        assert_eq!(parse_pointer(b""), None);
        assert_eq!(parse_pointer(b"\x89PNG\r\n\x1a\n"), None);
        let bad_version = format!("version https://example.com/v1\noid sha256:{OID}\nsize 1\n");
        assert_eq!(parse_pointer(bad_version.as_bytes()), None);
        let missing_size = format!("version {POINTER_VERSION_URL}\noid sha256:{OID}\n");
        assert_eq!(parse_pointer(missing_size.as_bytes()), None);
        let upper = format!(
            "version {POINTER_VERSION_URL}\noid sha256:{}\nsize 1\n",
            OID.to_uppercase()
        );
        assert_eq!(parse_pointer(upper.as_bytes()), None);
        let ext = format!(
            "version {POINTER_VERSION_URL}\noid sha256:{OID}\nsize 1\next-0-custom value\n"
        );
        assert!(parse_pointer(ext.as_bytes()).is_some());
        let mut oversized =
            format!("version {POINTER_VERSION_URL}\noid sha256:{OID}\nsize 1\n").into_bytes();
        oversized.resize(MAX_POINTER_BYTES + 1, b' ');
        assert_eq!(parse_pointer(&oversized), None);
    }

    #[test]
    fn read_pointer_handles_files_and_missing_paths() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("image.png");
        std::fs::write(
            &path,
            format!("version {POINTER_VERSION_URL}\noid sha256:{OID}\nsize 7\n"),
        )
        .unwrap();
        let pointer = read_pointer(&path).unwrap().unwrap();
        assert_eq!(pointer.oid, OID);
        assert_eq!(pointer.size, 7);
        assert!(read_pointer(&dir.path().join("missing.png")).is_err());
    }
}
