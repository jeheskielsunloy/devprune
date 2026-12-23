use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::path::PathBuf;

use crate::config::Config;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum ProviderId {
    Docker,
    Node,
    Rust,
    Python,
    Go,
}

impl ProviderId {
    pub fn all() -> &'static [ProviderId] {
        &[
            ProviderId::Docker,
            ProviderId::Node,
            ProviderId::Rust,
            ProviderId::Python,
            ProviderId::Go,
        ]
    }

    pub fn display_name(self) -> &'static str {
        match self {
            ProviderId::Docker => "Docker",
            ProviderId::Node => "Node.js",
            ProviderId::Rust => "Rust",
            ProviderId::Python => "Python",
            ProviderId::Go => "Go",
        }
    }

    pub fn from_str_loose(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "docker" => Some(ProviderId::Docker),
            "node" | "nodejs" | "js" => Some(ProviderId::Node),
            "rust" | "cargo" => Some(ProviderId::Rust),
            "python" | "py" => Some(ProviderId::Python),
            "go" | "golang" => Some(ProviderId::Go),
            _ => None,
        }
    }
}

impl fmt::Display for ProviderId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.display_name())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArtifactKind {
    /// Global re-downloadable package/build caches (e.g. npm cache, pip cache, GOCACHE).
    GlobalCache,
    /// Global package store that may be shared/hardlinked or large to re-download (e.g. pnpm store, GOMODCACHE).
    GlobalStore,
    /// Project-local build or dependency directories (e.g. node_modules, target, .venv).
    ProjectDeps,
    /// Lightweight project-local caches (e.g. __pycache__, .pytest_cache, .mypy_cache).
    ProjectCache,
    /// Docker dangling images or build cache.
    DockerCache,
    /// Docker stopped containers.
    DockerContainer,
    /// Docker unused non-dangling images.
    DockerImage,
    /// Docker unused volumes or networks.
    DockerVolumeOrNetwork,
}

impl ArtifactKind {
    pub fn label(self) -> &'static str {
        match self {
            ArtifactKind::GlobalCache => "global cache",
            ArtifactKind::GlobalStore => "global store",
            ArtifactKind::ProjectDeps => "project deps",
            ArtifactKind::ProjectCache => "project cache",
            ArtifactKind::DockerCache => "docker cache",
            ArtifactKind::DockerContainer => "docker container",
            ArtifactKind::DockerImage => "docker image",
            ArtifactKind::DockerVolumeOrNetwork => "docker volume/net",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RiskLevel {
    Safe,
    Low,
    Medium,
    High,
}

impl RiskLevel {
    pub fn label(self) -> &'static str {
        match self {
            RiskLevel::Safe => "safe",
            RiskLevel::Low => "low",
            RiskLevel::Medium => "medium",
            RiskLevel::High => "high",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CleanAction {
    /// Delete a directory or file on disk.
    DeletePath { path: PathBuf },
    /// Execute a command (e.g. `docker image rm <id>` or `docker builder prune -f`).
    RunCommand { program: String, args: Vec<String> },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Artifact {
    pub id: String,
    pub provider: ProviderId,
    pub kind: ArtifactKind,
    pub name: String,
    pub target_display: String,
    pub path: Option<PathBuf>,
    pub size_bytes: u64,
    pub last_active: Option<DateTime<Utc>>,
    pub risk: RiskLevel,
    pub action: CleanAction,
    pub notes: Option<String>,
}

impl Artifact {
    pub fn age_days(&self, now: DateTime<Utc>) -> Option<i64> {
        self.last_active
            .map(|dt| (now - dt).num_days().max(0))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ItemError {
    pub provider: Option<ProviderId>,
    pub target: String,
    pub message: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DiscoveryReport {
    pub artifacts: Vec<Artifact>,
    pub errors: Vec<ItemError>,
}

impl DiscoveryReport {
    pub fn total_bytes(&self) -> u64 {
        self.artifacts.iter().map(|a| a.size_bytes).sum()
    }
}

pub trait Provider: Send + Sync {
    fn id(&self) -> ProviderId;
    fn discover(&self, config: &Config) -> DiscoveryReport;
}
