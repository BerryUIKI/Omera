//! Structured IP character taxonomy: character, costume, expression, action
//! and art style attributes alongside tags and smart albums.

use serde::{Deserialize, Serialize};

/// Taxonomy dimensions, in canonical order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaxonomyDimension {
    Character,
    Costume,
    Expression,
    Action,
    Style,
}

impl TaxonomyDimension {
    /// All dimensions in canonical order.
    pub const ALL: [TaxonomyDimension; 5] = [
        Self::Character,
        Self::Costume,
        Self::Expression,
        Self::Action,
        Self::Style,
    ];

    /// Stable wire/database identifier.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Character => "character",
            Self::Costume => "costume",
            Self::Expression => "expression",
            Self::Action => "action",
            Self::Style => "style",
        }
    }

    /// Parse a dimension identifier (case-insensitive; `art_style` is an alias
    /// for `style`).
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "character" => Some(Self::Character),
            "costume" => Some(Self::Costume),
            "expression" => Some(Self::Expression),
            "action" => Some(Self::Action),
            "style" | "art_style" => Some(Self::Style),
            _ => None,
        }
    }

    /// Comma-separated identifiers for usage errors.
    pub fn list() -> String {
        Self::ALL
            .iter()
            .map(|dimension| dimension.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    }
}

impl std::fmt::Display for TaxonomyDimension {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Structured taxonomy attributes attached to one asset.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct AssetTaxonomy {
    pub asset_id: String,
    pub character: Option<String>,
    pub costume: Option<String>,
    pub expression: Option<String>,
    pub action: Option<String>,
    pub style: Option<String>,
    pub updated_at: Option<String>,
}

impl AssetTaxonomy {
    /// Value of one dimension.
    pub fn get(&self, dimension: TaxonomyDimension) -> Option<&str> {
        match dimension {
            TaxonomyDimension::Character => self.character.as_deref(),
            TaxonomyDimension::Costume => self.costume.as_deref(),
            TaxonomyDimension::Expression => self.expression.as_deref(),
            TaxonomyDimension::Action => self.action.as_deref(),
            TaxonomyDimension::Style => self.style.as_deref(),
        }
    }

    /// Set or clear one dimension. Blank values clear it.
    pub fn set(&mut self, dimension: TaxonomyDimension, value: Option<&str>) {
        let normalized = value
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        match dimension {
            TaxonomyDimension::Character => self.character = normalized,
            TaxonomyDimension::Costume => self.costume = normalized,
            TaxonomyDimension::Expression => self.expression = normalized,
            TaxonomyDimension::Action => self.action = normalized,
            TaxonomyDimension::Style => self.style = normalized,
        }
    }

    /// Whether any dimension is set.
    pub fn is_empty(&self) -> bool {
        self.character.is_none()
            && self.costume.is_none()
            && self.expression.is_none()
            && self.action.is_none()
            && self.style.is_none()
    }

    /// Number of set dimensions.
    pub fn filled_count(&self) -> usize {
        [
            self.character.is_some(),
            self.costume.is_some(),
            self.expression.is_some(),
            self.action.is_some(),
            self.style.is_some(),
        ]
        .iter()
        .filter(|present| **present)
        .count()
    }
}

/// One distinct taxonomy value with its file count.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaxonomyValue {
    pub dimension: TaxonomyDimension,
    pub value: String,
    pub count: i64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dimensions_roundtrip_and_aliases_parse() {
        for dimension in TaxonomyDimension::ALL {
            assert_eq!(
                TaxonomyDimension::parse(dimension.as_str()),
                Some(dimension)
            );
        }
        assert_eq!(
            TaxonomyDimension::parse("Art_Style"),
            Some(TaxonomyDimension::Style)
        );
        assert_eq!(TaxonomyDimension::parse("mood"), None);
    }

    #[test]
    fn taxonomy_set_get_clear_and_count() {
        let mut taxonomy = AssetTaxonomy::default();
        assert!(taxonomy.is_empty());
        taxonomy.set(TaxonomyDimension::Character, Some("  Miku  "));
        taxonomy.set(TaxonomyDimension::Style, Some("anime"));
        assert_eq!(taxonomy.get(TaxonomyDimension::Character), Some("Miku"));
        assert_eq!(taxonomy.get(TaxonomyDimension::Style), Some("anime"));
        assert_eq!(taxonomy.filled_count(), 2);
        taxonomy.set(TaxonomyDimension::Character, Some("   "));
        assert_eq!(taxonomy.get(TaxonomyDimension::Character), None);
        assert_eq!(taxonomy.filled_count(), 1);
        taxonomy.set(TaxonomyDimension::Style, None);
        assert!(taxonomy.is_empty());
    }
}
