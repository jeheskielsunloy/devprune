use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::fmt;

use crate::config::Config;
use crate::provider::{Artifact, ArtifactKind, RiskLevel};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PresetKind {
    Conservative,
    Balanced,
    Aggressive,
    Manual,
}

impl PresetKind {
    pub fn all() -> &'static [PresetKind] {
        &[
            PresetKind::Conservative,
            PresetKind::Balanced,
            PresetKind::Aggressive,
            PresetKind::Manual,
        ]
    }

    pub fn label(self) -> &'static str {
        match self {
            PresetKind::Conservative => "conservative",
            PresetKind::Balanced => "balanced",
            PresetKind::Aggressive => "aggressive",
            PresetKind::Manual => "manual",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            PresetKind::Conservative => "Safe caches & dangling Docker artifacts only",
            PresetKind::Balanced => "Safe caches + stale project deps (>= 30d) & unused images",
            PresetKind::Aggressive => "All caches, stores, volumes, images & project deps (ignores age)",
            PresetKind::Manual => "No preset filter — inspect and select any artifact",
        }
    }

    pub fn from_str_loose(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "conservative" | "safe" => Some(PresetKind::Conservative),
            "balanced" | "default" | "normal" => Some(PresetKind::Balanced),
            "aggressive" | "deep" => Some(PresetKind::Aggressive),
            "manual" | "none" => Some(PresetKind::Manual),
            _ => None,
        }
    }
}

impl fmt::Display for PresetKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PolicyDecision {
    /// Included automatically by the active preset.
    Recommended,
    /// Available for manual selection, not selected by the preset.
    Optional,
    /// Protected by active-project guardrail (too recent).
    Protected,
}

pub fn evaluate_artifact(
    artifact: &Artifact,
    preset: PresetKind,
    config: &Config,
    now: DateTime<Utc>,
) -> PolicyDecision {
    if preset == PresetKind::Manual {
        return PolicyDecision::Optional;
    }

    // Active-project protection for project-local dependency directories
    if matches!(artifact.kind, ArtifactKind::ProjectDeps) {
        if let Some(last_active) = artifact.last_active {
            let age_hours = (now - last_active).num_hours();
            if age_hours < config.active_protection_hours {
                return PolicyDecision::Protected;
            }
        }
    }

    let age_days = artifact.age_days(now);

    match preset {
        PresetKind::Conservative => match artifact.kind {
            ArtifactKind::GlobalCache
            | ArtifactKind::ProjectCache
            | ArtifactKind::DockerCache => PolicyDecision::Recommended,
            _ => PolicyDecision::Optional,
        },
        PresetKind::Balanced => match artifact.kind {
            ArtifactKind::GlobalCache
            | ArtifactKind::ProjectCache
            | ArtifactKind::DockerCache
            | ArtifactKind::DockerContainer => PolicyDecision::Recommended,
            ArtifactKind::ProjectDeps => {
                if artifact.risk >= RiskLevel::Medium {
                    PolicyDecision::Optional
                } else if matches!(age_days, Some(days) if days >= config.balanced_stale_days) {
                    PolicyDecision::Recommended
                } else {
                    PolicyDecision::Optional
                }
            }
            ArtifactKind::DockerImage => match age_days {
                Some(days) if days >= config.balanced_stale_days => PolicyDecision::Recommended,
                _ => PolicyDecision::Optional,
            },
            ArtifactKind::GlobalStore | ArtifactKind::DockerVolumeOrNetwork => {
                PolicyDecision::Optional
            }
        },
        PresetKind::Aggressive => match artifact.kind {
            ArtifactKind::GlobalCache
            | ArtifactKind::GlobalStore
            | ArtifactKind::ProjectCache
            | ArtifactKind::ProjectDeps
            | ArtifactKind::DockerCache
            | ArtifactKind::DockerContainer
            | ArtifactKind::DockerImage
            | ArtifactKind::DockerVolumeOrNetwork => PolicyDecision::Recommended,
        },
        PresetKind::Manual => PolicyDecision::Optional,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::{CleanAction, ProviderId, RiskLevel};
    use chrono::Duration;
    use std::path::PathBuf;

    fn sample_artifact(kind: ArtifactKind, days_old: i64) -> Artifact {
        let now = Utc::now();
        Artifact {
            id: "test".into(),
            provider: ProviderId::Node,
            kind,
            name: "node_modules".into(),
            target_display: "/tmp/app/node_modules".into(),
            path: Some(PathBuf::from("/tmp/app/node_modules")),
            size_bytes: 1024,
            last_active: Some(now - Duration::days(days_old)),
            risk: RiskLevel::Low,
            action: CleanAction::DeletePath {
                path: PathBuf::from("/tmp/app/node_modules"),
            },
            notes: None,
        }
    }

    #[test]
    fn conservative_skips_project_deps() {
        let cfg = Config::default();
        let art = sample_artifact(ArtifactKind::ProjectDeps, 90);
        assert_eq!(
            evaluate_artifact(&art, PresetKind::Conservative, &cfg, Utc::now()),
            PolicyDecision::Optional
        );
    }

    #[test]
    fn balanced_recommends_stale_project_deps_only() {
        let cfg = Config::default();
        let stale = sample_artifact(ArtifactKind::ProjectDeps, 45);
        let fresh = sample_artifact(ArtifactKind::ProjectDeps, 5);
        let active = sample_artifact(ArtifactKind::ProjectDeps, 0);
        let now = Utc::now();

        assert_eq!(
            evaluate_artifact(&stale, PresetKind::Balanced, &cfg, now),
            PolicyDecision::Recommended
        );
        assert_eq!(
            evaluate_artifact(&fresh, PresetKind::Balanced, &cfg, now),
            PolicyDecision::Optional
        );
        assert_eq!(
            evaluate_artifact(&active, PresetKind::Balanced, &cfg, now),
            PolicyDecision::Protected
        );
    }

    #[test]
    fn aggressive_ignores_age_except_active_protection() {
        let cfg = Config::default();
        let now = Utc::now();
        let recent_2d = sample_artifact(ArtifactKind::ProjectDeps, 2);
        let active_0d = sample_artifact(ArtifactKind::ProjectDeps, 0);

        assert_eq!(
            evaluate_artifact(&recent_2d, PresetKind::Aggressive, &cfg, now),
            PolicyDecision::Recommended
        );
        assert_eq!(
            evaluate_artifact(&active_0d, PresetKind::Aggressive, &cfg, now),
            PolicyDecision::Protected
        );
    }

    #[test]
    fn balanced_skips_medium_risk_project_deps() {
        let cfg = Config::default();
        let mut art = sample_artifact(ArtifactKind::ProjectDeps, 90);
        art.risk = RiskLevel::Medium;
        assert_eq!(
            evaluate_artifact(&art, PresetKind::Balanced, &cfg, Utc::now()),
            PolicyDecision::Optional
        );
    }

    #[test]
    fn manual_never_auto_recommends() {
        let cfg = Config::default();
        let cache = sample_artifact(ArtifactKind::GlobalCache, 100);
        assert_eq!(
            evaluate_artifact(&cache, PresetKind::Manual, &cfg, Utc::now()),
            PolicyDecision::Optional
        );
    }
}
