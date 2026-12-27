use crate::client::TunnelClient;
use crate::crypto;
use crate::error::NetError;
use crate::server::TunnelServer;
use crate::sync::{self, FolderStatus, WorkspaceMetadata};
use ratatui::backend::CrosstermBackend;
use ratatui::Terminal;
use std::env;
use std::io::{self, BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use turf_core::{intent_board::IntentBoard, lock_manager::LockManager};
use turf_tui::{PeerInfo, TerminalCockpit};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Build the ASCII splash banner string for Turf.
pub fn format_splash() -> String {
    "\x1b[1;38;2;137;180;250m
  ╔═════════════════════════════════════════╗
  ║   ████████╗██╗   ██╗██████╗ ███████╗    ║
  ║   ╚══██╔══╝██║   ██║██╔══██╗██╔════╝    ║
  ║      ██║   ██║   ██║██████╔╝█████╗      ║
  ║      ██║   ██║   ██║██╔══██╗██╔══╝      ║
  ║      ██║   ╚██████╔╝██║  ██║██║         ║
  ║      ╚═╝    ╚═════╝ ╚═╝  ╚═╝╚═╝         ║
  ╚═════════════════════════════════════════╝
\x1b[0m"
        .to_string()
}

/// Banner and splash printing for Turf.
pub fn print_splash() {
    println!("{}", format_splash());
}

/// Print CLI help information.
pub fn print_help() {
    println!(
        "\x1b[1;38;2;137;180;250mTURF\x1b[0m — \x1b[38;2;205;214;244mMultiplayer AI coding workspace & terminal multiplexer\x1b[0m

\x1b[38;2;108;112;134mUSAGE:\x1b[0m
  \x1b[38;2;137;220;235mturf\x1b[0m                                    Open interactive launcher menu (Create, Join, or Attach)
  \x1b[38;2;137;220;235mturf host [dir] [--port N] [--open]\x1b[0m     Host a shared Turf session in the given directory (default: .)
  \x1b[38;2;137;220;235mturf join <id> [host-or-url]\x1b[0m            Join an active Turf session (e.g. turf join TURF-AB3K 192.168.1.5)
  \x1b[38;2;137;220;235mturf list\x1b[0m                               List active daemon sessions
  \x1b[38;2;137;220;235mturf attach [name]\x1b[0m                      Attach interactive TUI client to a named session (default: default)
  \x1b[38;2;137;220;235mturf session list|new|attach|kill\x1b[0m       Manage named background sessions
  \x1b[38;2;137;220;235mturf pane read|send-keys|split\x1b[0m          Programmatically inspect or control panes
  \x1b[38;2;137;220;235mturf daemon start|stop|status\x1b[0m           Manage the persistent background daemon
  \x1b[38;2;137;220;235mturf --help, -h\x1b[0m                         Show this help information
  \x1b[38;2;137;220;235mturf --version, -v\x1b[0m                      Show version

\x1b[38;2;108;112;134mCOCKPIT SHORTCUTS:\x1b[0m
  Alt+T / Alt+W      New tab / Close tab
  Alt+1..9           Switch tab
  Alt+V / Alt+H      Vertical / Horizontal split (or Alt+S)
  F3 / Alt+O         Next split pane (Alt+X closes pane)
  Alt+B              Toggle Intent Board sidebar
  F2 / Alt+P         Toggle command prompt focus (or Alt+Enter)
  Alt+Up / Alt+Down  Scroll terminal history
  F1 / Alt+?         Show shortcuts & slash commands
  F4 / Alt+D         Detach (keep running) / Ctrl+Q quits
"
    );
}

/// Helper to open the system file manager directly on the target folder.
/// Supports Windows, WSL, macOS, and Linux, gracefully ignoring errors if headless.
pub fn open_file_manager(target_dir: &Path) {
    if env::args().any(|a| a == "--no-cockpit") {
        return;
    }

    let is_wsl = std::env::var_os("WSL_DISTRO_NAME").is_some()
        || Path::new("/proc/sys/fs/binfmt_misc/WSLInterop").exists();

    if cfg!(target_os = "windows") {
        let _ = std::process::Command::new("explorer.exe")
            .arg(target_dir)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
    } else if is_wsl {
        let win_path = std::process::Command::new("wslpath")
            .arg("-w")
            .arg(target_dir)
            .output()
            .ok()
            .and_then(|out| {
                if out.status.success() {
                    String::from_utf8(out.stdout)
                        .ok()
                        .map(|s| s.trim().to_string())
                } else {
                    None
                }
            });
        let target = win_path.unwrap_or_else(|| target_dir.to_string_lossy().to_string());
        let _ = std::process::Command::new("explorer.exe")
            .arg(target)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
    } else if cfg!(target_os = "macos") {
        let _ = std::process::Command::new("open")
            .arg(target_dir)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
    } else {
        // Native Linux
        let _ = std::process::Command::new("xdg-open")
            .arg(target_dir)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
    }
}

/// Translate a Windows drive path (e.g. `C:\Users\name\repo`) to a WSL `/mnt/<drive>/...` path when running on Linux.
fn translate_windows_path_for_unix(input: &str) -> Option<PathBuf> {
    if cfg!(target_os = "windows") {
        return None;
    }
    let bytes = input.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        if bytes.len() > 2 && bytes[2] != b'\\' && bytes[2] != b'/' {
            return None;
        }
        if let Ok(out) = std::process::Command::new("wslpath")
            .arg("-u")
            .arg(input)
            .output()
        {
            if out.status.success() {
                let converted = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if !converted.is_empty() {
                    return Some(PathBuf::from(converted));
                }
            }
        }
        let drive = (bytes[0] as char).to_ascii_lowercase();
        let rest = input[2..].trim_start_matches(['\\', '/']).replace('\\', "/");
        if rest.is_empty() {
            return Some(PathBuf::from(format!("/mnt/{}", drive)));
        }
        return Some(PathBuf::from(format!("/mnt/{}/{}", drive, rest)));
    }
    None
}

/// Normalize workspace folder path (handles quotes, `~`, and Windows paths pasted into WSL).
pub fn normalize_workspace_path(input: &str) -> PathBuf {
    let trimmed = input.trim().trim_matches('"').trim_matches('\'').trim();
    if trimmed.is_empty() || trimmed == "." {
        return env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    }

    if let Some(wsl_path) = translate_windows_path_for_unix(trimmed) {
        return wsl_path;
    }

    if trimmed == "~" || trimmed.starts_with("~/") || trimmed.starts_with("~\\") {
        if let Ok(home) = env::var("HOME") {
            let suffix = trimmed[1..].trim_start_matches(['/', '\\']).replace('\\', "/");
            let base = PathBuf::from(home);
            return if suffix.is_empty() { base } else { base.join(suffix) };
        }
    }

    let path = PathBuf::from(trimmed);
    if path.is_absolute() {
        path
    } else {
        env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(path)
    }
}

/// Result of invoking the OS native folder picker dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FolderPickerOutcome {
    Selected(PathBuf),
    Cancelled,
    Unavailable,
}

/// Detect the host machine's active LAN IPv4 address without sending network traffic.
/// Falls back to `127.0.0.1` when offline or when no default route exists.
pub fn detect_local_lan_ip() -> String {
    if let Ok(sock) = std::net::UdpSocket::bind("0.0.0.0:0") {
        if sock.connect("8.8.8.8:80").is_ok() {
            if let Ok(addr) = sock.local_addr() {
                let ip = addr.ip();
                if !ip.is_unspecified() && !ip.is_loopback() {
                    return ip.to_string();
                }
            }
        }
    }
    "127.0.0.1".to_string()
}

/// Open the native OS folder picker dialog pre-seeded with `initial_dir`.
/// Returns `Unavailable` on headless terminals, CI, or when `TURF_NO_DIALOG=1`.
pub fn pick_folder_native(initial_dir: Option<&Path>) -> FolderPickerOutcome {
    if env::args().any(|a| a == "--no-cockpit")
        || !io::stdin().is_terminal()
        || !io::stdout().is_terminal()
    {
        return FolderPickerOutcome::Unavailable;
    }
    if let Ok(val) = env::var("TURF_NO_DIALOG") {
        if matches!(val.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes") {
            return FolderPickerOutcome::Unavailable;
        }
    }

    #[cfg(target_os = "windows")]
    {
        let start = initial_dir
            .filter(|p| p.is_dir())
            .map(|p| p.to_string_lossy().replace('\'', "''"))
            .unwrap_or_default();
        let script = format!(
            concat!(
                "Add-Type -AssemblyName System.Windows.Forms; ",
                "$owner = New-Object System.Windows.Forms.Form; ",
                "$owner.TopMost = $true; ",
                "$owner.StartPosition = 'CenterScreen'; ",
                "$owner.Width = 0; $owner.Height = 0; $owner.ShowInTaskbar = $false; ",
                "$dlg = New-Object System.Windows.Forms.FolderBrowserDialog; ",
                "$dlg.Description = 'Select the project folder to host with Turf'; ",
                "$dlg.ShowNewFolderButton = $true; ",
                "if ('{start}' -ne '' -and (Test-Path -LiteralPath '{start}')) {{ $dlg.SelectedPath = '{start}' }}; ",
                "$res = $dlg.ShowDialog($owner); ",
                "$owner.Dispose(); ",
                "if ($res -eq [System.Windows.Forms.DialogResult]::OK -and $dlg.SelectedPath) {{ ",
                "[Console]::Out.Write($dlg.SelectedPath) ",
                "}}"
            ),
            start = start
        );
        let output = std::process::Command::new("powershell")
            .args(["-NoProfile", "-STA", "-Command", &script])
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output();
        match output {
            Ok(out) if out.status.success() => {
                let selected = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if selected.is_empty() {
                    FolderPickerOutcome::Cancelled
                } else {
                    FolderPickerOutcome::Selected(PathBuf::from(selected))
                }
            }
            _ => FolderPickerOutcome::Unavailable,
        }
    }

    #[cfg(target_os = "macos")]
    {
        let script = match initial_dir.filter(|p| p.is_dir()) {
            Some(dir) => {
                let escaped = dir.to_string_lossy().replace('"', "\\\"");
                format!(
                    "POSIX path of (choose folder with prompt \"Select the project folder to host with Turf\" default location POSIX file \"{escaped}\")"
                )
            }
            None => {
                "POSIX path of (choose folder with prompt \"Select the project folder to host with Turf\")"
                    .to_string()
            }
        };
        let output = std::process::Command::new("osascript")
            .args(["-e", &script])
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output();
        match output {
            Ok(out) if out.status.success() => {
                let selected = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if selected.is_empty() {
                    FolderPickerOutcome::Cancelled
                } else {
                    FolderPickerOutcome::Selected(PathBuf::from(selected))
                }
            }
            Ok(_) => FolderPickerOutcome::Cancelled,
            Err(_) => FolderPickerOutcome::Unavailable,
        }
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let _ = initial_dir;
        if let Ok(out) = std::process::Command::new("zenity")
            .args([
                "--file-selection",
                "--directory",
                "--title=Select the project folder to host with Turf",
            ])
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
        {
            if out.status.success() {
                let selected = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if !selected.is_empty() {
                    return FolderPickerOutcome::Selected(PathBuf::from(selected));
                }
            }
            if out.status.code() == Some(1) {
                return FolderPickerOutcome::Cancelled;
            }
        }
        FolderPickerOutcome::Unavailable
    }
}

fn is_windows_reserved_device_name(segment: &str) -> bool {
    let base = segment
        .split('.')
        .next()
        .unwrap_or(segment)
        .trim()
        .to_ascii_uppercase();
    matches!(
        base.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

fn is_dangerous_system_directory(path: &Path) -> bool {
    // Reject filesystem / drive roots (e.g. `C:\`, `D:\`, `/`)
    if path.parent().is_none() {
        return true;
    }

    let raw = path.to_string_lossy();
    let lower = raw.to_ascii_lowercase().replace('\\', "/");
    let trimmed = lower.trim_end_matches('/');

    #[cfg(target_os = "windows")]
    {
        if let Some(rest) = trimmed.strip_prefix("//?/") {
            let rest = rest.trim_end_matches('/');
            if rest.len() == 2 && rest.as_bytes()[1] == b':' {
                return true;
            }
        }
        // Windows system folders across any drive letter
        if let Some((_, after_drive)) = trimmed.split_once(":/") {
            let after = after_drive.trim_end_matches('/');
            if after == "windows"
                || after.starts_with("windows/")
                || after == "program files"
                || after.starts_with("program files/")
                || after == "program files (x86)"
                || after.starts_with("program files (x86)/")
                || after == "system volume information"
                || after.starts_with("system volume information/")
                || after == "$recycle.bin"
                || after.starts_with("$recycle.bin/")
            {
                return true;
            }
        }
    }

    #[cfg(not(target_os = "windows"))]
    {
        if matches!(
            trimmed,
            "/etc" | "/proc" | "/sys" | "/dev" | "/bin" | "/sbin" | "/usr" | "/boot" | "/system"
        ) || trimmed.starts_with("/etc/")
            || trimmed.starts_with("/proc/")
            || trimmed.starts_with("/sys/")
            || trimmed.starts_with("/dev/")
        {
            return true;
        }
    }

    false
}

/// Validate that the user entered a real, safe, accessible local project directory path.
pub fn validate_host_directory(input: &str) -> Result<PathBuf, String> {
    if input.chars().any(|c| c == '\0' || (c.is_control() && c != '\r' && c != '\n')) {
        return Err("Invalid path: contains unsupported control characters.".to_string());
    }

    let trimmed = input.trim().trim_matches('"').trim_matches('\'').trim();
    if trimmed.is_empty() {
        return Err(
            "Invalid path: please select or enter a valid project folder path.".to_string(),
        );
    }

    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("ftp://")
        || lower.starts_with("file://")
        || lower.starts_with("ws://")
        || lower.starts_with("wss://")
        || lower.starts_with("ssh://")
        || lower.starts_with("git@")
    {
        return Err(
            "Invalid path: enter a local folder path on disk, not a URL.".to_string(),
        );
    }

    if lower.starts_with(r"\\.\") || lower.starts_with(r"\\?\pipe\") {
        return Err(
            "Invalid path: device and pipe paths cannot be hosted as a workspace.".to_string(),
        );
    }

    if trimmed.contains(['*', '?', '<', '>', '|']) && !trimmed.starts_with(r"\\?\") {
        return Err(
            "Invalid path: folder paths cannot contain wildcard or reserved characters (* ? < > |)."
                .to_string(),
        );
    }

    for seg in trimmed.split(['/', '\\']) {
        if !seg.is_empty() && is_windows_reserved_device_name(seg) {
            return Err(format!(
                "Invalid path: '{}' is a reserved Windows device name.",
                seg
            ));
        }
    }

    let resolved = normalize_workspace_path(trimmed);

    // Check symlink metadata first so broken symlinks get a clear message
    match std::fs::symlink_metadata(&resolved) {
        Ok(meta) if meta.file_type().is_symlink() && !resolved.exists() => {
            return Err(format!(
                "Invalid path: '{}' is a broken shortcut/symlink.",
                resolved.display()
            ));
        }
        Err(_) if !resolved.exists() => {
            return Err(format!(
                "Invalid path: '{}' does not exist.",
                resolved.display()
            ));
        }
        _ => {}
    }

    if !resolved.exists() {
        return Err(format!(
            "Invalid path: '{}' does not exist.",
            resolved.display()
        ));
    }
    if !resolved.is_dir() {
        return Err(format!(
            "Invalid path: '{}' is a file, not a folder. Select the folder containing your project.",
            resolved.display()
        ));
    }

    let canonical = strip_windows_verbatim_prefix(resolved.canonicalize().unwrap_or(resolved));
    if is_dangerous_system_directory(&canonical) {
        return Err(format!(
            "Invalid path: refusing to host system or drive-root directory '{}'. Pick a specific project folder.",
            canonical.display()
        ));
    }

    if let Err(err) = std::fs::read_dir(&canonical) {
        return Err(format!(
            "Invalid path: cannot read '{}' ({}).",
            canonical.display(),
            err
        ));
    }

    Ok(canonical)
}

fn strip_windows_verbatim_prefix(path: PathBuf) -> PathBuf {
    #[cfg(windows)]
    {
        let s = path.to_string_lossy();
        if let Some(stripped) = s.strip_prefix(r"\\?\") {
            return PathBuf::from(stripped);
        }
    }
    path
}

/// Normalize a host IP, `host:port`, or `ws://...` endpoint for `turf join`.
pub fn normalize_ws_url(input: &str) -> String {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return "ws://127.0.0.1:7873".to_string();
    }
    let with_scheme = if trimmed.starts_with("ws://") || trimmed.starts_with("wss://") {
        trimmed.to_string()
    } else {
        format!("ws://{trimmed}")
    };
    let after_scheme = with_scheme
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or(&with_scheme);
    let host_port = after_scheme.split('/').next().unwrap_or(after_scheme);
    if !host_port.contains(':') {
        if let Some((scheme, rest)) = with_scheme.split_once("://") {
            if let Some((host, path)) = rest.split_once('/') {
                return format!("{scheme}://{host}:7873/{path}");
            }
            return format!("{scheme}://{rest}:7873");
        }
    }
    with_scheme
}

/// Detect the current git branch for a workspace directory (including unborn branches).
fn detect_git_branch(target_dir: &Path) -> Option<String> {
    if let Ok(out) = std::process::Command::new("git")
        .arg("-C")
        .arg(target_dir)
        .args(["symbolic-ref", "--short", "HEAD"])
        .output()
    {
        if out.status.success() {
            let branch = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !branch.is_empty() {
                return Some(branch);
            }
        }
    }

    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(target_dir)
        .args(["rev-parse", "--abbrev-ref", "HEAD"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let branch = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if branch.is_empty() || branch == "HEAD" {
        None
    } else {
        Some(branch)
    }
}

/// Boot the interactive cockpit backed by the background daemon thin client,
/// falling back cleanly to in-process standalone mode if daemon is unavailable.
pub async fn run_interactive_choice(
    session_code: &str,
    role: &str,
    username: &str,
    rows: u16,
    cols: u16,
) -> TerminalCockpit {
    run_interactive_choice_with_cwd(session_code, role, username, rows, cols, None).await
}

/// Boot the interactive cockpit backed by the background daemon thin client
/// with an optional working directory for newly spawned panes.
pub async fn run_interactive_choice_with_cwd(
    session_code: &str,
    role: &str,
    username: &str,
    rows: u16,
    cols: u16,
    cwd: Option<&Path>,
) -> TerminalCockpit {
    match turf_daemon::ensure_daemon_running().await {
        Ok(sock_path) => {
            match turf_daemon::DaemonClient::connect(&sock_path).await {
                Ok(client) => {
                    match TerminalCockpit::new_daemon_with_cwd(
                        client,
                        session_code,
                        role,
                        username,
                        rows,
                        cols,
                        cwd,
                    )
                    .await
                    {
                        Ok(cockpit) => {
                            tracing::info!(
                                "Connected thin-client cockpit to daemon at {}",
                                sock_path.display()
                            );
                            return cockpit;
                        }
                        Err(e) => {
                            tracing::warn!(
                                "Failed to initialize daemon cockpit: {}; falling back to standalone",
                                e
                            );
                        }
                    }
                }
                Err(e) => {
                    tracing::warn!(
                        "Failed to connect to daemon at {}: {}; falling back to standalone",
                        sock_path.display(),
                        e
                    );
                }
            }
        }
        Err(e) => {
            tracing::warn!(
                "Daemon auto-start failed: {}; falling back to standalone",
                e
            );
        }
    }

    // Graceful fallback to standalone in-process mode
    TerminalCockpit::new_standalone(session_code, role, username, rows, cols)
        .unwrap_or_else(|_| {
            TerminalCockpit::new_headless(
                session_code,
                role,
                username,
                rows as usize,
                cols as usize,
            )
        })
}

/// Host a TurfCode session in the target directory.
pub async fn run_host(target_dir: &Path, port: u16) -> Result<(), NetError> {
    if !target_dir.exists() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!("Invalid path: '{}' does not exist.", target_dir.display()),
        )
        .into());
    }
    if !target_dir.is_dir() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!(
                "Invalid path: '{}' is not a directory.",
                target_dir.display()
            ),
        )
        .into());
    }

    let room_code = crypto::generate_room_code();
    let intent_board = Arc::new(IntentBoard::with_cwd(target_dir));
    let lock_manager = Arc::new(LockManager::with_cwd(target_dir));

    let bind_port = if port == 0 { 7873 } else { port };
    let mut server = TunnelServer::new(Some(room_code.clone()))
        .with_host("0.0.0.0")
        .with_port(bind_port)
        .with_intent_board(Arc::clone(&intent_board))
        .with_lock_manager(Arc::clone(&lock_manager))
        .with_workspace_dir(target_dir.to_path_buf());

    let local_addr = match server.start().await {
        Ok(addr) => addr,
        Err(_) if port == 0 => {
            // Fallback to dynamic port if default port 7873 is in use
            let mut fallback = TunnelServer::new(Some(room_code.clone()))
                .with_host("0.0.0.0")
                .with_port(0)
                .with_intent_board(Arc::clone(&intent_board))
                .with_lock_manager(Arc::clone(&lock_manager))
                .with_workspace_dir(target_dir.to_path_buf());
            let addr = fallback.start().await?;
            server = fallback;
            addr
        }
        Err(e) => return Err(e),
    };

    let username = env::var("USER")
        .or_else(|_| env::var("USERNAME"))
        .unwrap_or_else(|_| "Host".to_string());

    let is_terminal = io::stdout().is_terminal() && !env::args().any(|arg| arg == "--no-cockpit");

    if is_terminal {
        let stdout = io::stdout();
        let backend = CrosstermBackend::new(stdout);
        let mut terminal = Terminal::new(backend)?;
        let size = terminal.size()?;

        let mut cockpit = run_interactive_choice_with_cwd(
            &room_code,
            "HOST",
            &username,
            size.height,
            size.width,
            Some(target_dir),
        )
        .await;

        let space_name = target_dir
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("turf")
            .to_string();
        let lan_ip = detect_local_lan_ip();
        cockpit.sidebar_state.current_space = space_name;
        cockpit.sidebar_state.mode_label = format!("host · {}:{}", lan_ip, local_addr.port());
        if let Some(branch) = detect_git_branch(target_dir) {
            cockpit.sidebar_state.current_branch = branch;
        }
        cockpit.sidebar_state.peers = vec![PeerInfo {
            name: username.clone(),
            role: "HOST".to_string(),
            is_self: true,
            is_online: true,
        }];
        cockpit.sidebar_state.tasks = intent_board.get_tasks().await;
        cockpit.sidebar_state.locks = lock_manager.get_locks().await;

        let mut event_rx = server.subscribe();

        cockpit.run_event_loop_with(&mut terminal, |cp| {
            while let Ok(event) = event_rx.try_recv() {
                match event {
                    crate::server::ServerEvent::PeerConnected {
                        peer_id: _,
                        username: p_user,
                        role,
                    } => {
                        if let Some(p) =
                            cp.sidebar_state.peers.iter_mut().find(|p| p.name == p_user)
                        {
                            p.is_online = true;
                            p.role = role;
                        } else {
                            cp.sidebar_state.peers.push(PeerInfo {
                                name: p_user,
                                role,
                                is_self: false,
                                is_online: true,
                            });
                        }
                    }
                    crate::server::ServerEvent::PeerDisconnected {
                        peer_id: _,
                        username: p_user,
                    } => {
                        if let Some(p) =
                            cp.sidebar_state.peers.iter_mut().find(|p| p.name == p_user)
                        {
                            p.is_online = false;
                        }
                    }
                    crate::server::ServerEvent::TasksChanged(tasks) => {
                        cp.sidebar_state.tasks = tasks;
                    }
                    crate::server::ServerEvent::LocksChanged(locks) => {
                        cp.sidebar_state.locks = locks;
                    }
                    _ => {}
                }
            }
        })?;

        println!("\n  Shutting down Turf session...");
        server.stop().await;
        return Ok(());
    }

    // Headless / non-terminal waiting mode (for automated tests or headless environments)
    let lan_ip = detect_local_lan_ip();
    println!(
        "\n  \x1b[1;32m⚡ TURF CREATED: \x1b[1;33m{}\x1b[0m",
        room_code
    );
    println!(
        "  \x1b[2m📂 Hosting Folder: \x1b[36m{}\x1b[0m",
        target_dir.display()
    );
    println!(
        "  \x1b[2m🌐 Share (same Wi-Fi / hotspot): \x1b[36mturf join {} {}:{}\x1b[0m",
        room_code,
        lan_ip,
        local_addr.port()
    );
    println!("  \x1b[2m🔗 Keep both devices on the same Wi-Fi, LAN, or hotspot to connect.\x1b[0m\n");

    let mut event_rx = server.subscribe();
    tokio::spawn(async move {
        while let Ok(event) = event_rx.recv().await {
            match event {
                crate::server::ServerEvent::PeerConnected {
                    peer_id,
                    username,
                    role,
                } => {
                    println!(
                        "  \x1b[32m✔ Peer joined: \x1b[1m{} ({}) [{}]\x1b[0m",
                        username, role, peer_id
                    );
                }
                crate::server::ServerEvent::PeerDisconnected { peer_id, username } => {
                    println!(
                        "  \x1b[31m✖ Peer disconnected: \x1b[1m{} [{}]\x1b[0m",
                        username, peer_id
                    );
                }
                _ => {}
            }
        }
    });

    // Wait for Ctrl+C to terminate
    tokio::signal::ctrl_c().await.ok();
    println!("\n  Shutting down Turf session...");
    server.stop().await;
    Ok(())
}

/// Sync `dest_dir` to match the host using the Hybrid approach:
/// 1. Try `git clone` from remote if available (fast when online + public/authorized).
/// 2. Fall back to host-streamed `git bundle` if private/offline.
/// 3. Apply remaining uncommitted/missing files via manifest diff + batched file fetch.
pub async fn sync_workspace_from_host(
    client: &TunnelClient,
    host_meta: &WorkspaceMetadata,
    dest_dir: &Path,
) -> Result<(), NetError> {
    std::fs::create_dir_all(dest_dir)?;

    if host_meta.git_head.is_some() {
        let mut cloned = false;
        if let Some(remote) = host_meta.git_remote.as_deref() {
            println!("  \x1b[38;2;137;220;235m↻ Cloning from remote {}...\x1b[0m", remote);
            cloned = sync::clone_from_remote(
                remote,
                host_meta.git_branch.as_deref(),
                host_meta.git_head.as_deref(),
                dest_dir,
            );
            if !cloned {
                println!("  \x1b[38;2;249;226;175m↳ Remote unavailable or private; fetching bundle directly from host...\x1b[0m");
            }
        }
        if !cloned {
            if let Some(bundle_bytes) = client.request_repo_bundle().await? {
                sync::apply_git_bundle(
                    &bundle_bytes,
                    host_meta.git_branch.as_deref(),
                    host_meta.git_head.as_deref(),
                    dest_dir,
                )?;
            }
        }
    }

    let host_entries = client.request_repo_manifest().await?;
    let (_, local_entries) = sync::build_workspace_snapshot(dest_dir);
    let (to_fetch, to_delete) = sync::diff_manifests(&host_entries, &local_entries);

    if !to_delete.is_empty() {
        sync::delete_stale_files(dest_dir, &to_delete)?;
    }

    let total_fetch = to_fetch.len();
    for chunk in to_fetch.chunks(25) {
        let files = client.fetch_files(chunk.to_vec()).await?;
        sync::write_synced_files(dest_dir, &files)?;
    }

    println!(
        "  \x1b[38;2;166;227;161m✔ Synced '{}' ({} updated file(s))\x1b[0m",
        host_meta.repo_name, total_fetch
    );
    Ok(())
}

/// Join an active TurfCode session using a room code.
pub async fn run_join(room_code: &str, ws_url: &str) -> Result<(), NetError> {
    let raw_code = if room_code.trim().is_empty() {
        print!("  \x1b[32mSession ID (e.g. TURF-XXXX): \x1b[0m");
        io::stdout().flush().ok();
        let mut line = String::new();
        io::stdin().lock().read_line(&mut line).ok();
        line.trim().to_string()
    } else {
        room_code.trim().to_string()
    };

    let clean_code = crypto::normalize_room_code(&raw_code);
    if clean_code.is_empty() || clean_code == "TURF-" {
        return Err(NetError::OperationFailed(
            "Room code cannot be empty (expected format: TURF-XXXX).".to_string(),
        ));
    }
    let normalized_url = normalize_ws_url(ws_url);
    let username = env::var("USER")
        .or_else(|_| env::var("USERNAME"))
        .unwrap_or_else(|_| "Peer".into());

    let mut client = TunnelClient::new(&clean_code, &username).with_role("Peer");
    let mut event_rx = client.subscribe();

    let peer_id = client.connect(&normalized_url).await.map_err(|e| {
        NetError::OperationFailed(format!(
            "Failed to join '{}' at {}: {}",
            clean_code, normalized_url, e
        ))
    })?;

    let is_terminal = io::stdout().is_terminal() && !env::args().any(|arg| arg == "--no-cockpit");
    let initial_dir = strip_windows_verbatim_prefix(
        env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
    );
    let mut active_dir = initial_dir.clone();

    let host_workspace = client.host_workspace().await;
    if let Some(ref host_meta) = host_workspace {
        match sync::classify_join_folder(&initial_dir, host_meta) {
            FolderStatus::ExactMatch => {
                println!(
                    "  \x1b[38;2;166;227;161m✔ Workspace verified: matches host '{}' ({} files)\x1b[0m",
                    host_meta.repo_name, host_meta.file_count
                );
            }
            FolderStatus::Empty => {
                println!(
                    "  \x1b[38;2;137;180;250m📦 Empty folder — syncing '{}' from host...\x1b[0m",
                    host_meta.repo_name
                );
                sync_workspace_from_host(&client, host_meta, &initial_dir).await?;
            }
            FolderStatus::Conflict { local_file_count } => {
                println!(
                    "\n  \x1b[38;2;243;139;168m✖ Folder mismatch:\x1b[0m '{}' has {} file(s) that differ from host's '{}'.",
                    initial_dir.display(),
                    local_file_count,
                    host_meta.repo_name
                );
                if io::stdin().is_terminal() && !env::args().any(|a| a == "--no-cockpit") {
                    let candidate = initial_dir.join(&host_meta.repo_name);
                    let new_folder = if candidate.exists() {
                        initial_dir.join(format!("{}-{}", host_meta.repo_name, clean_code))
                    } else {
                        candidate
                    };
                    println!(
                        "  \x1b[38;2;249;226;175m[1]\x1b[0m Overwrite current folder with host files"
                    );
                    println!(
                        "  \x1b[38;2;166;227;161m[2]\x1b[0m Create a NEW folder ({})",
                        new_folder.display()
                    );
                    println!("  \x1b[38;2;108;112;134m[3] Cancel\x1b[0m\n");
                    print!("  \x1b[38;2;137;180;250mChoose option [1-3]: \x1b[0m");
                    io::stdout().flush().ok();

                    let mut ans = String::new();
                    io::stdin().lock().read_line(&mut ans).ok();
                    match ans.trim() {
                        "1" => {
                            sync::clear_directory_for_overwrite(&initial_dir)?;
                            sync_workspace_from_host(&client, host_meta, &initial_dir).await?;
                        }
                        "2" => {
                            sync_workspace_from_host(&client, host_meta, &new_folder).await?;
                            active_dir = new_folder;
                        }
                        _ => {
                            println!("  Cancelled.");
                            client.disconnect().await;
                            return Ok(());
                        }
                    }
                } else {
                    client.disconnect().await;
                    return Err(NetError::OperationFailed(format!(
                        "Folder '{}' does not match host workspace '{}'. Open an empty folder or matching repo.",
                        initial_dir.display(),
                        host_meta.repo_name
                    )));
                }
            }
        }
    }

    if is_terminal {
        let stdout = io::stdout();
        let backend = CrosstermBackend::new(stdout);
        let mut terminal = Terminal::new(backend)?;
        let size = terminal.size()?;

        let mut cockpit = run_interactive_choice_with_cwd(
            &clean_code,
            "PEER",
            &username,
            size.height,
            size.width,
            Some(&active_dir),
        )
        .await;

        cockpit.sidebar_state.current_space = host_workspace
            .as_ref()
            .map(|w| w.repo_name.clone())
            .unwrap_or_else(|| format!("turf-{clean_code}"));
        if let Some(branch) = host_workspace
            .as_ref()
            .and_then(|w| w.git_branch.clone())
            .or_else(|| detect_git_branch(&active_dir))
        {
            cockpit.sidebar_state.current_branch = branch;
        }
        cockpit.sidebar_state.mode_label = "peer · connected".to_string();
        cockpit.sidebar_state.tasks = client.tasks().await;
        cockpit.sidebar_state.locks = client.locks().await;

        let initial_peers = client.peers().await;
        cockpit.sidebar_state.peers = initial_peers
            .into_iter()
            .map(|p| PeerInfo {
                name: p.username.clone(),
                role: p.role,
                is_self: p.username == username,
                is_online: true,
            })
            .collect();
        if !cockpit.sidebar_state.peers.iter().any(|p| p.is_self) {
            cockpit.sidebar_state.peers.insert(
                0,
                PeerInfo {
                    name: username.clone(),
                    role: "PEER".to_string(),
                    is_self: true,
                    is_online: true,
                },
            );
        }

        cockpit.run_event_loop_with(&mut terminal, |cp| {
            while let Ok(event) = event_rx.try_recv() {
                match event {
                    crate::client::ClientEvent::TasksSync(tasks) => {
                        cp.sidebar_state.tasks = tasks;
                    }
                    crate::client::ClientEvent::LocksSync(locks) => {
                        cp.sidebar_state.locks = locks;
                    }
                    crate::client::ClientEvent::PeersSync(peers) => {
                        cp.sidebar_state.peers = peers
                            .into_iter()
                            .map(|p| PeerInfo {
                                name: p.username.clone(),
                                role: p.role,
                                is_self: p.username == username,
                                is_online: true,
                            })
                            .collect();
                    }
                    crate::client::ClientEvent::PeerJoined(p) => {
                        if let Some(peer) = cp
                            .sidebar_state
                            .peers
                            .iter_mut()
                            .find(|peer| peer.name == p.username)
                        {
                            peer.is_online = true;
                            peer.role = p.role;
                        } else {
                            cp.sidebar_state.peers.push(PeerInfo {
                                name: p.username.clone(),
                                role: p.role,
                                is_self: p.username == username,
                                is_online: true,
                            });
                        }
                    }
                    crate::client::ClientEvent::PeerLeft {
                        peer_id: _,
                        username: p_name,
                    } => {
                        if let Some(p) = cp
                            .sidebar_state
                            .peers
                            .iter_mut()
                            .find(|peer| peer.name == p_name)
                        {
                            p.is_online = false;
                        }
                    }
                    crate::client::ClientEvent::Disconnected => {
                        cp.should_exit = true;
                    }
                    _ => {}
                }
            }
        })?;

        println!("\n  Leaving Turf session...");
        client.disconnect().await;
        return Ok(());
    }

    // Headless / non-terminal waiting mode
    println!(
        "\n  \x1b[1;32m⚡ JOINING TURF: \x1b[1;33m{}\x1b[0m",
        clean_code
    );
    println!("  \x1b[2m🔗 Connecting to: \x1b[36m{}\x1b[0m...", ws_url);
    println!(
        "  \x1b[1;32m✔ CONNECTED SUCCESSFULLY!\x1b[0m Assigned Peer ID: \x1b[36m{}\x1b[0m\n",
        peer_id
    );

    let initial_tasks = client.tasks().await;
    println!("  📋 Replicated Tasks ({}):", initial_tasks.len());
    for t in &initial_tasks {
        println!("     - [{}] {} ({})", t.status, t.title, t.assignee);
    }

    let initial_peers = client.peers().await;
    println!("  👥 Connected Peers ({}):", initial_peers.len());
    for p in &initial_peers {
        println!("     - {} ({})", p.username, p.role);
    }
    println!("\n  \x1b[2mListening for live state updates (Ctrl+C to leave)...\x1b[0m");

    tokio::spawn(async move {
        while let Ok(event) = event_rx.recv().await {
            match event {
                crate::client::ClientEvent::TasksSync(tasks) => {
                    println!(
                        "  \x1b[32m[Sync]\x1b[0m Intent Board updated: {} tasks",
                        tasks.len()
                    );
                }
                crate::client::ClientEvent::LocksSync(locks) => {
                    println!(
                        "  \x1b[33m[Sync]\x1b[0m File locks updated: {} active locks",
                        locks.len()
                    );
                }
                crate::client::ClientEvent::PeerJoined(p) => {
                    println!(
                        "  \x1b[32m✔ New peer joined: {} ({})\x1b[0m",
                        p.username, p.role
                    );
                }
                crate::client::ClientEvent::PeerLeft { username, .. } => {
                    println!("  \x1b[31m✖ Peer left: {}\x1b[0m", username);
                }
                crate::client::ClientEvent::Disconnected => {
                    println!("  \x1b[31m✖ Disconnected from host.\x1b[0m");
                    break;
                }
                _ => {}
            }
        }
    });

    tokio::signal::ctrl_c().await.ok();
    println!("\n  Leaving Turf session...");
    client.disconnect().await;
    Ok(())
}

/// Attach directly to a running or new TurfCode daemon session.
pub async fn run_attach(session_code: &str) -> Result<(), NetError> {
    let trimmed = session_code.trim();
    let clean_code = if trimmed.is_empty() {
        "default".to_string()
    } else if trimmed.to_ascii_lowercase().starts_with("turf-") {
        crypto::normalize_room_code(trimmed)
    } else {
        trimmed.to_string()
    };
    let username = env::var("USER")
        .or_else(|_| env::var("USERNAME"))
        .unwrap_or_else(|_| "User".into());

    let is_terminal = io::stdout().is_terminal() && !env::args().any(|arg| arg == "--no-cockpit");
    if is_terminal {
        let stdout = io::stdout();
        let backend = CrosstermBackend::new(stdout);
        let mut terminal = Terminal::new(backend)?;
        let size = terminal.size()?;

        let mut cockpit = run_interactive_choice(
            &clean_code,
            "CLIENT",
            &username,
            size.height,
            size.width,
        )
        .await;

        cockpit.sidebar_state.current_space = format!("turf-{clean_code}");
        cockpit.sidebar_state.peers = vec![PeerInfo {
            name: username.clone(),
            role: "CLIENT".to_string(),
            is_self: true,
            is_online: true,
        }];

        cockpit.run_event_loop(&mut terminal)?;

        if cockpit.is_detached {
            println!(
                "\n  \x1b[1;32m✔ Detached cleanly from session {}.\x1b[0m Child processes continue in background.",
                clean_code
            );
            println!("  \x1b[2mTo re-attach, run: turf attach {}\x1b[0m\n", clean_code);
        } else {
            println!("\n  Exited Turf session {}.", clean_code);
        }
    } else {
        println!("Headless mode: session {} active in daemon.", clean_code);
    }

    Ok(())
}

/// Interactive launcher prompt conforming to [MD-041] and [MD-059].
pub async fn run_interactive_prompt() -> Result<(), NetError> {
    let stdin = io::stdin();

    loop {
        print!("\x1b[2J\x1b[1;1H");
        print_splash();

        println!(
            "  \x1b[38;2;249;226;175m● Local network:\x1b[0m \x1b[38;2;205;214;244mboth laptops must be on the same Wi-Fi, LAN, or hotspot\x1b[0m"
        );
        println!(
            "  \x1b[38;2;108;112;134m  (direct encrypted connection · Bluetooth & cloud relay not supported yet)\x1b[0m\n"
        );

        println!(
            "  \x1b[38;2;137;180;250m[1]\x1b[0m \x1b[1mCreate a Turf\x1b[0m   \x1b[38;2;108;112;134m(Pick a folder to host for your collaborator)\x1b[0m"
        );
        println!(
            "  \x1b[38;2;166;227;161m[2]\x1b[0m \x1b[1mJoin a Turf\x1b[0m     \x1b[38;2;108;112;134m(Enter host's room code & LAN IP)\x1b[0m"
        );
        println!(
            "  \x1b[38;2;137;220;235m[3]\x1b[0m \x1b[1mAttach Session\x1b[0m  \x1b[38;2;108;112;134m(Re-attach to background daemon session)\x1b[0m"
        );
        println!("  \x1b[38;2;108;112;134m[4] Exit\x1b[0m\n");

        let choice = loop {
            print!("  \x1b[38;2;137;180;250mSelect option [1-4]: \x1b[0m");
            io::stdout().flush().ok();

            let mut line = String::new();
            let read = stdin.lock().read_line(&mut line).unwrap_or(0);
            if read == 0 {
                println!("\n  Exiting.");
                return Ok(());
            }
            let c = line.trim().to_string();
            if matches!(c.as_str(), "1" | "2" | "3" | "4") {
                break c;
            }
            println!("  \x1b[38;2;243;139;168mPlease enter 1, 2, 3, or 4.\x1b[0m\n");
        };

        match choice.as_str() {
            "1" => {
                print!("\x1b[2J\x1b[1;1H");
                print_splash();
                println!("  \x1b[1mHost a Project Folder\x1b[0m");
                println!(
                    "  \x1b[2mOpening your file explorer — pick the folder to host and click OK.\x1b[0m\n"
                );
                io::stdout().flush().ok();

                let start_dir = env::current_dir().ok();
                let mut open_picker_now = true;
                let mut returned_to_menu = false;

                let target_dir = loop {
                    if open_picker_now {
                        open_picker_now = false;
                        match pick_folder_native(start_dir.as_deref()) {
                            FolderPickerOutcome::Selected(picked) => {
                                match validate_host_directory(&picked.to_string_lossy()) {
                                    Ok(valid_dir) => break valid_dir,
                                    Err(err_msg) => {
                                        println!("  \x1b[31m{err_msg}\x1b[0m\n");
                                    }
                                }
                            }
                            FolderPickerOutcome::Cancelled => {
                                println!(
                                    "  \x1b[38;2;249;226;175mFolder picker closed.\x1b[0m Press Enter to open it again, paste a path, or type 'back'."
                                );
                            }
                            FolderPickerOutcome::Unavailable => {
                                println!(
                                    "  \x1b[2mFile explorer dialog unavailable here — paste a local folder path, or type 'back'.\x1b[0m"
                                );
                            }
                        }
                    }

                    print!(
                        "  \x1b[32mFolder path [Enter = browse, 'back' = menu]: \x1b[0m"
                    );
                    io::stdout().flush().ok();
                    let mut dir_line = String::new();
                    let read_bytes = stdin.lock().read_line(&mut dir_line).unwrap_or(0);
                    if read_bytes == 0 {
                        println!("\n  Exiting.");
                        return Ok(());
                    }
                    let trimmed = dir_line.trim();
                    if trimmed.eq_ignore_ascii_case("back")
                        || trimmed.eq_ignore_ascii_case("b")
                        || trimmed.eq_ignore_ascii_case("q")
                    {
                        returned_to_menu = true;
                        break PathBuf::new();
                    }
                    if trimmed.is_empty() {
                        open_picker_now = true;
                        continue;
                    }
                    match validate_host_directory(&dir_line) {
                        Ok(valid_dir) => break valid_dir,
                        Err(err_msg) => {
                            println!("  \x1b[31m{err_msg}\x1b[0m\n");
                        }
                    }
                };

                if returned_to_menu {
                    continue;
                }
                if env::args().any(|a| a == "--open" || a == "--open-folder") {
                    open_file_manager(&target_dir);
                }
                run_host(&target_dir, 0).await?;
                return Ok(());
            }
            "2" => {
                print!("\x1b[2J\x1b[1;1H");
                print_splash();
                println!(
                    "  \x1b[1mJoin a Turf\x1b[0m\n  \x1b[2mMake sure you are on the same Wi-Fi, LAN, or hotspot as the host.\n  Type 'back' at any prompt to return to the menu.\x1b[0m\n"
                );
                let mut returned_to_menu = false;
                let room_code = loop {
                    print!("  \x1b[38;2;166;227;161mSession ID (e.g. TURF-XXXX): \x1b[0m");
                    io::stdout().flush().ok();
                    let mut code_line = String::new();
                    if stdin.lock().read_line(&mut code_line).unwrap_or(0) == 0 {
                        println!("\n  Exiting.");
                        return Ok(());
                    }
                    let trimmed = code_line.trim().to_string();
                    if trimmed.eq_ignore_ascii_case("back")
                        || trimmed.eq_ignore_ascii_case("b")
                        || trimmed.eq_ignore_ascii_case("q")
                    {
                        returned_to_menu = true;
                        break String::new();
                    }
                    if !trimmed.is_empty() {
                        break trimmed;
                    }
                    println!("  \x1b[38;2;243;139;168mPlease enter a valid room code.\x1b[0m\n");
                };
                if returned_to_menu {
                    continue;
                }

                print!(
                    "  \x1b[38;2;137;220;235mHost IP/address [Enter for ws://127.0.0.1:7873]: \x1b[0m"
                );
                io::stdout().flush().ok();
                let mut url_line = String::new();
                stdin.lock().read_line(&mut url_line).ok();
                if url_line.trim().eq_ignore_ascii_case("back") {
                    continue;
                }

                if let Err(err) = run_join(&room_code, &url_line).await {
                    eprintln!("\n  \x1b[38;2;243;139;168m✖ {err}\x1b[0m\n");
                    return Err(err);
                }
                return Ok(());
            }
            "3" => {
                print!("\x1b[2J\x1b[1;1H");
                print_splash();
                print!("  \x1b[32mSession ID [default: default]: \x1b[0m");
                io::stdout().flush().ok();
                let mut code_line = String::new();
                stdin.lock().read_line(&mut code_line).ok();
                let trimmed = code_line.trim();
                let session_code = if trimmed.is_empty() { "default" } else { trimmed };
                run_attach(session_code).await?;
                return Ok(());
            }
            _ => {
                println!("  Exiting.");
                return Ok(());
            }
        }
    }
}

/// Handle daemon subcommands (`turf daemon start`, `turf daemon stop`, `turf daemon status`, `turf daemon run`).
pub async fn handle_daemon_cli(subargs: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let subcmd = subargs.first().map(|s| s.as_str()).unwrap_or("status");
    match subcmd {
        "start" => {
            let foreground = subargs.iter().any(|a| a == "--foreground" || a == "-f");
            let socket_path = turf_daemon::default_socket_path();
            if foreground {
                println!(
                    "Starting Turf daemon in foreground on {}...",
                    socket_path.display()
                );
                let server = turf_daemon::TurfDaemonServer::new(socket_path);
                server.run().await?;
            } else if turf_daemon::probe_daemon(&socket_path).await {
                println!(
                    "\x1b[1;33mTurf daemon is already running\x1b[0m at {}",
                    socket_path.display()
                );
            } else {
                turf_daemon::ensure_daemon_running().await?;
                println!(
                    "\x1b[1;32m✔ Turf daemon started successfully\x1b[0m at {}",
                    socket_path.display()
                );
            }
        }
        "run" => {
            let mut socket_path = turf_daemon::default_socket_path();
            let mut i = 0;
            while i < subargs.len() {
                if subargs[i] == "--socket" && i + 1 < subargs.len() {
                    socket_path = PathBuf::from(&subargs[i + 1]);
                    i += 2;
                } else {
                    i += 1;
                }
            }
            let server = turf_daemon::TurfDaemonServer::new(socket_path);
            let server_handle = server.clone();
            tokio::spawn(async move {
                tokio::signal::ctrl_c().await.ok();
                server_handle.shutdown();
            });
            server.run().await?;
        }
        "stop" => {
            let socket_path = turf_daemon::default_socket_path();
            match turf_daemon::DaemonClient::connect(&socket_path).await {
                Ok(client) => {
                    client.shutdown().await?;
                    println!("\x1b[1;32m✔ Turf daemon stopped successfully.\x1b[0m");
                }
                Err(_) => {
                    println!(
                        "\x1b[1;33mTurf daemon is not running\x1b[0m (socket at {}).",
                        socket_path.display()
                    );
                }
            }
        }
        "status" => {
            let socket_path = turf_daemon::default_socket_path();
            match turf_daemon::DaemonClient::connect(&socket_path).await {
                Ok(client) => match client.status().await {
                    Ok(st) => {
                        println!("\x1b[1;32mTurf Daemon: RUNNING\x1b[0m");
                        println!("  PID:             {}", st.pid);
                        println!("  Uptime:          {}s", st.uptime_secs);
                        println!("  Active Sessions: {}", st.active_sessions);
                        println!("  Active Panes:    {}", st.active_panes);
                        println!("  Socket:          {}", st.socket_path);
                        println!("  Version:         v{}", st.version);
                    }
                    Err(e) => {
                        println!(
                            "\x1b[1;31mTurf Daemon: UNRESPONSIVE\x1b[0m (Error: {})",
                            e
                        );
                    }
                },
                Err(_) => {
                    println!(
                        "\x1b[1;33mTurf Daemon: STOPPED\x1b[0m (Socket not responding at {})",
                        socket_path.display()
                    );
                }
            }
        }
        other => {
            eprintln!(
                "\x1b[31mError:\x1b[0m Unknown daemon subcommand '{}'. Valid options: start, stop, status",
                other
            );
            std::process::exit(1);
        }
    }
    Ok(())
}

async fn attach_cockpit(session_name: &str) -> Result<(), Box<dyn std::error::Error>> {
    let is_terminal = io::stdout().is_terminal();
    if is_terminal {
        let username = env::var("USER")
            .or_else(|_| env::var("USERNAME"))
            .unwrap_or_else(|_| "user".to_string());
        let stdout = io::stdout();
        let backend = CrosstermBackend::new(stdout);
        let mut terminal = Terminal::new(backend)?;
        let size = terminal.size()?;

        let mut cockpit =
            TerminalCockpit::new_live(session_name, "HOST", &username, size.height, size.width)
                .unwrap_or_else(|_| {
                    TerminalCockpit::new_headless(
                        session_name,
                        "HOST",
                        &username,
                        size.height as usize,
                        size.width as usize,
                    )
                });

        cockpit.sidebar_state.current_space = format!("session-{}", session_name);
        cockpit.sidebar_state.peers = vec![PeerInfo {
            name: username,
            role: "HOST".to_string(),
            is_self: true,
            is_online: true,
        }];

        cockpit.run_event_loop(&mut terminal)?;
    } else {
        println!("\x1b[1;32m✔ Attached to session '{}'\x1b[0m", session_name);
    }
    Ok(())
}

/// Handle multi-session CLI commands (`turf session list`, `turf session new`, `turf session attach`, `turf session kill`).
pub async fn handle_session_cli(subargs: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let subcmd = subargs.first().map(|s| s.as_str()).unwrap_or("list");
    match subcmd {
        "list" => {
            let socket_path = turf_daemon::default_socket_path();
            if !turf_daemon::probe_daemon(&socket_path).await {
                println!(
                    "\x1b[1;33mTurf daemon is not running\x1b[0m (socket at {}).",
                    socket_path.display()
                );
                return Ok(());
            }
            let client = turf_daemon::DaemonClient::connect(&socket_path).await?;
            let sessions = client.list_sessions().await?;
            if sessions.is_empty() {
                println!("No active sessions found.");
            } else {
                println!("{:<16} {:<8} {:<10} CREATED", "SESSION", "PANES", "STATUS");
                for s in sessions {
                    let created_dt = chrono::DateTime::from_timestamp(s.created_at_unix as i64, 0)
                        .map(|dt| dt.format("%Y-%m-%d %H:%M:%S UTC").to_string())
                        .unwrap_or_else(|| s.created_at_unix.to_string());
                    let status_str = if s.pane_count > 0 { "active" } else { "idle" };
                    println!(
                        "{:<16} {:<8} {:<10} {} ({})",
                        s.name, s.pane_count, status_str, created_dt, s.created_at_unix
                    );
                }
            }
        }
        "new" => {
            let name = match subargs.get(1) {
                Some(n) if !n.trim().is_empty() => n.trim(),
                _ => {
                    eprintln!(
                        "\x1b[31mError:\x1b[0m Missing session name. Usage: turf session new <name>"
                    );
                    std::process::exit(1);
                }
            };
            let sock_path = turf_daemon::ensure_daemon_running().await?;
            let client = turf_daemon::DaemonClient::connect(&sock_path).await?;
            let info = client.create_session(name).await?;
            println!(
                "\x1b[1;32m✔ Created detached session '{}'\x1b[0m (panes: {})",
                info.name, info.pane_count
            );
        }
        "attach" => {
            let name = match subargs.get(1) {
                Some(n) if !n.trim().is_empty() => n.trim(),
                _ => {
                    eprintln!(
                        "\x1b[31mError:\x1b[0m Missing session name. Usage: turf attach <name>"
                    );
                    std::process::exit(1);
                }
            };
            let sock_path = turf_daemon::ensure_daemon_running().await?;
            let client = turf_daemon::DaemonClient::connect(&sock_path).await?;
            client.attach_session(name).await?;
            attach_cockpit(name).await?;
        }
        "kill" => {
            let name = match subargs.get(1) {
                Some(n) if !n.trim().is_empty() => n.trim(),
                _ => {
                    eprintln!(
                        "\x1b[31mError:\x1b[0m Missing session name. Usage: turf session kill <name>"
                    );
                    std::process::exit(1);
                }
            };
            let sock_path = turf_daemon::default_socket_path();
            if !turf_daemon::probe_daemon(&sock_path).await {
                eprintln!(
                    "\x1b[1;33mTurf daemon is not running\x1b[0m (socket at {}).",
                    sock_path.display()
                );
                std::process::exit(1);
            }
            let client = turf_daemon::DaemonClient::connect(&sock_path).await?;
            client.kill_session(name).await?;
            println!(
                "\x1b[1;32m✔ Terminated session '{}' and reaped child PTYs.\x1b[0m",
                name
            );
        }
        other => {
            eprintln!(
                "\x1b[31mError:\x1b[0m Unknown session subcommand '{}'. Valid options: list, new, attach, kill",
                other
            );
            std::process::exit(1);
        }
    }
    Ok(())
}

/// Convert `turf pane send-keys` argument tokens into a single string understood by `parse_keys`,
/// translating special key tokens like `Enter`, `Tab`, `C-c`, `Up`, etc. even when mixed with text.
fn encode_send_keys_args(args: &[String]) -> String {
    if args.len() == 1 {
        return args[0].clone();
    }

    let mut out = String::new();
    let mut prev_was_text = false;
    for token in args {
        let mapped_special: Option<&str> = match token.as_str() {
            "Enter" | "ENTER" | "Return" | "RETURN" => Some("\r"),
            "Space" | "SPACE" => Some(" "),
            "Tab" | "TAB" => Some("\t"),
            "Backspace" | "BACKSPACE" => Some("\x7f"),
            "Escape" | "Esc" | "ESC" => Some("\x1b"),
            "Up" | "UP" => Some("\x1b[A"),
            "Down" | "DOWN" => Some("\x1b[B"),
            "Right" | "RIGHT" => Some("\x1b[C"),
            "Left" | "LEFT" => Some("\x1b[D"),
            "C-c" | "Ctrl-C" | "ctrl-c" => Some("\x03"),
            "C-d" | "Ctrl-D" | "ctrl-d" => Some("\x04"),
            "C-z" | "Ctrl-Z" | "ctrl-z" => Some("\x1a"),
            _ => None,
        };

        if let Some(seq) = mapped_special {
            out.push_str(seq);
            prev_was_text = false;
        } else {
            if prev_was_text {
                out.push(' ');
            }
            out.push_str(token);
            prev_was_text = true;
        }
    }
    out
}

/// Handle programmatic pane automation CLI commands (`turf pane read`, `turf pane send-keys`, `turf pane split`).
pub async fn handle_pane_cli(subargs: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let subcmd = subargs.first().map(|s| s.as_str()).unwrap_or("read");
    let sock_path = turf_daemon::default_socket_path();
    if !turf_daemon::probe_daemon(&sock_path).await {
        eprintln!(
            "\x1b[1;33mTurf daemon is not running\x1b[0m (socket at {}). Start it with: turf daemon start",
            sock_path.display()
        );
        std::process::exit(1);
    }
    let client = turf_daemon::DaemonClient::connect(&sock_path).await?;

    match subcmd {
        "read" => {
            let pane_id_str = subargs
                .get(1)
                .ok_or("Missing pane ID. Usage: turf pane read <pane_id> [--lines N]")?;
            let pane_id: usize = pane_id_str.parse().map_err(|_| "Invalid pane ID")?;
            let mut lines = None;
            let mut i = 2;
            while i < subargs.len() {
                let arg = &subargs[i];
                if (arg == "--lines" || arg == "-n") && i + 1 < subargs.len() {
                    lines = subargs[i + 1].parse::<usize>().ok();
                    i += 2;
                } else if let Some(stripped) = arg.strip_prefix("--lines=") {
                    lines = stripped.parse::<usize>().ok();
                    i += 1;
                } else if let Some(stripped) = arg.strip_prefix("-n=") {
                    lines = stripped.parse::<usize>().ok();
                    i += 1;
                } else {
                    i += 1;
                }
            }
            let output_lines = client.read_pane_lines(pane_id, lines).await?;
            for line in output_lines {
                println!("{line}");
            }
        }
        "send-keys" => {
            let pane_id_str = subargs
                .get(1)
                .ok_or("Missing pane ID. Usage: turf pane send-keys <pane_id> <keys>")?;
            let pane_id: usize = pane_id_str.parse().map_err(|_| "Invalid pane ID")?;
            if subargs.len() < 3 {
                return Err("Missing keys. Usage: turf pane send-keys <pane_id> <keys>".into());
            }
            let keys = encode_send_keys_args(&subargs[2..]);
            client.send_pane_keys(pane_id, &keys).await?;
        }
        "split" => {
            let pane_id_str = subargs
                .get(1)
                .ok_or("Missing pane ID. Usage: turf pane split <pane_id> [--direction h|v]")?;
            let pane_id: usize = pane_id_str.parse().map_err(|_| "Invalid pane ID")?;
            let mut direction = "h".to_string();
            let mut i = 2;
            while i < subargs.len() {
                let arg = &subargs[i];
                if (arg == "--direction" || arg == "-d") && i + 1 < subargs.len() {
                    direction = subargs[i + 1].clone();
                    i += 2;
                } else if let Some(stripped) = arg.strip_prefix("--direction=") {
                    direction = stripped.to_string();
                    i += 1;
                } else if let Some(stripped) = arg.strip_prefix("-d=") {
                    direction = stripped.to_string();
                    i += 1;
                } else {
                    i += 1;
                }
            }
            let new_id = client.split_pane(pane_id, &direction).await?;
            println!(
                "\x1b[1;32m✔ Split pane {} ({}) -> spawned pane {}\x1b[0m",
                pane_id, direction, new_id
            );
        }
        other => {
            eprintln!(
                "\x1b[31mError:\x1b[0m Unknown pane subcommand '{}'. Valid options: read, send-keys, split",
                other
            );
            std::process::exit(1);
        }
    }
    Ok(())
}

/// Main CLI entry point.
pub async fn main_cli() -> Result<(), Box<dyn std::error::Error>> {
    let raw_args: Vec<String> = env::args().collect();
    let open_folder = raw_args
        .iter()
        .any(|a| a == "--open" || a == "--open-folder");
    let args: Vec<String> = raw_args
        .into_iter()
        .filter(|a| a != "--no-cockpit" && a != "--open" && a != "--open-folder")
        .collect();

    if args.len() <= 1 {
        // Always show the interactive launcher menu so bare `turf` behaves consistently.
        // Users who want to re-attach a background session choose [3] Attach Session
        // or run `turf attach [name]`.
        run_interactive_prompt().await?;
        return Ok(());
    }

    match args[1].as_str() {
        "--help" | "-h" => {
            print_splash();
            print_help();
        }
        "--version" | "-v" => {
            println!("turf v{}", VERSION);
        }
        "list" => {
            handle_session_cli(&["list".to_string()]).await?;
        }
        "attach" => {
            let session_code = args.get(2).map(|s| s.as_str()).unwrap_or("default");
            run_attach(session_code).await?;
        }
        "session" => {
            handle_session_cli(&args[2..]).await?;
        }
        "pane" => {
            handle_pane_cli(&args[2..]).await?;
        }
        "daemon" => {
            handle_daemon_cli(&args[2..]).await?;
        }
        "host" => {
            let mut raw_target = ".";
            let mut port: u16 = 0;
            let mut i = 2;
            while i < args.len() {
                if args[i] == "--port" && i + 1 < args.len() {
                    port = args[i + 1].parse().unwrap_or(0);
                    i += 2;
                } else if let Some(p) = args[i].strip_prefix("--port=") {
                    port = p.parse().unwrap_or(0);
                    i += 1;
                } else {
                    raw_target = &args[i];
                    i += 1;
                }
            }
            let target = match validate_host_directory(raw_target) {
                Ok(dir) => dir,
                Err(msg) => {
                    eprintln!("\x1b[31mError:\x1b[0m {msg}");
                    std::process::exit(1);
                }
            };
            if open_folder {
                open_file_manager(&target);
            }
            run_host(&target, port).await?;
        }
        "join" => {
            if args.len() < 3 {
                eprintln!(
                    "\x1b[31mError:\x1b[0m Missing room code. Usage: turf join <TURF-XXXX> [url]"
                );
                std::process::exit(1);
            }
            let room_code = &args[2];
            let url = if args.len() > 3 {
                &args[3]
            } else {
                "ws://127.0.0.1:7873"
            };
            run_join(room_code, url).await?;
        }
        other => {
            eprintln!(
                "\x1b[31mError:\x1b[0m Unknown command '{}'. See 'turf --help'.",
                other
            );
            std::process::exit(1);
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn test_print_splash_banner_correctness() {
        let splash = format_splash();
        let box_lines: Vec<&str> = splash.lines().filter(|l| l.contains('╔') || l.contains('║') || l.contains('╚')).collect();
        assert_eq!(box_lines.len(), 8);
        for line in box_lines {
            assert_eq!(
                line.chars().count(),
                45,
                "Banner line width must be exactly 45 chars: {}",
                line
            );
        }
        assert!(!splash.contains(VERSION));
        assert!(!splash.contains("ELECTRIC LIME"));
    }

    #[test]
    fn test_validate_host_directory_cases() {
        assert!(validate_host_directory("").is_err());
        assert!(validate_host_directory("   ").is_err());
        assert!(validate_host_directory("C:\\foo\0bar").is_err());
        assert!(validate_host_directory("https://github.com/org/repo").is_err());
        assert!(validate_host_directory("file:///C:/Users/dev").is_err());
        assert!(validate_host_directory("ws://127.0.0.1:7873").is_err());
        assert!(validate_host_directory(r"\\.\pipe\turf").is_err());
        assert!(validate_host_directory(r"C:\bad*path?").is_err());
        assert!(validate_host_directory(r"C:\Projects\CON").is_err());
        assert!(validate_host_directory(r"C:\Projects\NUL.txt").is_err());

        #[cfg(target_os = "windows")]
        {
            assert!(validate_host_directory(r"C:\").is_err());
            assert!(validate_host_directory(r"C:\Windows").is_err());
            assert!(validate_host_directory(r"C:\Windows\System32").is_err());
        }
        #[cfg(not(target_os = "windows"))]
        {
            assert!(validate_host_directory("/").is_err());
            assert!(validate_host_directory("/etc").is_err());
        }

        let temp = tempdir().unwrap();
        let ok = validate_host_directory(temp.path().to_str().unwrap());
        assert!(ok.is_ok());

        // Quoted path with surrounding whitespace should still resolve cleanly
        let quoted = format!("  \"{}\"  ", temp.path().display());
        assert!(validate_host_directory(&quoted).is_ok());

        let file_path = temp.path().join("file.txt");
        std::fs::write(&file_path, "hi").unwrap();
        assert!(validate_host_directory(file_path.to_str().unwrap()).is_err());
        assert!(validate_host_directory(temp.path().join("missing").to_str().unwrap()).is_err());
    }

    #[test]
    fn test_detect_local_lan_ip_is_valid_ip() {
        let ip = detect_local_lan_ip();
        assert!(ip.parse::<std::net::IpAddr>().is_ok());
    }

    #[cfg(not(target_os = "windows"))]
    #[test]
    fn test_translate_windows_path_for_unix() {
        assert_eq!(
            translate_windows_path_for_unix(r"C:\Users\yugsr\Waitlist"),
            Some(PathBuf::from("/mnt/c/Users/yugsr/Waitlist"))
        );
        assert_eq!(translate_windows_path_for_unix("/tmp/test"), None);
    }

    #[test]
    fn test_normalize_workspace_path() {
        let current = env::current_dir().unwrap();
        assert_eq!(normalize_workspace_path(""), current);
        assert_eq!(normalize_workspace_path("."), current);
        assert_eq!(normalize_workspace_path("\"\""), current);
    }

    #[test]
    fn test_open_file_manager_graceful() {
        let temp = tempdir().unwrap();
        open_file_manager(temp.path());
    }

    #[tokio::test]
    async fn test_daemon_cli_status_when_stopped() {
        let res = handle_daemon_cli(&["status".to_string()]).await;
        assert!(res.is_ok());
    }

    #[tokio::test]
    async fn test_daemon_cli_stop_when_stopped() {
        let res = handle_daemon_cli(&["stop".to_string()]).await;
        assert!(res.is_ok());
    }

    #[tokio::test]
    async fn test_run_interactive_choice_fallback() {
        let cockpit = run_interactive_choice("TURF-TEST-CHOICE", "HOST", "tester", 24, 80).await;
        assert_eq!(cockpit.session_code, "TURF-TEST-CHOICE");
        assert_eq!(cockpit.role, "HOST");
        assert_eq!(cockpit.username, "tester");
        assert_eq!(cockpit.tabs.len(), 1);
    }

    #[tokio::test]
    async fn test_session_cli_list_when_stopped() {
        let res = handle_session_cli(&["list".to_string()]).await;
        assert!(res.is_ok());
    }

    #[test]
    fn test_encode_send_keys_args_tokens() {
        let args = vec!["echo hello".to_string(), "Enter".to_string()];
        assert_eq!(encode_send_keys_args(&args), "echo hello\r");

        let multi = vec!["echo".to_string(), "world".to_string(), "Enter".to_string()];
        assert_eq!(encode_send_keys_args(&multi), "echo world\r");

        let single = vec!["Enter".to_string()];
        assert_eq!(encode_send_keys_args(&single), "Enter");
    }

    #[test]
    fn test_normalize_ws_url_variants() {
        assert_eq!(normalize_ws_url(""), "ws://127.0.0.1:7873");
        assert_eq!(normalize_ws_url("   "), "ws://127.0.0.1:7873");
        assert_eq!(normalize_ws_url("192.168.1.5"), "ws://192.168.1.5:7873");
        assert_eq!(
            normalize_ws_url("192.168.1.5:9000"),
            "ws://192.168.1.5:9000"
        );
        assert_eq!(
            normalize_ws_url("ws://10.0.0.2"),
            "ws://10.0.0.2:7873"
        );
        assert_eq!(
            normalize_ws_url("wss://relay.example.com:443"),
            "wss://relay.example.com:443"
        );
    }
}
