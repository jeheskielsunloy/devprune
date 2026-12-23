use directories::BaseDirs;

use crate::config::Config;
use crate::provider::{
    Artifact, ArtifactKind, CleanAction, DiscoveryReport, ItemError, Provider, ProviderId,
    RiskLevel,
};
use crate::scanner::{find_project_targets, newest_dir_mtime, path_size_bytes};

pub struct PythonProvider;

impl Provider for PythonProvider {
    fn id(&self) -> ProviderId {
        ProviderId::Python
    }

    fn discover(&self, config: &Config) -> DiscoveryReport {
        let mut report = DiscoveryReport::default();

        // 1. Global caches
        if let Some(base) = BaseDirs::new() {
            let cache_dir = base.cache_dir();
            let home = base.home_dir();
            let global_targets = [
                ("pip cache", cache_dir.join("pip")),
                ("uv cache", cache_dir.join("uv")),
                ("poetry cache", cache_dir.join("pypoetry/cache")),
                ("conda pkgs cache", home.join(".conda/pkgs")),
            ];
            for (name, path) in global_targets {
                if path.is_dir() {
                    let size_bytes = path_size_bytes(&path);
                    if size_bytes > 0 {
                        report.artifacts.push(Artifact {
                            id: format!("python:global:{}", path.display()),
                            provider: ProviderId::Python,
                            kind: ArtifactKind::GlobalCache,
                            name: name.to_string(),
                            target_display: path.display().to_string(),
                            last_active: newest_dir_mtime(&path),
                            path: Some(path.clone()),
                            size_bytes,
                            risk: RiskLevel::Safe,
                            action: CleanAction::DeletePath { path },
                            notes: None,
                        });
                    }
                }
            }
        }

        // 2. Project-local virtualenvs & Python caches
        match config.build_exclude_set() {
            Ok(excludes) => {
                let targets = [
                    ".venv",
                    "venv",
                    "__pycache__",
                    ".pytest_cache",
                    ".mypy_cache",
                    ".ruff_cache",
                ];
                for found in find_project_targets(config, &targets, &excludes) {
                    if found.size_bytes == 0 {
                        continue;
                    }
                    let is_venv = matches!(found.matched_name.as_str(), ".venv" | "venv");
                    let (kind, risk, notes) = if is_venv {
                        if has_python_manifest(&found.project_root) {
                            (ArtifactKind::ProjectDeps, RiskLevel::Low, None)
                        } else {
                            (
                                ArtifactKind::ProjectDeps,
                                RiskLevel::Medium,
                                Some("No Python manifest/lockfile found alongside venv".into()),
                            )
                        }
                    } else {
                        (ArtifactKind::ProjectCache, RiskLevel::Safe, None)
                    };
                    let proj_name = found
                        .project_root
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("project");
                    report.artifacts.push(Artifact {
                        id: format!("python:proj:{}", found.path.display()),
                        provider: ProviderId::Python,
                        kind,
                        name: format!("{proj_name}/{}", found.matched_name),
                        target_display: found.path.display().to_string(),
                        path: Some(found.path.clone()),
                        size_bytes: found.size_bytes,
                        last_active: found.last_active,
                        risk,
                        action: CleanAction::DeletePath { path: found.path },
                        notes,
                    });
                }
            }
            Err(e) => report.errors.push(ItemError {
                provider: Some(ProviderId::Python),
                target: "exclude_globs".into(),
                message: e.to_string(),
            }),
        }

        report
    }
}

fn has_python_manifest(project_root: &std::path::Path) -> bool {
    const MANIFESTS: &[&str] = &[
        "pyproject.toml",
        "requirements.txt",
        "requirements-dev.txt",
        "setup.py",
        "setup.cfg",
        "Pipfile",
        "poetry.lock",
        "uv.lock",
    ];
    MANIFESTS.iter().any(|m| project_root.join(m).is_file())
}
