//! Agent CLI launcher & guided setup for Turf.
//!
//! Developer decision: Turf currently supports **Antigravity (`agy`)** as its
//! sole integrated AI coding CLI. Additional CLIs can be added later to
//! `AgentCli`.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Supported AI coding CLIs inside Turf.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentCli {
    Antigravity,
}

impl AgentCli {
    pub const ALL: &'static [AgentCli] = &[AgentCli::Antigravity];

    pub fn display_name(self) -> &'static str {
        match self {
            AgentCli::Antigravity => "Antigravity (agy)",
        }
    }

    pub fn bin_name(self) -> &'static str {
        match self {
            AgentCli::Antigravity => "agy",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            AgentCli::Antigravity => "Official Google Antigravity CLI",
        }
    }
}

/// Resolution result for locating and **verifying** the `agy` binary locally.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgyLookup {
    /// Verified working executable found on `PATH` (with optional version string).
    OnPath {
        path: PathBuf,
        version: Option<String>,
    },
    /// Verified working executable found at a known default install location, off `PATH`.
    OffPath {
        path: PathBuf,
        version: Option<String>,
    },
    /// A candidate file was found, but running `<path> --version` failed.
    Broken { path: PathBuf, reason: String },
    /// No working `agy` binary found anywhere.
    NotFound,
}

impl AgyLookup {
    pub fn is_installed(&self) -> bool {
        matches!(self, AgyLookup::OnPath { .. } | AgyLookup::OffPath { .. })
    }

    pub fn path(&self) -> Option<&Path> {
        match self {
            AgyLookup::OnPath { path, .. }
            | AgyLookup::OffPath { path, .. }
            | AgyLookup::Broken { path, .. } => Some(path.as_path()),
            AgyLookup::NotFound => None,
        }
    }

    pub fn version(&self) -> Option<&str> {
        match self {
            AgyLookup::OnPath { version, .. } | AgyLookup::OffPath { version, .. } => {
                version.as_deref()
            }
            AgyLookup::Broken { .. } | AgyLookup::NotFound => None,
        }
    }
}

/// Current step of the on-screen Agent CLI launcher.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AgentLauncherStep {
    /// Primary selector listing supported CLIs (currently only `Antigravity (agy)`).
    #[default]
    SelectCli,
    /// Guided in-Turf install screen shown when `agy` is missing or broken.
    AgyNotFound,
}

/// State of the on-screen Agent CLI launcher.
#[derive(Debug, Clone, Default)]
pub struct AgentLauncherState {
    pub active: bool,
    pub step: AgentLauncherStep,
    pub selected: usize,
    pub last_lookup: Option<AgyLookup>,
    pub status_message: Option<String>,
}

impl AgentLauncherState {
    pub fn open(&mut self) {
        self.active = true;
        self.step = AgentLauncherStep::SelectCli;
        self.selected = 0;
        self.status_message = None;
        self.last_lookup = Some(detect_agy());
    }

    pub fn close(&mut self) {
        self.active = false;
        self.step = AgentLauncherStep::SelectCli;
        self.status_message = None;
    }

    pub fn recheck(&mut self) -> AgyLookup {
        let lookup = detect_agy();
        self.last_lookup = Some(lookup.clone());
        match &lookup {
            AgyLookup::OnPath { .. } | AgyLookup::OffPath { .. } => {
                self.step = AgentLauncherStep::SelectCli;
                self.status_message = None;
            }
            AgyLookup::Broken { reason, .. } => {
                self.status_message = Some(format!("Found agy failed to run: {reason}"));
            }
            AgyLookup::NotFound => {
                self.status_message = Some("Still not found. Run install below.".to_string());
            }
        }
        lookup
    }
}

/// Whether the initial selector should open automatically on interactive startup.
pub fn should_auto_open_launcher() -> bool {
    match std::env::var("TURF_SKIP_AGENT_PICKER") {
        Ok(val) => !matches!(val.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"),
        Err(_) => true,
    }
}

/// Detect and **verify** `agy` via `TURF_AGY_BIN`, `PATH`, or common default install paths.
/// Always runs `<candidate> --version` so broken shims/wrappers are never reported as installed.
pub fn detect_agy() -> AgyLookup {
    if let Ok(override_bin) = std::env::var("TURF_AGY_BIN") {
        let trimmed = override_bin.trim();
        if !trimmed.is_empty() {
            let p = PathBuf::from(trimmed);
            if is_runnable_file(&p) {
                return match verify_agy_executable(&p) {
                    Ok(version) => AgyLookup::OnPath { path: p, version },
                    Err(reason) => AgyLookup::Broken { path: p, reason },
                };
            }
            return AgyLookup::NotFound;
        }
    }

    let mut first_broken: Option<(PathBuf, String)> = None;

    // 1. Check PATH candidates, preferring native executables (.exe) over script shims.
    for candidate in find_candidates_on_path("agy") {
        match verify_agy_executable(&candidate) {
            Ok(version) => {
                return AgyLookup::OnPath {
                    path: candidate,
                    version,
                };
            }
            Err(reason) => {
                if first_broken.is_none() {
                    first_broken = Some((candidate, reason));
                }
            }
        }
    }

    // 2. Check known default install locations (including %LOCALAPPDATA%\agy\bin\agy.exe).
    for candidate in fallback_agy_paths() {
        if !is_runnable_file(&candidate) {
            continue;
        }
        match verify_agy_executable(&candidate) {
            Ok(version) => {
                return AgyLookup::OffPath {
                    path: candidate,
                    version,
                };
            }
            Err(reason) => {
                if first_broken.is_none() {
                    first_broken = Some((candidate, reason));
                }
            }
        }
    }

    if let Some((path, reason)) = first_broken {
        AgyLookup::Broken { path, reason }
    } else {
        AgyLookup::NotFound
    }
}

/// Official install command displayed to the user inside the selector screen.
pub fn agy_install_command_display() -> &'static str {
    if cfg!(target_os = "windows") {
        "irm https://antigravity.google/cli/install.ps1 | iex"
    } else {
        "curl -fsSL https://antigravity.google/cli/install.sh | bash"
    }
}

/// Shell command executed directly in the active Turf PTY pane to install `agy`,
/// refresh `PATH`, and launch the real `agy` binary directly (bypassing broken shell functions).
pub fn agy_install_and_launch_command() -> &'static str {
    if cfg!(target_os = "windows") {
        "irm https://antigravity.google/cli/install.ps1 | iex; if ($?) { $env:Path = [Environment]::GetEnvironmentVariable('Path','Machine') + ';' + [Environment]::GetEnvironmentVariable('Path','User'); if (Test-Path \"$env:LOCALAPPDATA\\agy\\bin\\agy.exe\") { & \"$env:LOCALAPPDATA\\agy\\bin\\agy.exe\" } else { agy } }"
    } else {
        "curl -fsSL https://antigravity.google/cli/install.sh | bash && export PATH=\"$HOME/.local/bin:$PATH\" && agy"
    }
}

/// Build the shell command to launch `agy` using the **verified full executable path**.
/// Launching by full path prevents broken shell functions/aliases (e.g. stale PowerShell
/// `function agy` wrappers) from hijacking the launch.
pub fn agy_launch_command(lookup: &AgyLookup) -> String {
    match lookup {
        AgyLookup::OnPath { path, .. } | AgyLookup::OffPath { path, .. } => {
            quote_executable_path(path)
        }
        AgyLookup::Broken { .. } | AgyLookup::NotFound => {
            agy_install_and_launch_command().to_string()
        }
    }
}

fn quote_executable_path(path: &Path) -> String {
    let raw = path.to_string_lossy();
    if cfg!(target_os = "windows") {
        format!("& \"{}\"", raw.replace('"', "`\""))
    } else {
        format!("\"{}\"", raw.replace('"', "\\\""))
    }
}

fn verify_agy_executable(path: &Path) -> Result<Option<String>, String> {
    let mut cmd = if cfg!(target_os = "windows") {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if ext == "ps1" {
            let mut c = Command::new("powershell");
            c.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"]);
            c.arg(path);
            c
        } else if ext == "bat" || ext == "cmd" {
            let mut c = Command::new("cmd");
            c.args(["/C"]);
            c.arg(path);
            c
        } else {
            Command::new(path)
        }
    } else {
        Command::new(path)
    };

    cmd.arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let output = cmd.output().map_err(|e| e.to_string())?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let detail = if stderr.is_empty() {
            format!("exit code {:?}", output.status.code())
        } else {
            stderr.lines().next().unwrap_or("failed").to_string()
        };
        return Err(detail);
    }

    let ver = String::from_utf8_lossy(&output.stdout)
        .lines()
        .next()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    Ok(ver)
}

fn find_candidates_on_path(bin: &str) -> Vec<PathBuf> {
    let Some(path_var) = std::env::var_os("PATH") else {
        return Vec::new();
    };

    // On Windows, prefer real `.exe` binaries before `.cmd`/`.bat`/`.ps1` wrappers.
    let names: Vec<String> = if cfg!(target_os = "windows") {
        vec![
            format!("{bin}.exe"),
            format!("{bin}.com"),
            format!("{bin}.cmd"),
            format!("{bin}.bat"),
            format!("{bin}.ps1"),
        ]
    } else {
        vec![bin.to_string()]
    };

    let mut found = Vec::new();
    for name in &names {
        for dir in std::env::split_paths(&path_var) {
            if dir.as_os_str().is_empty() {
                continue;
            }
            let candidate = dir.join(name);
            if is_runnable_file(&candidate) && !found.contains(&candidate) {
                found.push(candidate);
            }
        }
    }
    found
}

fn fallback_agy_paths() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if cfg!(target_os = "windows") {
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            let local = PathBuf::from(local);
            paths.push(local.join("agy").join("bin").join("agy.exe"));
            paths.push(local.join("Programs").join("antigravity").join("agy.exe"));
            paths.push(local.join("antigravity-cli").join("agy.exe"));
        }
        if let Some(home) = std::env::var_os("USERPROFILE") {
            let home = PathBuf::from(home);
            paths.push(home.join(".local").join("bin").join("agy.exe"));
            paths.push(
                home.join(".gemini")
                    .join("antigravity-cli")
                    .join("bin")
                    .join("agy.exe"),
            );
        }
        if let Some(appdata) = std::env::var_os("APPDATA") {
            paths.push(PathBuf::from(appdata).join("npm").join("agy.cmd"));
        }
    } else {
        if let Some(home) = std::env::var_os("HOME") {
            let home = PathBuf::from(home);
            paths.push(home.join(".local").join("bin").join("agy"));
            paths.push(home.join(".antigravity").join("bin").join("agy"));
            paths.push(
                home.join(".gemini")
                    .join("antigravity-cli")
                    .join("bin")
                    .join("agy"),
            );
        }
        paths.push(PathBuf::from("/usr/local/bin/agy"));
        paths.push(PathBuf::from("/opt/homebrew/bin/agy"));
    }
    paths
}

fn is_runnable_file(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o111 == 0 {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_antigravity_cli_is_registered() {
        assert_eq!(AgentCli::ALL.len(), 1);
        assert_eq!(AgentCli::ALL[0], AgentCli::Antigravity);
        assert_eq!(AgentCli::Antigravity.bin_name(), "agy");
    }

    #[test]
    fn launch_command_always_uses_verified_full_path() {
        let on_path = AgyLookup::OnPath {
            path: PathBuf::from(r"C:\Users\dev\AppData\Local\agy\bin\agy.exe"),
            version: Some("1.2.6".to_string()),
        };
        let cmd = agy_launch_command(&on_path);
        assert!(cmd.contains("agy.exe"));
        assert!(cmd.starts_with(if cfg!(target_os = "windows") { "& \"" } else { "\"" }));
    }

    #[test]
    fn launch_command_falls_back_to_install_when_broken_or_missing() {
        let broken = AgyLookup::Broken {
            path: PathBuf::from("agy.bat"),
            reason: "exit code Some(2)".to_string(),
        };
        assert!(agy_launch_command(&broken).contains("antigravity.google/cli/install."));
        assert!(agy_launch_command(&AgyLookup::NotFound).contains("antigravity.google/cli/install."));
    }

    #[test]
    fn install_command_is_non_empty_and_targets_official_installer() {
        let display = agy_install_command_display();
        let full = agy_install_and_launch_command();
        assert!(display.contains("antigravity.google/cli/install."));
        assert!(full.contains("antigravity.google/cli/install."));
        assert!(full.contains("agy"));
    }
}
