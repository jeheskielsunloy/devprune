use directories::BaseDirs;
use std::path::PathBuf;

use crate::config::Config;
use crate::provider::{
    Artifact, ArtifactKind, CleanAction, DiscoveryReport, ItemError, Provider, ProviderId,
    RiskLevel,
};
use crate::scanner::{find_project_targets, newest_dir_mtime, path_size_bytes};

pub struct RustProvider;

impl Provider for RustProvider {
    fn id(&self) -> ProviderId {
        ProviderId::Rust
    }

    fn discover(&self, config: &Config) -> DiscoveryReport {
        let mut report = DiscoveryReport::default();

        // 1. Global Cargo caches
        let cargo_home = std::env::var_os("CARGO_HOME")
            .map(PathBuf::from)
            .or_else(|| BaseDirs::new().map(|b| b.home_dir().join(".cargo")));

        if let Some(cargo) = cargo_home {
            let global_targets = [
                ("cargo registry cache", cargo.join("registry/cache"), ArtifactKind::GlobalCache, RiskLevel::Safe),
                ("cargo registry src", cargo.join("registry/src"), ArtifactKind::GlobalCache, RiskLevel::Safe),
                ("cargo git db", cargo.join("git/db"), ArtifactKind::GlobalCache, RiskLevel::Safe),
            ];
            for (name, path, kind, risk) in global_targets {
                if path.is_dir() {
                    let size_bytes = path_size_bytes(&path);
                    if size_bytes > 0 {
                        report.artifacts.push(Artifact {
                            id: format!("rust:global:{}", path.display()),
                            provider: ProviderId::Rust,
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

        // 2. Project-local Rust `target/` directories (only where Cargo.toml exists alongside)
        match config.build_exclude_set() {
            Ok(excludes) => {
                for found in find_project_targets(config, &["target"], &excludes) {
                    if !found.project_root.join("Cargo.toml").is_file() {
                        continue;
                    }
                    if found.size_bytes == 0 {
                        continue;
                    }
                    let proj_name = found
                        .project_root
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("crate");
                    report.artifacts.push(Artifact {
                        id: format!("rust:proj:{}", found.path.display()),
                        provider: ProviderId::Rust,
                        kind: ArtifactKind::ProjectDeps,
                        name: format!("{proj_name}/target"),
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
                provider: Some(ProviderId::Rust),
                target: "exclude_globs".into(),
                message: e.to_string(),
            }),
        }

        report
    }
}
