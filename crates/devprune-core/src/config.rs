use directories::{BaseDirs, ProjectDirs};
use globset::{Glob, GlobSet, GlobSetBuilder};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

use crate::error::{DevpruneError, Result};
use crate::preset::PresetKind;
use crate::provider::ProviderId;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Root directories to scan for project-local artifacts (node_modules, target, .venv, etc.).
    pub scan_roots: Vec<PathBuf>,
    /// Glob patterns to exclude from scanning and cleanup.
    pub exclude_globs: Vec<String>,
    /// Default preset when none is specified.
    pub default_preset: PresetKind,
    /// Enabled providers.
    pub enabled_providers: Vec<ProviderId>,
    /// Staleness threshold in days for the `balanced` preset.
    pub balanced_stale_days: i64,
    /// Staleness threshold in days for the `aggressive` preset.
    pub aggressive_stale_days: i64,
    /// Active project protection window in hours (skip project-local deps modified recently).
    pub active_protection_hours: i64,
    /// Maximum directory depth when walking scan roots.
    pub max_scan_depth: usize,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            scan_roots: detect_default_scan_roots(),
            exclude_globs: vec![
                "**/.git/**".to_string(),
                "**/important-**/**".to_string(),
            ],
            default_preset: PresetKind::Balanced,
            enabled_providers: ProviderId::all().to_vec(),
            balanced_stale_days: 30,
            aggressive_stale_days: 7,
            active_protection_hours: 24,
            max_scan_depth: 6,
        }
    }
}

impl Config {
    pub fn config_file_path() -> Result<PathBuf> {
        let proj = ProjectDirs::from("io", "devprune", "devprune")
            .ok_or_else(|| DevpruneError::Config("Could not determine OS config directory".into()))?;
        Ok(proj.config_dir().join("config.toml"))
    }

    pub fn data_dir() -> Result<PathBuf> {
        let proj = ProjectDirs::from("io", "devprune", "devprune")
            .ok_or_else(|| DevpruneError::Config("Could not determine OS data directory".into()))?;
        Ok(proj.data_local_dir().to_path_buf())
    }

    pub fn load_or_default() -> Result<Self> {
        let path = Self::config_file_path()?;
        if !path.exists() {
            return Ok(Self::default());
        }
        Self::load_from(&path)
    }

    pub fn load_from(path: &Path) -> Result<Self> {
        let raw = fs::read_to_string(path).map_err(|source| DevpruneError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        toml::from_str(&raw)
            .map_err(|e| DevpruneError::Config(format!("Failed to parse {}: {e}", path.display())))
    }

    pub fn save_to(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|source| DevpruneError::Io {
                path: parent.to_path_buf(),
                source,
            })?;
        }
        let body = toml::to_string_pretty(self)
            .map_err(|e| DevpruneError::Config(format!("Failed to serialize config: {e}")))?;
        fs::write(path, body).map_err(|source| DevpruneError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        Ok(())
    }

    pub fn build_exclude_set(&self) -> Result<GlobSet> {
        let mut builder = GlobSetBuilder::new();
        for pattern in &self.exclude_globs {
            let glob = Glob::new(pattern)
                .map_err(|e| DevpruneError::Config(format!("Invalid glob `{pattern}`: {e}")))?;
            builder.add(glob);
        }
        builder
            .build()
            .map_err(|e| DevpruneError::Config(format!("Failed to compile globset: {e}")))
    }

    pub fn is_provider_enabled(&self, id: ProviderId) -> bool {
        self.enabled_providers.contains(&id)
    }
}

pub fn detect_default_scan_roots() -> Vec<PathBuf> {
    let Some(base) = BaseDirs::new() else {
        return Vec::new();
    };
    let home = base.home_dir();
    let candidates = [
        "Programming",
        "Projects",
        "Developer",
        "workspace",
        "code",
        "src",
        "repos",
    ];
    candidates
        .iter()
        .map(|name| home.join(name))
        .filter(|p| p.is_dir())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn roundtrip_config_toml() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let cfg = Config {
            scan_roots: vec![PathBuf::from("/tmp/projects")],
            ..Config::default()
        };
        cfg.save_to(&path).unwrap();
        let loaded = Config::load_from(&path).unwrap();
        assert_eq!(loaded.scan_roots, vec![PathBuf::from("/tmp/projects")]);
        assert_eq!(loaded.balanced_stale_days, 30);
    }
}
