use directories::BaseDirs;
use std::path::PathBuf;

use crate::config::Config;
use crate::provider::{
    Artifact, ArtifactKind, CleanAction, DiscoveryReport, ItemError, Provider, ProviderId,
    RiskLevel,
};
use crate::scanner::{find_project_targets, newest_dir_mtime, path_size_bytes};

pub struct NodeProvider;

impl Provider for NodeProvider {
    fn id(&self) -> ProviderId {
        ProviderId::Node
    }

    fn discover(&self, config: &Config) -> DiscoveryReport {
        let mut report = DiscoveryReport::default();

        // 1. Global caches & stores
        if let Some(base) = BaseDirs::new() {
            let home = base.home_dir();
            let cache_dir = base.cache_dir();

            let global_targets: Vec<(&str, PathBuf, ArtifactKind, RiskLevel)> = vec![
                ("npm cache", home.join(".npm/_cacache"), ArtifactKind::GlobalCache, RiskLevel::Safe),
                ("npm cache (alt)", cache_dir.join("npm"), ArtifactKind::GlobalCache, RiskLevel::Safe),
                ("yarn cache", cache_dir.join("Yarn"), ArtifactKind::GlobalCache, RiskLevel::Safe),
                ("yarn berry cache", home.join(".yarn/berry/cache"), ArtifactKind::GlobalCache, RiskLevel::Safe),
                ("bun install cache", home.join(".bun/install/cache"), ArtifactKind::GlobalCache, RiskLevel::Safe),
                ("pnpm store", base.data_local_dir().join("pnpm/store"), ArtifactKind::GlobalStore, RiskLevel::Medium),
                ("pnpm store (home)", home.join(".pnpm-store"), ArtifactKind::GlobalStore, RiskLevel::Medium),
            ];

            for (name, path, kind, risk) in global_targets {
                if path.is_dir() {
                    let size_bytes = path_size_bytes(&path);
                    if size_bytes > 0 {
                        report.artifacts.push(Artifact {
                            id: format!("node:global:{}", path.display()),
                            provider: ProviderId::Node,
                            kind,
                            name: name.to_string(),
                            target_display: path.display().to_string(),
                            last_active: newest_dir_mtime(&path),
                            path: Some(path.clone()),
                            size_bytes,
                            risk,
                            action: CleanAction::DeletePath { path },
                            notes: None,
                        });
                    }
                }
            }
        }

        // 2. Project-local node_modules
        match config.build_exclude_set() {
            Ok(excludes) => {
                for found in find_project_targets(config, &["node_modules"], &excludes) {
                    if found.size_bytes == 0 || !is_dev_node_modules(&found.path, &found.project_root) {
                        continue;
                    }
                    let proj_name = found
                        .project_root
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("project");
                    report.artifacts.push(Artifact {
                        id: format!("node:proj:{}", found.path.display()),
                        provider: ProviderId::Node,
                        kind: ArtifactKind::ProjectDeps,
                        name: format!("{proj_name}/node_modules"),
                        target_display: found.path.display().to_string(),
                        path: Some(found.path.clone()),
                        size_bytes: found.size_bytes,
                        last_active: found.last_active,
                        risk: RiskLevel::Low,
                        action: CleanAction::DeletePath { path: found.path },
                        notes: None,
                    });
                }
            }
            Err(e) => report.errors.push(ItemError {
                provider: Some(ProviderId::Node),
                target: "exclude_globs".into(),
                message: e.to_string(),
            }),
        }

        report
    }
}

fn is_dev_node_modules(nm_path: &std::path::Path, project_root: &std::path::Path) -> bool {
    let in_asar = nm_path
        .components()
        .any(|c| c.as_os_str().to_string_lossy().ends_with(".asar.unpacked"));
    !in_asar && project_root.join("package.json").is_file()
}
