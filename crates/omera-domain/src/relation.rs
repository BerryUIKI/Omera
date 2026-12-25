//! Explicit asset-to-asset relations (original, transparent cutout, pixel
//! version, PSD, final export, derived/edited files, versions).
//!
//! Relations are stored against the stable `asset_id`, so they survive
//! rescans, renames and moves. The same relation kind is reused by version
//! management and by portable cross-device manifests.

use serde::{Deserialize, Serialize};

/// Kind of explicit relation between two assets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RelationKind {
    /// The AI-generated original/source asset.
    Original,
    /// A transparent cutout derived from the source.
    Transparent,
    /// A pixel-art version derived from the source.
    Pixel,
    /// A PSD or other layered project file for the source.
    Psd,
    /// The final export of the source.
    Final,
    /// A derived or edited file.
    Derived,
    /// An edited variant of the source.
    Edit,
    /// Another historical/versioned iteration of the same asset.
    Version,
}

impl RelationKind {
    /// All supported relation kinds in canonical order.
    pub const ALL: [RelationKind; 8] = [
        RelationKind::Original,
        RelationKind::Transparent,
        RelationKind::Pixel,
        RelationKind::Psd,
        RelationKind::Final,
        RelationKind::Derived,
        RelationKind::Edit,
        RelationKind::Version,
    ];

    /// Stable wire/database identifier.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Original => "original",
            Self::Transparent => "transparent",
            Self::Pixel => "pixel",
            Self::Psd => "psd",
            Self::Final => "final",
            Self::Derived => "derived",
            Self::Edit => "edit",
            Self::Version => "version",
        }
    }

    /// Parse a wire/database identifier (case-insensitive, trimmed).
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "original" => Some(Self::Original),
            "transparent" | "transparent_cutout" | "cutout" => Some(Self::Transparent),
            "pixel" | "pixel_version" => Some(Self::Pixel),
            "psd" => Some(Self::Psd),
            "final" | "final_export" => Some(Self::Final),
            "derived" => Some(Self::Derived),
            "edit" | "edited" => Some(Self::Edit),
            "version" => Some(Self::Version),
            _ => None,
        }
    }

    /// Comma-separated list of valid identifiers for usage errors.
    pub fn list() -> String {
        Self::ALL
            .iter()
            .map(|kind| kind.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    }
}

/// One stored directed relation between two assets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileRelation {
    /// Database row id.
    pub id: i64,
    /// Asset the relation is declared from.
    pub from_asset_id: String,
    /// Asset the relation points to.
    pub to_asset_id: String,
    /// Relation kind.
    pub kind: RelationKind,
    /// Optional free-form note.
    pub note: Option<String>,
    /// Creation timestamp (ISO-8601 UTC).
    pub created_at: String,
}

impl std::fmt::Display for RelationKind {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relation_kinds_roundtrip_and_aliases_parse() {
        for kind in RelationKind::ALL {
            assert_eq!(RelationKind::parse(kind.as_str()), Some(kind));
        }
        assert_eq!(
            RelationKind::parse("Transparent_Cutout"),
            Some(RelationKind::Transparent)
        );
        assert_eq!(
            RelationKind::parse("final_export"),
            Some(RelationKind::Final)
        );
        assert_eq!(RelationKind::parse("unknown"), None);
    }

    #[test]
    fn relation_serde_uses_snake_case() {
        let relation = FileRelation {
            id: 1,
            from_asset_id: "a".into(),
            to_asset_id: "b".into(),
            kind: RelationKind::Transparent,
            note: None,
            created_at: "2026-01-01T00:00:00Z".into(),
        };
        let json = serde_json::to_string(&relation).unwrap();
        assert!(json.contains("\"kind\":\"transparent\""));
        let back: FileRelation = serde_json::from_str(&json).unwrap();
        assert_eq!(back, relation);
    }
}
