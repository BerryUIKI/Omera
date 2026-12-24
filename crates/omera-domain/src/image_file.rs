//! The media container of a scanned file.

use serde::{Deserialize, Serialize};

/// The file container format of a scanned media file.
///
/// Detection by magic bytes lives in `omera-metadata`; this type only
/// describes the possible outcomes so the rest of the app can branch on it
/// (e.g. "only PNG/JPEG/WebP carry embedded PNGInfo/EXIF metadata").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Container {
    /// Portable Network Graphics (`.png`).
    Png,
    /// JPEG / JFIF (`.jpg`, `.jpeg`).
    Jpeg,
    /// WebP (`.webp`).
    WebP,
    /// AVIF (`.avif`).
    Avif,
    /// MP4 (`.mp4`).
    Mp4,
    /// WebM (`.webm`).
    Webm,
    /// Plain text (`.txt`) sidecar metadata file.
    Txt,
    /// An undownloaded Git LFS pointer file standing in for a remote asset.
    ///
    /// The pointer itself is not media: its bytes are never decoded or parsed
    /// as an image. The indexed row records the pointer's SHA-256 object id as
    /// its content hash and the asset is reported as `remote_only` until an
    /// explicit fetch materializes the real file.
    GitLfs,
}

impl Container {
    /// Whether this container holds an image (rather than a video or text).
    pub const fn is_image(self) -> bool {
        matches!(self, Self::Png | Self::Jpeg | Self::WebP | Self::Avif)
    }

    /// Whether this container holds a video.
    pub const fn is_video(self) -> bool {
        matches!(self, Self::Mp4 | Self::Webm)
    }

    /// A canonical file extension for the container, without the leading dot.
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
            Self::WebP => "webp",
            Self::Avif => "avif",
            Self::Mp4 => "mp4",
            Self::Webm => "webm",
            Self::Txt => "txt",
            Self::GitLfs => "lfs",
        }
    }

    /// A stable identifier used for database storage and display.
    pub const fn id(self) -> &'static str {
        match self {
            Self::GitLfs => "git_lfs",
            other => other.extension(),
        }
    }

    /// Look up a container by its stable [`id`](Self::id).
    pub fn from_id(id: &str) -> Option<Container> {
        match id {
            "png" => Some(Self::Png),
            "jpg" | "jpeg" => Some(Self::Jpeg),
            "webp" => Some(Self::WebP),
            "avif" => Some(Self::Avif),
            "mp4" => Some(Self::Mp4),
            "webm" => Some(Self::Webm),
            "txt" => Some(Self::Txt),
            "git_lfs" | "lfs" => Some(Self::GitLfs),
            _ => None,
        }
    }
}

/// A single media file discovered by a scan and persisted to the `files` row.
///
/// `id` is `None` for a file that has not been inserted yet; the scanner
/// builds these from disk metadata and `Database::upsert_file` fills in the id.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImageFile {
    /// Database row id, `None` until the file is persisted.
    pub id: Option<i64>,
    /// Id of the [`Folder`](crate::Folder) this file was scanned from.
    ///
    /// `None` means the item is unfiled: imported, captured or dropped without
    /// a destination, or left behind when its folder was removed. Unfiled
    /// items are the Inbox.
    pub folder_id: Option<i64>,
    /// Absolute path of the file on disk.
    pub path: String,
    /// File size in bytes.
    pub size_bytes: u64,
    /// Filesystem modification time as unix seconds; the incremental-scan
    /// cache compares (size, mtime) to skip unchanged files.
    pub modified_at: i64,
    /// Detected container format.
    pub container: Container,
    /// Extracted generation metadata, `None` until extraction runs.
    pub metadata: Option<crate::ExtractedMetadata>,
    /// User rating from 1 to 10, if set.
    pub rating: Option<u8>,
    /// Calculated or extracted aesthetic score, if available.
    pub aesthetic_score: Option<f64>,
    /// Derived motion score for video assets, on a 0–100 scale.
    ///
    /// `None` means the clip has not been measured, which is distinct from a
    /// clip that measured as still. Only videos carry this value; see
    /// [MOTION_SCORE_DESIGN.md](../../docs/MOTION_SCORE_DESIGN.md).
    #[serde(default)]
    pub motion_score: Option<f64>,
    /// Whether this file is marked as a favorite.
    #[serde(default)]
    pub is_favorite: bool,
    /// Whether this file is flagged as NSFW.
    #[serde(default)]
    pub is_nsfw: bool,
    /// Identifier of the image stack this image belongs to, if any.
    #[serde(default)]
    pub stack_id: Option<String>,
    /// Order index within the stack (0 = Hero Cover, 1..N = members).
    #[serde(default)]
    pub stack_order: i32,
    /// Free-form notes, mapped from Eagle's `annotation` on import.
    #[serde(default)]
    pub notes: Option<String>,
    /// Original source page for a captured or imported item (Eagle `url`).
    #[serde(default)]
    pub source_url: Option<String>,
    /// Stored SHA-256 of the file's bytes, used for duplicate detection.
    #[serde(default)]
    pub content_hash: Option<String>,
    /// Source page title, set by capture.
    #[serde(default)]
    pub source_title: Option<String>,
    /// Capture timestamp as an ISO-8601 UTC string.
    #[serde(default)]
    pub captured_at: Option<String>,
    /// How the item arrived: `paste`, `drop`, `extension`, `url` or `import`.
    #[serde(default)]
    pub capture_channel: Option<String>,
    /// When the indexed path was last observed missing on disk, as an
    /// ISO-8601 UTC string. `None` means the file is present.
    #[serde(default)]
    pub missing_at: Option<String>,
}

/// Field by which to sort a list of [`ImageFile`]s.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileSortField {
    /// Filesystem modification timestamp (`modified_at`).
    ModifiedAt,
    /// Absolute file path (`path`).
    Path,
    /// File size in bytes (`size_bytes`).
    SizeBytes,
    /// User rating (`rating`).
    Rating,
    /// Aesthetic score (`aesthetic_score`).
    AestheticScore,
    /// Missing marker timestamp (`missing_at`), used by the missing-media album.
    MissingAt,
}

/// Direction of sorting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SortDirection {
    /// Ascending (low to high, oldest to newest, A-Z).
    Asc,
    /// Descending (high to low, newest to oldest, Z-A).
    Desc,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn images_are_not_videos() {
        for container in [Container::Png, Container::Jpeg, Container::WebP] {
            assert!(container.is_image());
            assert!(!container.is_video());
        }
    }

    #[test]
    fn mp4_is_a_video() {
        assert!(Container::Mp4.is_video());
        assert!(!Container::Mp4.is_image());
        assert!(Container::Webm.is_video());
        assert!(!Container::Webm.is_image());
    }

    #[test]
    fn serde_roundtrip() {
        let json = serde_json::to_string(&Container::WebP).unwrap();
        let back: Container = serde_json::from_str(&json).unwrap();
        assert_eq!(back, Container::WebP);
    }

    #[test]
    fn image_file_accepts_legacy_and_organization_fields() {
        // Rows written before the 1.0 organization layer omit the new fields.
        let legacy = r#"{
            "id": 7, "folder_id": 3, "path": "/a.png", "size_bytes": 12,
            "modified_at": 99, "container": "Png", "metadata": null,
            "rating": null, "aesthetic_score": null
        }"#;
        let file: ImageFile = serde_json::from_str(legacy).unwrap();
        assert_eq!(file.folder_id, Some(3));
        assert!(file.notes.is_none());
        assert!(file.content_hash.is_none());
        assert!(file.captured_at.is_none());

        // An unfiled item has no folder at all.
        let unfiled = ImageFile {
            folder_id: None,
            ..file
        };
        let roundtrip: ImageFile =
            serde_json::from_str(&serde_json::to_string(&unfiled).unwrap()).unwrap();
        assert_eq!(roundtrip.folder_id, None);
    }

    #[test]
    fn container_id_roundtrips() {
        for container in [
            Container::Png,
            Container::Jpeg,
            Container::WebP,
            Container::Avif,
            Container::Mp4,
            Container::Webm,
            Container::Txt,
            Container::GitLfs,
        ] {
            assert_eq!(Container::from_id(container.id()), Some(container));
        }
        assert_eq!(Container::from_id("bmp"), None);
    }

    #[test]
    fn ids_are_also_extensions() {
        assert_eq!(Container::Jpeg.id(), "jpg");
        assert_eq!(Container::Jpeg.extension(), "jpg");
    }

    #[test]
    fn sort_enums_serde_roundtrip() {
        let field_json = serde_json::to_string(&FileSortField::AestheticScore).unwrap();
        assert_eq!(field_json, "\"aesthetic_score\"");
        let back_field: FileSortField = serde_json::from_str(&field_json).unwrap();
        assert_eq!(back_field, FileSortField::AestheticScore);

        let dir_json = serde_json::to_string(&SortDirection::Desc).unwrap();
        assert_eq!(dir_json, "\"desc\"");
        let back_dir: SortDirection = serde_json::from_str(&dir_json).unwrap();
        assert_eq!(back_dir, SortDirection::Desc);
    }
}
