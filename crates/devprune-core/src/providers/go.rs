use directories::BaseDirs;
use std::path::PathBuf;

use crate::config::Config;
use crate::provider::{
    Artifact, ArtifactKind, CleanAction, DiscoveryReport, Provider, ProviderId, RiskLevel,
};
use crate::scanner::{newest_dir_mtime, path_size_bytes};

pub struct GoProvider;

impl Provider for GoProvider {
    fn id(&self) -> ProviderId {
        ProviderId::Go
    }

    fn discover(&self, _config: &Config) -> DiscoveryReport {
        let mut report = DiscoveryReport::default();
        let Some(base) = BaseDirs::new() else {
            return report;
        };

        let go_cache = std::env::var_os("GOCACHE")
            .map(PathBuf::from)
            .unwrap_or_else(|| base.cache_dir().join("go-build"));

        if go_cache.is_dir() {
            let size_bytes = path_size_bytes(&go_cache);
            if size_bytes > 0 {
                report.artifacts.push(Artifact {
                    id: format!("go:cache:{}", go_cache.display()),
                    provider: ProviderId::Go,
                    kind: ArtifactKind::GlobalCache,
                    name: "go build cache".into(),
                    target_display: go_cache.display().to_string(),
                    last_active: newest_dir_mtime(&go_cache),
                    path: Some(go_cache.clone()),
                    size_bytes,
                    risk: RiskLevel::Safe,
                    action: CleanAction::DeletePath { path: go_cache },
                    notes: None,
                });
            }
        }

        let go_mod_cache = std::env::var_os("GOMODCACHE")
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("GOPATH")
                    .map(PathBuf::from)
                    .map(|p| p.join("pkg/mod"))
            })
            .unwrap_or_else(|| base.home_dir().join("go/pkg/mod"));

        if go_mod_cache.is_dir() {
            let size_bytes = path_size_bytes(&go_mod_cache);
            if size_bytes > 0 {
                report.artifacts.push(Artifact {
                    id: format!("go:modcache:{}", go_mod_cache.display()),
                    provider: ProviderId::Go,
                    kind: ArtifactKind::GlobalStore,
                    name: "go module cache".into(),
                    target_display: go_mod_cache.display().to_string(),
                    last_active: newest_dir_mtime(&go_mod_cache),
                    path: Some(go_mod_cache.clone()),
                    size_bytes,
                    risk: RiskLevel::Medium,
                    action: CleanAction::DeletePath { path: go_mod_cache },
                    notes: Some("Requires network to re-download Go modules".into()),
                });
            }
        }

        report
    }
}
