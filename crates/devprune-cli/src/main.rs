use anyhow::{bail, Result};
use chrono::Utc;
use clap::{Parser, Subcommand};
use devprune_core::config::Config;
use devprune_core::executor::{execute_clean, CleanOptions};
use devprune_core::format::{format_age, format_bytes};
use devprune_core::preset::{evaluate_artifact, PolicyDecision, PresetKind};
use devprune_core::provider::{Artifact, ProviderId};
use devprune_core::providers::discover_all;
use devprune_core::scheduler::{
    disable_schedule, enable_schedule, schedule_status, ScheduleFrequency,
};
use std::path::PathBuf;

#[derive(Parser)]
#[command(
    name = "devprune",
    version,
    about = "Cross-platform CLI & TUI to clean up development residuals"
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Subcommand)]
enum Commands {
    /// Launch interactive TUI (default when no subcommand is given)
    Tui {
        #[arg(long, value_name = "PRESET")]
        preset: Option<String>,
    },
    /// Scan and report reclaimable development artifacts
    Scan {
        #[arg(long, value_name = "PRESET")]
        preset: Option<String>,
        #[arg(long, value_name = "PROVIDER")]
        provider: Vec<String>,
        #[arg(long)]
        json: bool,
    },
    /// Clean artifacts (dry-run by default; pass --yes to delete)
    Clean {
        #[arg(long, value_name = "PRESET")]
        preset: Option<String>,
        #[arg(long, value_name = "PROVIDER")]
        provider: Vec<String>,
        #[arg(short = 'y', long)]
        yes: bool,
        #[arg(long)]
        trash: bool,
    },
    /// Manage OS-native periodic cleanup schedule
    Schedule {
        #[command(subcommand)]
        action: ScheduleAction,
    },
    /// Inspect or modify devprune configuration
    Config {
        #[command(subcommand)]
        action: ConfigAction,
    },
}

#[derive(Subcommand)]
enum ScheduleAction {
    Enable {
        #[arg(long, default_value = "weekly")]
        every: String,
        #[arg(long, default_value = "balanced")]
        preset: String,
    },
    Disable,
    Status,
    RunNow {
        #[arg(long, default_value = "balanced")]
        preset: String,
    },
}

#[derive(Subcommand)]
enum ConfigAction {
    Init,
    Show,
    AddRoot { path: PathBuf },
    RemoveRoot { path: PathBuf },
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let config = Config::load_or_default()?;

    match cli.command {
        None => {
            devprune_tui::run_tui(config.clone(), config.default_preset)?;
        }
        Some(Commands::Tui { preset }) => {
            let p = parse_preset(preset.as_deref(), config.default_preset)?;
            devprune_tui::run_tui(config, p)?;
        }
        Some(Commands::Scan {
            preset,
            provider,
            json,
        }) => {
            let p = parse_preset(preset.as_deref(), config.default_preset)?;
            let filter = parse_providers(&provider)?;
            let report = discover_all(&config, filter.as_deref());
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
                return Ok(());
            }
            print_scan_report(&config, p, &report.artifacts, &report.errors);
        }
        Some(Commands::Clean {
            preset,
            provider,
            yes,
            trash,
        }) => {
            let p = parse_preset(preset.as_deref(), config.default_preset)?;
            if p == PresetKind::Manual && yes {
                bail!("`--preset manual` has no automatic targets. Launch `devprune tui` to select items manually.");
            }
            let filter = parse_providers(&provider)?;
            let report = discover_all(&config, filter.as_deref());
            let now = Utc::now();
            let selected: Vec<&Artifact> = report
                .artifacts
                .iter()
                .filter(|a| evaluate_artifact(a, p, &config, now) == PolicyDecision::Recommended)
                .collect();

            if selected.is_empty() {
                println!("Nothing matched preset `{p}`.");
                return Ok(());
            }

            let total_bytes: u64 = selected.iter().map(|a| a.size_bytes).sum();
            println!(
                "{} {} artifact(s) ({}) using preset `{p}`...",
                if yes { "Cleaning" } else { "[DRY-RUN] Would clean" },
                selected.len(),
                format_bytes(total_bytes)
            );
            for art in &selected {
                println!(
                    "  - [{}] {} ({}) — {}",
                    art.provider,
                    art.name,
                    format_bytes(art.size_bytes),
                    art.target_display
                );
            }

            if !yes {
                println!("\nDry-run only. Re-run with `--yes` (and optional `--trash`) to execute.");
                return Ok(());
            }

            let res = execute_clean(
                &selected,
                CleanOptions {
                    dry_run: false,
                    use_trash: trash,
                },
                |_, _, _| {},
            );
            println!(
                "\nDone: cleaned {} item(s), freed {}.",
                res.cleaned_count,
                format_bytes(res.freed_bytes)
            );
            for err in res.errors {
                eprintln!("  [error] {}: {}", err.target, err.message);
            }
        }
        Some(Commands::Schedule { action }) => match action {
            ScheduleAction::Enable { every, preset } => {
                let freq = ScheduleFrequency::from_str_loose(&every)
                    .ok_or_else(|| anyhow::anyhow!("Invalid frequency `{every}` (use daily|weekly|monthly)"))?;
                let p = parse_preset(Some(&preset), config.default_preset)?;
                if p == PresetKind::Manual {
                    bail!("Scheduled cleanup cannot use `manual` preset; choose conservative, balanced, or aggressive.");
                }
                let exe = std::env::current_exe()?;
                let msg = enable_schedule(&exe, p, freq)?;
                println!("{msg}");
            }
            ScheduleAction::Disable => {
                println!("{}", disable_schedule()?);
            }
            ScheduleAction::Status => {
                let st = schedule_status()?;
                println!("Backend:   {}", st.backend);
                println!("Installed: {}", st.installed);
                println!("Active:    {}", st.active);
                println!("Detail:    {}", st.detail);
            }
            ScheduleAction::RunNow { preset } => {
                let p = parse_preset(Some(&preset), config.default_preset)?;
                if p == PresetKind::Manual {
                    bail!("Cannot run-now with `manual` preset.");
                }
                let report = discover_all(&config, None);
                let now = Utc::now();
                let selected: Vec<&Artifact> = report
                    .artifacts
                    .iter()
                    .filter(|a| evaluate_artifact(a, p, &config, now) == PolicyDecision::Recommended)
                    .collect();
                let res = execute_clean(
                    &selected,
                    CleanOptions {
                        dry_run: false,
                        use_trash: false,
                    },
                    |_, _, _| {},
                );
                println!(
                    "Scheduled run ({p}): cleaned {} item(s), freed {}, {} error(s).",
                    res.cleaned_count,
                    format_bytes(res.freed_bytes),
                    res.errors.len()
                );
            }
        },
        Some(Commands::Config { action }) => handle_config(config, action)?,
    }

    Ok(())
}

fn handle_config(mut config: Config, action: ConfigAction) -> Result<()> {
    let path = Config::config_file_path()?;
    match action {
        ConfigAction::Init => {
            config.save_to(&path)?;
            println!("Wrote default config to {}", path.display());
        }
        ConfigAction::Show => {
            println!("# Config path: {}", path.display());
            println!("{}", toml::to_string_pretty(&config)?);
        }
        ConfigAction::AddRoot { path: root } => {
            if !config.scan_roots.contains(&root) {
                config.scan_roots.push(root.clone());
                config.save_to(&path)?;
            }
            println!("Added scan root: {}", root.display());
        }
        ConfigAction::RemoveRoot { path: root } => {
            config.scan_roots.retain(|r| r != &root);
            config.save_to(&path)?;
            println!("Removed scan root: {}", root.display());
        }
    }
    Ok(())
}

fn parse_preset(raw: Option<&str>, default: PresetKind) -> Result<PresetKind> {
    match raw {
        None => Ok(default),
        Some(s) => PresetKind::from_str_loose(s)
            .ok_or_else(|| anyhow::anyhow!("Unknown preset `{s}` (use conservative|balanced|aggressive|manual)")),
    }
}

fn parse_providers(raw: &[String]) -> Result<Option<Vec<ProviderId>>> {
    if raw.is_empty() {
        return Ok(None);
    }
    let mut out = Vec::with_capacity(raw.len());
    for item in raw {
        let id = ProviderId::from_str_loose(item)
            .ok_or_else(|| anyhow::anyhow!("Unknown provider `{item}` (use docker|node|rust|python|go)"))?;
        out.push(id);
    }
    Ok(Some(out))
}

fn print_scan_report(
    config: &Config,
    preset: PresetKind,
    artifacts: &[Artifact],
    errors: &[devprune_core::provider::ItemError],
) {
    let now = Utc::now();
    let total: u64 = artifacts.iter().map(|a| a.size_bytes).sum();
    let mut rec_bytes = 0u64;
    let mut rec_count = 0usize;

    println!(
        "devprune scan (preset: {preset}) — {} artifacts, {} total\n",
        artifacts.len(),
        format_bytes(total)
    );

    for art in artifacts {
        let decision = evaluate_artifact(art, preset, config, now);
        if decision == PolicyDecision::Recommended {
            rec_bytes += art.size_bytes;
            rec_count += 1;
        }
        let tag = match decision {
            PolicyDecision::Recommended => "REC ",
            PolicyDecision::Optional => "OPT ",
            PolicyDecision::Protected => "PROT",
        };
        println!(
            "[{tag}] {:7} {:10} {:>5}  {} ({})",
            art.provider,
            format_bytes(art.size_bytes),
            format_age(art.last_active, now),
            art.name,
            art.kind.label()
        );
    }

    println!(
        "\nRecommended by `{preset}`: {rec_count} item(s), {}",
        format_bytes(rec_bytes)
    );
    if !errors.is_empty() {
        println!("\nWarnings ({}):", errors.len());
        for err in errors {
            println!("  - {}: {}", err.target, err.message);
        }
    }
}
