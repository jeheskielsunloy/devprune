use chrono::{DateTime, Utc};
use globset::GlobSet;
use rayon::prelude::*;
use std::fs;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

use crate::config::Config;

#[derive(Debug, Clone)]
pub struct FoundTarget {
    pub matched_name: String,
    pub path: PathBuf,
    pub project_root: PathBuf,
    pub size_bytes: u64,
    pub last_active: Option<DateTime<Utc>>,
}

/// Compute total size of a file or directory tree in bytes.
pub fn path_size_bytes(path: &Path) -> u64 {
    if path.is_file() {
        return fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    }
    WalkDir::new(path)
        .follow_links(false)
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_file())
        .filter_map(|e| e.metadata().ok())
        .map(|m| m.len())
        .sum()
}

/// Estimate when a project was last actively used by inspecting top-level files,
/// lockfiles, and `.git/HEAD` / `.git/index` mtimes inside `project_root`.
pub fn project_last_active(project_root: &Path) -> Option<DateTime<Utc>> {
    let mut newest: Option<std::time::SystemTime> = None;

    let mut consider = |p: &Path| {
        if let Ok(meta) = fs::metadata(p) {
            if let Ok(modified) = meta.modified() {
                newest = Some(match newest {
                    Some(prev) if prev > modified => prev,
                    _ => modified,
                });
            }
        }
    };

    consider(project_root);
    consider(&project_root.join(".git/HEAD"));
    consider(&project_root.join(".git/index"));

    if let Ok(entries) = fs::read_dir(project_root) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_file() {
                consider(&p);
            }
        }
    }

    newest.map(DateTime::<Utc>::from)
}

/// Walk `config.scan_roots` looking for directories whose file name matches one of `target_names`.
/// Does not descend into matched directories or excluded globs.
pub fn find_project_targets(
    config: &Config,
    target_names: &[&str],
    excludes: &GlobSet,
) -> Vec<FoundTarget> {
    let mut matched_dirs: Vec<(String, PathBuf)> = Vec::new();

    for root in &config.scan_roots {
        if !root.is_dir() {
            continue;
        }
        let mut iter = WalkDir::new(root)
            .max_depth(config.max_scan_depth)
            .follow_links(false)
            .into_iter();

        while let Some(entry) = iter.next() {
            let Ok(entry) = entry else { continue };
            if !entry.file_type().is_dir() {
                continue;
            }
            let path = entry.path();
            if excludes.is_match(path) {
                iter.skip_current_dir();
                continue;
            }
            let Some(name) = entry.file_name().to_str() else {
                continue;
            };
            if target_names.contains(&name) {
                matched_dirs.push((name.to_string(), path.to_path_buf()));
                iter.skip_current_dir();
            }
        }
    }

    matched_dirs
        .into_par_iter()
        .map(|(matched_name, path)| {
            let project_root = path.parent().unwrap_or(&path).to_path_buf();
            let size_bytes = path_size_bytes(&path);
            let last_active = project_last_active(&project_root);
            FoundTarget {
                matched_name,
                path,
                project_root,
                size_bytes,
                last_active,
            }
        })
        .collect()
}

pub fn newest_dir_mtime(path: &Path) -> Option<DateTime<Utc>> {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .map(DateTime::<Utc>::from)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::tempdir;

    #[test]
    fn finds_target_without_descending_into_nested() {
        let dir = tempdir().unwrap();
        let proj = dir.path().join("my-app");
        let nm = proj.join("node_modules");
        let nested_nm = nm.join("pkg").join("node_modules");
        fs::create_dir_all(&nested_nm).unwrap();
        let mut f = fs::File::create(nm.join("bundle.js")).unwrap();
        f.write_all(&[1u8; 512]).unwrap();

        let cfg = Config {
            scan_roots: vec![dir.path().to_path_buf()],
            ..Config::default()
        };
        let excludes = cfg.build_exclude_set().unwrap();
        let found = find_project_targets(&cfg, &["node_modules"], &excludes);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].path, nm);
        assert!(found[0].size_bytes >= 512);
    }
}
