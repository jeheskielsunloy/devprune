use chrono::{DateTime, Utc};
use serde::Deserialize;
use std::collections::HashSet;
use std::process::Command;

use crate::config::Config;
use crate::provider::{
    Artifact, ArtifactKind, CleanAction, DiscoveryReport, ItemError, Provider, ProviderId,
    RiskLevel,
};

pub struct DockerProvider;

impl Provider for DockerProvider {
    fn id(&self) -> ProviderId {
        ProviderId::Docker
    }

    fn discover(&self, _config: &Config) -> DiscoveryReport {
        let mut report = DiscoveryReport::default();

        // Check if docker CLI is available and daemon is responsive
        let ping = Command::new("docker")
            .args(["info", "--format", "{{.ServerVersion}}"])
            .output();

        match ping {
            Ok(out) if out.status.success() => {}
            Ok(out) => {
                let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
                if !stderr.is_empty() {
                    report.errors.push(ItemError {
                        provider: Some(ProviderId::Docker),
                        target: "docker daemon".into(),
                        message: format!("Docker daemon unavailable: {stderr}"),
                    });
                }
                return report;
            }
            Err(_) => {
                // Docker not installed — skip silently
                return report;
            }
        }

        discover_build_cache(&mut report);
        discover_containers(&mut report);
        discover_images(&mut report);
        discover_volumes(&mut report);

        report
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct DockerDfRow {
    #[serde(rename = "Type")]
    kind: String,
    reclaimable: String,
}

fn discover_build_cache(report: &mut DiscoveryReport) {
    let Ok(out) = Command::new("docker")
        .args(["system", "df", "--format", "{{json .}}"])
        .output()
    else {
        return;
    };
    if !out.status.success() {
        return;
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    for line in stdout.lines() {
        let Ok(row) = serde_json::from_str::<DockerDfRow>(line) else {
            continue;
        };
        if row.kind.eq_ignore_ascii_case("Build Cache") {
            let size_bytes = parse_docker_size(&row.reclaimable);
            if size_bytes > 0 {
                report.artifacts.push(Artifact {
                    id: "docker:build-cache".into(),
                    provider: ProviderId::Docker,
                    kind: ArtifactKind::DockerCache,
                    name: "docker build cache".into(),
                    target_display: "docker builder prune -f".into(),
                    path: None,
                    size_bytes,
                    last_active: None,
                    risk: RiskLevel::Safe,
                    action: CleanAction::RunCommand {
                        program: "docker".into(),
                        args: vec!["builder".into(), "prune".into(), "-f".into()],
                    },
                    notes: None,
                });
            }
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct DockerContainerRow {
    #[serde(rename = "ID")]
    id: String,
    names: String,
    state: String,
    size: String,
}

fn discover_containers(report: &mut DiscoveryReport) {
    let Ok(out) = Command::new("docker")
        .args(["ps", "-a", "--format", "{{json .}}"])
        .output()
    else {
        return;
    };
    if !out.status.success() {
        return;
    }
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        let Ok(row) = serde_json::from_str::<DockerContainerRow>(line) else {
            continue;
        };
        if row.state.eq_ignore_ascii_case("running") {
            continue;
        }
        let size_bytes = parse_docker_size(&row.size);
        report.artifacts.push(Artifact {
            id: format!("docker:container:{}", row.id),
            provider: ProviderId::Docker,
            kind: ArtifactKind::DockerContainer,
            name: format!("container: {}", row.names),
            target_display: format!("{} ({})", row.names, row.id),
            path: None,
            size_bytes,
            last_active: None,
            risk: RiskLevel::Low,
            action: CleanAction::RunCommand {
                program: "docker".into(),
                args: vec!["rm".into(), row.id],
            },
            notes: Some(format!("state: {}", row.state)),
        });
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct DockerImageRow {
    #[serde(rename = "ID")]
    id: String,
    repository: String,
    tag: String,
    size: String,
    created_at: String,
}

fn discover_images(report: &mut DiscoveryReport) {
    let in_use = docker_in_use_images();
    let Ok(out) = Command::new("docker")
        .args(["images", "--format", "{{json .}}"])
        .output()
    else {
        return;
    };
    if !out.status.success() {
        return;
    }
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        let Ok(row) = serde_json::from_str::<DockerImageRow>(line) else {
            continue;
        };
        let dangling = row.repository == "<none>" || row.tag == "<none>";
        let ref_tag = format!("{}:{}", row.repository, row.tag);
        if !dangling && (in_use.contains(&ref_tag) || in_use.contains(&row.id) || in_use.contains(&row.repository)) {
            continue;
        }
        let size_bytes = parse_docker_size(&row.size);
        let last_active = parse_docker_created(&row.created_at);
        let display = if dangling {
            format!("<dangling> ({})", row.id)
        } else {
            format!("{}:{}", row.repository, row.tag)
        };
        report.artifacts.push(Artifact {
            id: format!("docker:image:{}", row.id),
            provider: ProviderId::Docker,
            kind: if dangling {
                ArtifactKind::DockerCache
            } else {
                ArtifactKind::DockerImage
            },
            name: display.clone(),
            target_display: display,
            path: None,
            size_bytes,
            last_active,
            risk: if dangling {
                RiskLevel::Safe
            } else {
                RiskLevel::Medium
            },
            action: CleanAction::RunCommand {
                program: "docker".into(),
                args: vec!["image".into(), "rm".into(), row.id],
            },
            notes: None,
        });
    }
}

fn docker_in_use_images() -> HashSet<String> {
    let Ok(out) = Command::new("docker")
        .args(["ps", "-a", "--format", "{{.Image}}"])
        .output()
    else {
        return HashSet::new();
    };
    if !out.status.success() {
        return HashSet::new();
    }
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct DockerVolumeRow {
    name: String,
}

fn discover_volumes(report: &mut DiscoveryReport) {
    let Ok(out) = Command::new("docker")
        .args(["volume", "ls", "-f", "dangling=true", "--format", "{{json .}}"])
        .output()
    else {
        return;
    };
    if !out.status.success() {
        return;
    }
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        let Ok(row) = serde_json::from_str::<DockerVolumeRow>(line) else {
            continue;
        };
        report.artifacts.push(Artifact {
            id: format!("docker:volume:{}", row.name),
            provider: ProviderId::Docker,
            kind: ArtifactKind::DockerVolumeOrNetwork,
            name: format!("volume: {}", row.name),
            target_display: row.name.clone(),
            path: None,
            size_bytes: 0,
            last_active: None,
            risk: RiskLevel::High,
            action: CleanAction::RunCommand {
                program: "docker".into(),
                args: vec!["volume".into(), "rm".into(), row.name],
            },
            notes: Some("Dangling Docker volume — may contain persistent data".into()),
        });
    }
}

/// Parse Docker human-readable sizes like "1.23GB", "450MB (100%)", "12.4kB", "0B".
pub fn parse_docker_size(raw: &str) -> u64 {
    let token = raw.split_whitespace().next().unwrap_or("");
    let token = token.split('(').next().unwrap_or("").trim();
    if token.is_empty() {
        return 0;
    }
    let split_idx = token
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(token.len());
    let num: f64 = token[..split_idx].parse().unwrap_or(0.0);
    let unit = token[split_idx..].trim().to_ascii_lowercase();
    let mult = match unit.as_str() {
        "b" | "" => 1.0,
        "kb" | "kib" => 1024.0,
        "mb" | "mib" => 1024.0 * 1024.0,
        "gb" | "gib" => 1024.0 * 1024.0 * 1024.0,
        "tb" | "tib" => 1024.0 * 1024.0 * 1024.0 * 1024.0,
        _ => 1.0,
    };
    (num * mult) as u64
}

fn parse_docker_created(raw: &str) -> Option<DateTime<Utc>> {
    // Example: "2025-11-10 12:34:56 +0700 +07"
    let prefix = raw.get(0..19)?;
    chrono::NaiveDateTime::parse_from_str(prefix, "%Y-%m-%d %H:%M:%S")
        .ok()
        .map(|ndt| ndt.and_utc())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_docker_human_sizes() {
        assert_eq!(parse_docker_size("0B"), 0);
        assert_eq!(parse_docker_size("2MB (100%)"), 2 * 1024 * 1024);
        assert!(parse_docker_size("1.5GB") > 1_500_000_000);
    }
}
