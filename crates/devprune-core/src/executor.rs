use std::fs;
use std::path::Path;
use std::process::Command;

use crate::provider::{Artifact, CleanAction, ItemError};

#[derive(Debug, Clone, Copy)]
pub struct CleanOptions {
    pub dry_run: bool,
    pub use_trash: bool,
}

impl Default for CleanOptions {
    fn default() -> Self {
        Self {
            dry_run: true,
            use_trash: false,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct CleanResult {
    pub cleaned_count: usize,
    pub freed_bytes: u64,
    pub dry_run: bool,
    pub errors: Vec<ItemError>,
}

pub fn execute_clean<F>(
    artifacts: &[&Artifact],
    options: CleanOptions,
    mut on_progress: F,
) -> CleanResult
where
    F: FnMut(usize, usize, &Artifact),
{
    let mut result = CleanResult {
        dry_run: options.dry_run,
        ..Default::default()
    };
    let total = artifacts.len();

    for (idx, artifact) in artifacts.iter().enumerate() {
        on_progress(idx + 1, total, artifact);

        if options.dry_run {
            result.cleaned_count += 1;
            result.freed_bytes += artifact.size_bytes;
            continue;
        }

        match &artifact.action {
            CleanAction::DeletePath { path } => match remove_path(path, options.use_trash) {
                Ok(()) => {
                    result.cleaned_count += 1;
                    result.freed_bytes += artifact.size_bytes;
                }
                Err(msg) => {
                    result.errors.push(ItemError {
                        provider: Some(artifact.provider),
                        target: artifact.target_display.clone(),
                        message: msg,
                    });
                }
            },
            CleanAction::RunCommand { program, args } => match run_cmd(program, args) {
                Ok(()) => {
                    result.cleaned_count += 1;
                    result.freed_bytes += artifact.size_bytes;
                }
                Err(msg) => {
                    result.errors.push(ItemError {
                        provider: Some(artifact.provider),
                        target: artifact.target_display.clone(),
                        message: msg,
                    });
                }
            },
        }
    }

    result
}

fn remove_path(path: &Path, use_trash: bool) -> Result<(), String> {
    if !path.exists() {
        return Ok(());
    }
    if use_trash {
        return trash::delete(path).map_err(|e| format!("Trash failed: {e}"));
    }
    if path.is_dir() {
        fs::remove_dir_all(path).map_err(|e| format!("Failed to remove dir: {e}"))
    } else {
        fs::remove_file(path).map_err(|e| format!("Failed to remove file: {e}"))
    }
}

fn run_cmd(program: &str, args: &[String]) -> Result<(), String> {
    let out = Command::new(program)
        .args(args)
        .output()
        .map_err(|e| format!("Failed to spawn `{program}`: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(if stderr.is_empty() {
            format!("`{program}` exited with {}", out.status)
        } else {
            stderr
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::{ArtifactKind, ProviderId, RiskLevel};
    use std::io::Write;
    use tempfile::tempdir;

    #[test]
    fn dry_run_preserves_files_and_yes_deletes() {
        let dir = tempdir().unwrap();
        let target = dir.path().join("node_modules");
        fs::create_dir_all(&target).unwrap();
        let file = target.join("a.js");
        let mut f = fs::File::create(&file).unwrap();
        f.write_all(b"hello").unwrap();

        let art = Artifact {
            id: "1".into(),
            provider: ProviderId::Node,
            kind: ArtifactKind::ProjectDeps,
            name: "app/node_modules".into(),
            target_display: target.display().to_string(),
            path: Some(target.clone()),
            size_bytes: 5,
            last_active: None,
            risk: RiskLevel::Low,
            action: CleanAction::DeletePath {
                path: target.clone(),
            },
            notes: None,
        };

        let dry = execute_clean(
            &[&art],
            CleanOptions {
                dry_run: true,
                use_trash: false,
            },
            |_, _, _| {},
        );
        assert_eq!(dry.cleaned_count, 1);
        assert_eq!(dry.freed_bytes, 5);
        assert!(target.exists());

        let live = execute_clean(
            &[&art],
            CleanOptions {
                dry_run: false,
                use_trash: false,
            },
            |_, _, _| {},
        );
        assert_eq!(live.cleaned_count, 1);
        assert!(live.errors.is_empty());
        assert!(!target.exists());
    }
}
