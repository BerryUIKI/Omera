//! Granular MCP permissions and combined-permission checks.
//!
//! `read` is always implied. Every other capability must be granted explicitly
//! with `--allow`; a granted capability never implies another.

use std::collections::BTreeSet;

use crate::error::CliError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Permission {
    Read,
    Preview,
    Organize,
    Ingest,
    Export,
    Move,
    Trash,
    Models,
}

impl Permission {
    /// Canonical order used in `library_info` and error messages.
    pub const ALL: [Permission; 8] = [
        Permission::Read,
        Permission::Preview,
        Permission::Organize,
        Permission::Ingest,
        Permission::Export,
        Permission::Move,
        Permission::Trash,
        Permission::Models,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Permission::Read => "read",
            Permission::Preview => "preview",
            Permission::Organize => "organize",
            Permission::Ingest => "ingest",
            Permission::Export => "export",
            Permission::Move => "move",
            Permission::Trash => "trash",
            Permission::Models => "models",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "read" => Some(Permission::Read),
            "preview" => Some(Permission::Preview),
            "organize" => Some(Permission::Organize),
            "ingest" => Some(Permission::Ingest),
            "export" => Some(Permission::Export),
            "move" => Some(Permission::Move),
            "trash" => Some(Permission::Trash),
            "models" => Some(Permission::Models),
            _ => None,
        }
    }
}

/// Parse one or more comma-separated `--allow` values.
pub fn parse_allow_values(values: &[String]) -> Result<BTreeSet<Permission>, CliError> {
    let mut requested = BTreeSet::new();
    for value in values {
        if value.trim().is_empty() {
            return Err(CliError::usage(
                "--allow expects a comma-separated list of permissions",
            ));
        }
        for token in value.split(',') {
            let token = token.trim();
            if token.is_empty() {
                return Err(CliError::usage(format!(
                    "empty permission in --allow '{value}'"
                )));
            }
            let Some(permission) = Permission::parse(token) else {
                return Err(CliError::usage(format!(
                    "unknown permission '{token}'; valid permissions: {}",
                    Permission::ALL
                        .iter()
                        .map(|permission| permission.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                )));
            };
            requested.insert(permission);
        }
    }
    Ok(requested)
}

/// Effective granted permission set. `read` is always included.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PermissionSet {
    granted: BTreeSet<Permission>,
}

impl PermissionSet {
    pub fn from_requested(requested: &BTreeSet<Permission>) -> Self {
        let mut granted = requested.clone();
        granted.insert(Permission::Read);
        Self { granted }
    }

    pub fn read_only() -> Self {
        Self::with_permissions([Permission::Read])
    }

    pub fn with_permissions<I: IntoIterator<Item = Permission>>(permissions: I) -> Self {
        let mut granted: BTreeSet<Permission> = permissions.into_iter().collect();
        granted.insert(Permission::Read);
        Self { granted }
    }

    pub fn allows(&self, permission: Permission) -> bool {
        self.granted.contains(&permission)
    }

    pub fn allows_all(&self, required: &[Permission]) -> bool {
        required.iter().all(|permission| self.allows(*permission))
    }

    pub fn missing(&self, required: &[Permission]) -> Vec<Permission> {
        required
            .iter()
            .copied()
            .filter(|permission| !self.allows(*permission))
            .collect()
    }

    /// Check that this permission set covers every permission recorded for a
    /// job (cancel/resume must never run with more authority than recorded).
    pub fn covers(&self, required: &PermissionSet) -> Result<(), Vec<Permission>> {
        let required_vec: Vec<Permission> = required.granted.iter().copied().collect();
        let missing = self.missing(&required_vec);
        if missing.is_empty() {
            Ok(())
        } else {
            Err(missing)
        }
    }

    /// Canonically ordered granted permission names.
    pub fn names(&self) -> Vec<&'static str> {
        Permission::ALL
            .iter()
            .filter(|permission| self.allows(**permission))
            .map(|permission| permission.as_str())
            .collect()
    }
}

/// Combined-permission presets from RFC §6.1.
pub const MOVE_IMPORT: &[Permission] = &[Permission::Ingest, Permission::Move];
pub const AUTO_TAG_WRITE: &[Permission] = &[Permission::Models, Permission::Organize];
pub const IMAGE_COMPARE: &[Permission] = &[Permission::Read, Permission::Preview];
pub const EXPORT_OVERWRITE: &[Permission] = &[Permission::Export];

pub fn missing_permissions_text(missing: &[Permission]) -> String {
    missing
        .iter()
        .map(|permission| permission.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(names: &[&str]) -> PermissionSet {
        PermissionSet::with_permissions(names.iter().map(|name| Permission::parse(name).unwrap()))
    }

    #[test]
    fn read_is_always_implied_in_canonical_order() {
        let empty = PermissionSet::from_requested(&BTreeSet::new());
        assert_eq!(empty.names(), vec!["read"]);
        let set = set(&["models", "trash", "preview"]);
        assert_eq!(set.names(), vec!["read", "preview", "trash", "models"]);
    }

    #[test]
    fn parse_allow_values_accepts_commas_repeats_and_rejects_unknown() {
        let parsed = parse_allow_values(&["organize,export".into(), "organize".into()]).unwrap();
        assert_eq!(
            parsed.into_iter().collect::<Vec<_>>(),
            vec![Permission::Organize, Permission::Export]
        );
        assert_eq!(
            parse_allow_values(&["bogus".into()]).unwrap_err().code,
            "usage_error"
        );
        assert_eq!(
            parse_allow_values(&["preview,".into()]).unwrap_err().code,
            "usage_error"
        );
        assert_eq!(
            parse_allow_values(&["".into()]).unwrap_err().code,
            "usage_error"
        );
    }

    #[test]
    fn combined_rules_require_every_applicable_permission() {
        let ingest_only = set(&["ingest"]);
        assert_eq!(ingest_only.missing(MOVE_IMPORT), vec![Permission::Move]);
        assert!(set(&["ingest", "move"]).allows_all(MOVE_IMPORT));

        let models_only = set(&["models"]);
        assert_eq!(
            models_only.missing(AUTO_TAG_WRITE),
            vec![Permission::Organize]
        );
        assert!(set(&["models", "organize"]).allows_all(AUTO_TAG_WRITE));

        let read_only = PermissionSet::read_only();
        assert_eq!(read_only.missing(IMAGE_COMPARE), vec![Permission::Preview]);
        assert!(set(&["preview"]).allows_all(IMAGE_COMPARE));
        assert!(set(&["export"]).allows_all(EXPORT_OVERWRITE));
        assert!(!read_only.allows_all(EXPORT_OVERWRITE));
    }

    #[test]
    fn a_job_cannot_be_resumed_with_less_permission_than_recorded() {
        let recorded = set(&["organize", "models", "trash"]);
        let narrower = set(&["organize", "models"]);
        assert_eq!(narrower.covers(&recorded), Err(vec![Permission::Trash]));
        let wider = set(&["organize", "models", "trash", "preview"]);
        assert_eq!(wider.covers(&recorded), Ok(()));
    }
}
