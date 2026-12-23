use directories::BaseDirs;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::error::{DevpruneError, Result};
use crate::preset::PresetKind;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ScheduleFrequency {
    Daily,
    Weekly,
    Monthly,
}

impl ScheduleFrequency {
    pub fn from_str_loose(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "daily" | "day" => Some(Self::Daily),
            "weekly" | "week" => Some(Self::Weekly),
            "monthly" | "month" => Some(Self::Monthly),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Daily => "daily",
            Self::Weekly => "weekly",
            Self::Monthly => "monthly",
        }
    }
}

impl fmt::Display for ScheduleFrequency {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

#[derive(Debug, Clone)]
pub struct ScheduleStatus {
    pub backend: &'static str,
    pub installed: bool,
    pub active: bool,
    pub detail: String,
}

pub trait CommandRunner {
    fn run(&self, program: &str, args: &[&str]) -> Result<(bool, String, String)>;
}

pub struct SystemCommandRunner;

impl CommandRunner for SystemCommandRunner {
    fn run(&self, program: &str, args: &[&str]) -> Result<(bool, String, String)> {
        let out = Command::new(program)
            .args(args)
            .output()
            .map_err(|e| DevpruneError::Scheduler(format!("Failed to run `{program}`: {e}")))?;
        Ok((
            out.status.success(),
            String::from_utf8_lossy(&out.stdout).to_string(),
            String::from_utf8_lossy(&out.stderr).to_string(),
        ))
    }
}

pub fn render_systemd_service(exe_path: &Path, preset: PresetKind) -> String {
    format!(
        "[Unit]\n\
         Description=devprune scheduled cleanup ({preset})\n\n\
         [Service]\n\
         Type=oneshot\n\
         ExecStart=\"{}\" clean --preset {preset} --yes\n",
        exe_path.display()
    )
}

pub fn render_systemd_timer(freq: ScheduleFrequency) -> String {
    let on_cal = match freq {
        ScheduleFrequency::Daily => "daily",
        ScheduleFrequency::Weekly => "weekly",
        ScheduleFrequency::Monthly => "monthly",
    };
    format!(
        "[Unit]\n\
         Description=devprune periodic cleanup timer ({freq})\n\n\
         [Timer]\n\
         OnCalendar={on_cal}\n\
         Persistent=true\n\n\
         [Install]\n\
         WantedBy=timers.target\n"
    )
}

pub fn render_launchd_plist(exe_path: &Path, preset: PresetKind, freq: ScheduleFrequency) -> String {
    let interval_secs: u64 = match freq {
        ScheduleFrequency::Daily => 86_400,
        ScheduleFrequency::Weekly => 604_800,
        ScheduleFrequency::Monthly => 2_592_000,
    };
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\">\n\
         <dict>\n\
           <key>Label</key>\n\
           <string>com.devprune.clean</string>\n\
           <key>ProgramArguments</key>\n\
           <array>\n\
             <string>{}</string>\n\
             <string>clean</string>\n\
             <string>--preset</string>\n\
             <string>{preset}</string>\n\
             <string>--yes</string>\n\
           </array>\n\
           <key>StartInterval</key>\n\
           <integer>{interval_secs}</integer>\n\
           <key>RunAtLoad</key>\n\
           <false/>\n\
         </dict>\n\
         </plist>\n",
        exe_path.display()
    )
}

pub fn windows_schtasks_create_args(
    exe_path: &Path,
    preset: PresetKind,
    freq: ScheduleFrequency,
) -> Vec<String> {
    let sc = match freq {
        ScheduleFrequency::Daily => "DAILY",
        ScheduleFrequency::Weekly => "WEEKLY",
        ScheduleFrequency::Monthly => "MONTHLY",
    };
    vec![
        "/Create".into(),
        "/F".into(),
        "/TN".into(),
        "devprune-clean".into(),
        "/SC".into(),
        sc.into(),
        "/TR".into(),
        format!("\"{}\" clean --preset {preset} --yes", exe_path.display()),
    ]
}

pub fn enable_schedule(
    exe_path: &Path,
    preset: PresetKind,
    freq: ScheduleFrequency,
) -> Result<String> {
    let runner = SystemCommandRunner;
    enable_schedule_with_runner(&runner, exe_path, preset, freq)
}

pub fn enable_schedule_with_runner(
    runner: &dyn CommandRunner,
    exe_path: &Path,
    preset: PresetKind,
    freq: ScheduleFrequency,
) -> Result<String> {
    if cfg!(target_os = "linux") {
        let dir = linux_systemd_dir()?;
        fs::create_dir_all(&dir).map_err(|source| DevpruneError::Io {
            path: dir.clone(),
            source,
        })?;
        let service_path = dir.join("devprune-clean.service");
        let timer_path = dir.join("devprune-clean.timer");
        fs::write(&service_path, render_systemd_service(exe_path, preset)).map_err(|source| {
            DevpruneError::Io {
                path: service_path.clone(),
                source,
            }
        })?;
        fs::write(&timer_path, render_systemd_timer(freq)).map_err(|source| DevpruneError::Io {
            path: timer_path.clone(),
            source,
        })?;

        let _ = runner.run("systemctl", &["--user", "daemon-reload"])?;
        let (ok, _, stderr) =
            runner.run("systemctl", &["--user", "enable", "--now", "devprune-clean.timer"])?;
        if !ok {
            return Err(DevpruneError::Scheduler(format!(
                "systemctl enable failed: {}",
                stderr.trim()
            )));
        }
        Ok(format!(
            "Enabled systemd user timer ({freq}, preset={preset}) at {}",
            timer_path.display()
        ))
    } else if cfg!(target_os = "macos") {
        let plist = macos_plist_path()?;
        if let Some(parent) = plist.parent() {
            fs::create_dir_all(parent).map_err(|source| DevpruneError::Io {
                path: parent.to_path_buf(),
                source,
            })?;
        }
        fs::write(&plist, render_launchd_plist(exe_path, preset, freq)).map_err(|source| {
            DevpruneError::Io {
                path: plist.clone(),
                source,
            }
        })?;
        let plist_str = plist.to_string_lossy().to_string();
        let _ = runner.run("launchctl", &["unload", &plist_str]);
        let (ok, _, stderr) = runner.run("launchctl", &["load", &plist_str])?;
        if !ok {
            return Err(DevpruneError::Scheduler(format!(
                "launchctl load failed: {}",
                stderr.trim()
            )));
        }
        Ok(format!(
            "Enabled launchd agent ({freq}, preset={preset}) at {}",
            plist.display()
        ))
    } else if cfg!(target_os = "windows") {
        let owned = windows_schtasks_create_args(exe_path, preset, freq);
        let refs: Vec<&str> = owned.iter().map(String::as_str).collect();
        let (ok, _, stderr) = runner.run("schtasks", &refs)?;
        if !ok {
            return Err(DevpruneError::Scheduler(format!(
                "schtasks /Create failed: {}",
                stderr.trim()
            )));
        }
        Ok(format!(
            "Enabled Windows Task Scheduler task `devprune-clean` ({freq}, preset={preset})"
        ))
    } else {
        Err(DevpruneError::Scheduler(
            "Unsupported OS for native scheduling".into(),
        ))
    }
}

pub fn disable_schedule() -> Result<String> {
    let runner = SystemCommandRunner;
    if cfg!(target_os = "linux") {
        let _ = runner.run(
            "systemctl",
            &["--user", "disable", "--now", "devprune-clean.timer"],
        );
        let dir = linux_systemd_dir()?;
        let _ = fs::remove_file(dir.join("devprune-clean.timer"));
        let _ = fs::remove_file(dir.join("devprune-clean.service"));
        let _ = runner.run("systemctl", &["--user", "daemon-reload"]);
        Ok("Disabled and removed systemd user timer `devprune-clean.timer`".into())
    } else if cfg!(target_os = "macos") {
        let plist = macos_plist_path()?;
        let plist_str = plist.to_string_lossy().to_string();
        let _ = runner.run("launchctl", &["unload", &plist_str]);
        let _ = fs::remove_file(&plist);
        Ok("Unloaded and removed launchd agent `com.devprune.clean`".into())
    } else if cfg!(target_os = "windows") {
        let (ok, _, stderr) =
            runner.run("schtasks", &["/Delete", "/TN", "devprune-clean", "/F"])?;
        if !ok {
            return Err(DevpruneError::Scheduler(format!(
                "schtasks /Delete failed: {}",
                stderr.trim()
            )));
        }
        Ok("Deleted Windows scheduled task `devprune-clean`".into())
    } else {
        Err(DevpruneError::Scheduler("Unsupported OS".into()))
    }
}

pub fn schedule_status() -> Result<ScheduleStatus> {
    let runner = SystemCommandRunner;
    if cfg!(target_os = "linux") {
        let timer_path = linux_systemd_dir()?.join("devprune-clean.timer");
        let installed = timer_path.exists();
        let active = if installed {
            runner
                .run("systemctl", &["--user", "is-active", "devprune-clean.timer"])
                .map(|(ok, _, _)| ok)
                .unwrap_or(false)
        } else {
            false
        };
        Ok(ScheduleStatus {
            backend: "systemd --user",
            installed,
            active,
            detail: timer_path.display().to_string(),
        })
    } else if cfg!(target_os = "macos") {
        let plist = macos_plist_path()?;
        let installed = plist.exists();
        let active = if installed {
            runner
                .run("launchctl", &["list", "com.devprune.clean"])
                .map(|(ok, _, _)| ok)
                .unwrap_or(false)
        } else {
            false
        };
        Ok(ScheduleStatus {
            backend: "launchd",
            installed,
            active,
            detail: plist.display().to_string(),
        })
    } else if cfg!(target_os = "windows") {
        let (ok, stdout, _) = runner
            .run("schtasks", &["/Query", "/TN", "devprune-clean"])
            .unwrap_or((false, String::new(), String::new()));
        Ok(ScheduleStatus {
            backend: "Windows Task Scheduler",
            installed: ok,
            active: ok,
            detail: if ok {
                stdout.lines().next().unwrap_or("devprune-clean").to_string()
            } else {
                "Not installed".into()
            },
        })
    } else {
        Err(DevpruneError::Scheduler("Unsupported OS".into()))
    }
}

fn linux_systemd_dir() -> Result<PathBuf> {
    let base = BaseDirs::new()
        .ok_or_else(|| DevpruneError::Scheduler("Cannot resolve home directory".into()))?;
    Ok(base.config_dir().join("systemd/user"))
}

fn macos_plist_path() -> Result<PathBuf> {
    let base = BaseDirs::new()
        .ok_or_else(|| DevpruneError::Scheduler("Cannot resolve home directory".into()))?;
    Ok(base.home_dir().join("Library/LaunchAgents/com.devprune.clean.plist"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_systemd_and_launchd_and_schtasks() {
        let exe = Path::new("/usr/local/bin/devprune");
        let svc = render_systemd_service(exe, PresetKind::Balanced);
        assert!(svc.contains("clean --preset balanced --yes"));

        let tmr = render_systemd_timer(ScheduleFrequency::Weekly);
        assert!(tmr.contains("OnCalendar=weekly"));

        let plist = render_launchd_plist(exe, PresetKind::Conservative, ScheduleFrequency::Daily);
        assert!(plist.contains("<string>com.devprune.clean</string>"));
        assert!(plist.contains("<integer>86400</integer>"));

        let args = windows_schtasks_create_args(exe, PresetKind::Aggressive, ScheduleFrequency::Monthly);
        assert!(args.contains(&"MONTHLY".to_string()));
        assert!(args.iter().any(|a| a.contains("--preset aggressive --yes")));
    }
}
