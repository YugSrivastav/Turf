use crate::error::NetError;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::Command;

const MAX_SYNC_FILE_BYTES: u64 = 10 * 1024 * 1024; // 10 MB per file safety cap

/// Summary metadata describing the host's workspace for fast handshake verification.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceMetadata {
    pub repo_name: String,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub git_remote: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub git_branch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub git_head: Option<String>,
    pub manifest_hash: String,
    #[serde(default)]
    pub file_count: usize,
}

/// Single file entry in a workspace manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestEntry {
    pub path: String,
    pub sha256: String,
    pub size: u64,
}

/// File payload transmitted over the encrypted tunnel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncedFile {
    pub path: String,
    pub content_base64: String,
}

/// Result of comparing the joiner's local folder against the host's workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FolderStatus {
    ExactMatch,
    Empty,
    Conflict { local_file_count: usize },
}

const B64_TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Encode raw bytes into standard Base64.
pub fn encode_base64(input: &[u8]) -> String {
    let mut out = String::with_capacity(((input.len() + 2) / 3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(B64_TABLE[((n >> 18) & 0x3F) as usize] as char);
        out.push(B64_TABLE[((n >> 12) & 0x3F) as usize] as char);
        out.push(if chunk.len() > 1 {
            B64_TABLE[((n >> 6) & 0x3F) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            B64_TABLE[(n & 0x3F) as usize] as char
        } else {
            '='
        });
    }
    out
}

/// Decode standard Base64 into raw bytes.
pub fn decode_base64(input: &str) -> Result<Vec<u8>, NetError> {
    let clean: Vec<u8> = input
        .bytes()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    if clean.len() % 4 != 0 {
        return Err(NetError::OperationFailed("Invalid base64 payload length".into()));
    }
    let mut out = Vec::with_capacity((clean.len() / 4) * 3);
    for chunk in clean.chunks(4) {
        let mut vals = [0u32; 4];
        let mut pad = 0;
        for (i, &b) in chunk.iter().enumerate() {
            vals[i] = match b {
                b'A'..=b'Z' => (b - b'A') as u32,
                b'a'..=b'z' => (b - b'a' + 26) as u32,
                b'0'..=b'9' => (b - b'0' + 52) as u32,
                b'+' => 62,
                b'/' => 63,
                b'=' => {
                    pad += 1;
                    0
                }
                _ => return Err(NetError::OperationFailed("Invalid base64 character".into())),
            };
        }
        let n = (vals[0] << 18) | (vals[1] << 12) | (vals[2] << 6) | vals[3];
        out.push(((n >> 16) & 0xFF) as u8);
        if pad < 2 {
            out.push(((n >> 8) & 0xFF) as u8);
        }
        if pad < 1 {
            out.push((n & 0xFF) as u8);
        }
    }
    Ok(out)
}

fn should_skip_rel_path(rel_slash: &str) -> bool {
    let lower = rel_slash.to_ascii_lowercase();
    for seg in lower.split('/') {
        if matches!(
            seg,
            ".git"
                | ".turf"
                | "node_modules"
                | "target"
                | "dist"
                | "build"
                | ".next"
                | "__pycache__"
                | ".venv"
                | "venv"
        ) {
            return true;
        }
        if seg == ".env" || seg.starts_with(".env.") {
            return true;
        }
    }
    false
}

/// Validate that a relative path is safe to read/write inside a workspace root.
pub fn validate_safe_rel_path(rel: &str) -> Result<PathBuf, NetError> {
    let trimmed = rel.trim();
    if trimmed.is_empty() || trimmed.starts_with('/') || trimmed.starts_with('\\') {
        return Err(NetError::OperationFailed(format!(
            "Unsafe relative path: '{}'",
            rel
        )));
    }
    let p = Path::new(trimmed);
    let mut clean = PathBuf::new();
    for comp in p.components() {
        match comp {
            Component::Normal(seg) => clean.push(seg),
            Component::CurDir => {}
            _ => {
                return Err(NetError::OperationFailed(format!(
                    "Path traversal rejected: '{}'",
                    rel
                )));
            }
        }
    }
    if clean.as_os_str().is_empty() {
        return Err(NetError::OperationFailed("Empty relative path".into()));
    }
    Ok(clean)
}

fn sha256_file(path: &Path) -> Option<(String, u64)> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_SYNC_FILE_BYTES {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    Some((hex::encode(hasher.finalize()), meta.len()))
}

fn collect_git_files(root: &Path) -> Option<Vec<String>> {
    if !root.join(".git").exists() {
        return None;
    }
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["ls-files", "-z", "--cached", "--others", "--exclude-standard"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let mut paths = Vec::new();
    for raw in out.stdout.split(|&b| b == 0) {
        if raw.is_empty() {
            continue;
        }
        let s = String::from_utf8_lossy(raw).replace('\\', "/");
        if !should_skip_rel_path(&s) {
            paths.push(s);
        }
    }
    Some(paths)
}

fn collect_walk_files(root: &Path, current: &Path, out: &mut Vec<String>) {
    let Ok(entries) = fs::read_dir(current) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(rel) = path.strip_prefix(root) else {
            continue;
        };
        let rel_slash = rel.to_string_lossy().replace('\\', "/");
        if should_skip_rel_path(&rel_slash) {
            continue;
        }
        if path.is_dir() {
            collect_walk_files(root, &path, out);
        } else if path.is_file() {
            out.push(rel_slash);
        }
    }
}

fn git_output(root: &Path, args: &[&str]) -> Option<String> {
    let out = Command::new("git").arg("-C").arg(root).args(args).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}

/// Build a deterministic `WorkspaceMetadata` + sorted `ManifestEntry` list for `root`.
pub fn build_workspace_snapshot(root: &Path) -> (WorkspaceMetadata, Vec<ManifestEntry>) {
    let repo_name = root
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("turf")
        .to_string();

    let git_head = git_output(root, &["rev-parse", "--verify", "HEAD"]);
    let git_branch = git_output(root, &["symbolic-ref", "--short", "HEAD"])
        .or_else(|| git_output(root, &["rev-parse", "--abbrev-ref", "HEAD"]))
        .filter(|b| b != "HEAD");
    let git_remote = git_output(root, &["config", "--get", "remote.origin.url"]);

    let mut rel_paths = collect_git_files(root).unwrap_or_else(|| {
        let mut walked = Vec::new();
        collect_walk_files(root, root, &mut walked);
        walked
    });
    rel_paths.sort();
    rel_paths.dedup();

    let mut entries = Vec::new();
    for rel in rel_paths {
        let full = root.join(&rel);
        if let Some((sha256, size)) = sha256_file(&full) {
            entries.push(ManifestEntry {
                path: rel,
                sha256,
                size,
            });
        }
    }

    let mut root_hasher = Sha256::new();
    for e in &entries {
        root_hasher.update(e.path.as_bytes());
        root_hasher.update(b"\0");
        root_hasher.update(e.sha256.as_bytes());
        root_hasher.update(b"\n");
    }
    let manifest_hash = hex::encode(root_hasher.finalize());
    let file_count = entries.len();

    (
        WorkspaceMetadata {
            repo_name,
            git_remote,
            git_branch,
            git_head,
            manifest_hash,
            file_count,
        },
        entries,
    )
}

/// Classify the joiner's local folder relative to the host's `WorkspaceMetadata`.
pub fn classify_join_folder(join_dir: &Path, host_meta: &WorkspaceMetadata) -> FolderStatus {
    let (local_meta, local_entries) = build_workspace_snapshot(join_dir);
    if local_meta.manifest_hash == host_meta.manifest_hash {
        return FolderStatus::ExactMatch;
    }

    let has_visible_entries = fs::read_dir(join_dir)
        .map(|mut rd| {
            rd.any(|e| {
                e.ok()
                    .and_then(|ent| ent.file_name().into_string().ok())
                    .map(|name| name != ".turf")
                    .unwrap_or(true)
            })
        })
        .unwrap_or(false);

    if local_entries.is_empty() && !has_visible_entries {
        FolderStatus::Empty
    } else {
        let count = local_entries.len().max(if has_visible_entries { 1 } else { 0 });
        FolderStatus::Conflict {
            local_file_count: count,
        }
    }
}

/// Pack all commits in `root` into a compressed Git bundle if `HEAD` exists.
pub fn create_git_bundle(root: &Path) -> Option<Vec<u8>> {
    git_output(root, &["rev-parse", "--verify", "HEAD"])?;
    let bundle_path =
        std::env::temp_dir().join(format!("turf-bundle-{}.bundle", uuid::Uuid::new_v4()));
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .arg("bundle")
        .arg("create")
        .arg(&bundle_path)
        .arg("--all")
        .output()
        .ok()?;
    let result = if out.status.success() {
        fs::read(&bundle_path).ok()
    } else {
        None
    };
    let _ = fs::remove_file(&bundle_path);
    result
}

/// Attempt to clone from a Git remote URL into an empty `dest_dir`.
/// Returns `true` if cloning succeeded; returns `false` on private/offline errors so caller can fall back.
pub fn clone_from_remote(
    remote_url: &str,
    branch: Option<&str>,
    head: Option<&str>,
    dest_dir: &Path,
) -> bool {
    let Ok(out) = Command::new("git")
        .env("GIT_TERMINAL_PROMPT", "0")
        .args(["clone", "--quiet", remote_url])
        .arg(dest_dir)
        .output()
    else {
        return false;
    };
    if !out.status.success() {
        return false;
    }
    if let Some(b) = branch {
        let _ = Command::new("git")
            .arg("-C")
            .arg(dest_dir)
            .args(["checkout", "--quiet", b])
            .output();
    }
    if let Some(h) = head {
        let _ = Command::new("git")
            .arg("-C")
            .arg(dest_dir)
            .args(["checkout", "--quiet", h])
            .output();
    }
    true
}

/// Initialize/populate `dest_dir` from a host-supplied Git bundle.
pub fn apply_git_bundle(
    bundle_bytes: &[u8],
    branch: Option<&str>,
    head: Option<&str>,
    dest_dir: &Path,
) -> Result<(), NetError> {
    fs::create_dir_all(dest_dir)?;
    let bundle_path =
        std::env::temp_dir().join(format!("turf-host-{}.bundle", uuid::Uuid::new_v4()));
    fs::write(&bundle_path, bundle_bytes)?;

    let init = Command::new("git")
        .arg("-C")
        .arg(dest_dir)
        .args(["init", "--quiet"])
        .output()?;
    if !init.status.success() {
        let _ = fs::remove_file(&bundle_path);
        return Err(NetError::OperationFailed(
            String::from_utf8_lossy(&init.stderr).trim().to_string(),
        ));
    }

    let fetch = Command::new("git")
        .arg("-C")
        .arg(dest_dir)
        .arg("fetch")
        .arg("--quiet")
        .arg("--update-head-ok")
        .arg(&bundle_path)
        .arg("refs/heads/*:refs/heads/*")
        .output()?;
    let _ = fs::remove_file(&bundle_path);
    if !fetch.status.success() {
        return Err(NetError::OperationFailed(
            String::from_utf8_lossy(&fetch.stderr).trim().to_string(),
        ));
    }

    if let Some(b) = branch {
        let _ = Command::new("git")
            .arg("-C")
            .arg(dest_dir)
            .args(["checkout", "--quiet", "-f", b])
            .output();
    } else if let Some(h) = head {
        let _ = Command::new("git")
            .arg("-C")
            .arg(dest_dir)
            .args(["checkout", "--quiet", "-f", h])
            .output();
    }
    Ok(())
}

/// Compute `(paths_to_fetch, paths_to_delete)` to make `local` match `host`.
pub fn diff_manifests(host: &[ManifestEntry], local: &[ManifestEntry]) -> (Vec<String>, Vec<String>) {
    let local_map: HashMap<&str, &str> = local
        .iter()
        .map(|e| (e.path.as_str(), e.sha256.as_str()))
        .collect();
    let host_set: HashSet<&str> = host.iter().map(|e| e.path.as_str()).collect();

    let mut to_fetch = Vec::new();
    for entry in host {
        match local_map.get(entry.path.as_str()) {
            Some(&local_hash) if local_hash == entry.sha256 => {}
            _ => to_fetch.push(entry.path.clone()),
        }
    }

    let mut to_delete = Vec::new();
    for entry in local {
        if !host_set.contains(entry.path.as_str()) {
            to_delete.push(entry.path.clone());
        }
    }

    (to_fetch, to_delete)
}

/// Read requested workspace files from `root` for transmission.
pub fn read_workspace_files(root: &Path, paths: &[String]) -> Vec<SyncedFile> {
    let mut out = Vec::new();
    for rel in paths {
        if should_skip_rel_path(rel) {
            continue;
        }
        let Ok(clean_rel) = validate_safe_rel_path(rel) else {
            continue;
        };
        let full = root.join(&clean_rel);
        let Ok(meta) = fs::metadata(&full) else {
            continue;
        };
        if !meta.is_file() || meta.len() > MAX_SYNC_FILE_BYTES {
            continue;
        }
        if let Ok(bytes) = fs::read(&full) {
            out.push(SyncedFile {
                path: rel.replace('\\', "/"),
                content_base64: encode_base64(&bytes),
            });
        }
    }
    out
}

/// Write received `SyncedFile` payloads safely into `dest_dir`.
pub fn write_synced_files(dest_dir: &Path, files: &[SyncedFile]) -> Result<usize, NetError> {
    let mut written = 0;
    for f in files {
        let clean_rel = validate_safe_rel_path(&f.path)?;
        let full = dest_dir.join(&clean_rel);
        if let Some(parent) = full.parent() {
            fs::create_dir_all(parent)?;
        }
        let bytes = decode_base64(&f.content_base64)?;
        fs::write(&full, bytes)?;
        written += 1;
    }
    Ok(written)
}

/// Delete extra files in `dest_dir` that do not exist on the host.
pub fn delete_stale_files(dest_dir: &Path, paths: &[String]) -> Result<(), NetError> {
    for rel in paths {
        let clean_rel = validate_safe_rel_path(rel)?;
        let full = dest_dir.join(&clean_rel);
        if full.is_file() {
            fs::remove_file(&full)?;
        }
    }
    Ok(())
}

/// Remove existing contents of `dest_dir` when the user explicitly chooses Overwrite.
pub fn clear_directory_for_overwrite(dest_dir: &Path) -> Result<(), NetError> {
    if !dest_dir.exists() {
        fs::create_dir_all(dest_dir)?;
        return Ok(());
    }
    for entry in fs::read_dir(dest_dir)? {
        let entry = entry?;
        let name = entry.file_name();
        if name == ".turf" {
            continue;
        }
        let path = entry.path();
        if path.is_dir() {
            fs::remove_dir_all(path)?;
        } else {
            fs::remove_file(path)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn test_base64_roundtrip() {
        let samples = [b"".as_slice(), b"a", b"ab", b"abc", b"hello turf world\x00\xff"];
        for s in samples {
            let enc = encode_base64(s);
            let dec = decode_base64(&enc).unwrap();
            assert_eq!(dec, s);
        }
    }

    #[test]
    fn test_validate_safe_rel_path_rejects_traversal() {
        assert!(validate_safe_rel_path("../secret.txt").is_err());
        assert!(validate_safe_rel_path("/etc/passwd").is_err());
        assert!(validate_safe_rel_path("").is_err());
        assert!(validate_safe_rel_path("src/main.rs").is_ok());
    }

    #[test]
    fn test_classify_join_folder_states() {
        let host_dir = tempdir().unwrap();
        fs::write(host_dir.path().join("app.rs"), "fn main() {}").unwrap();
        let (host_meta, _) = build_workspace_snapshot(host_dir.path());

        let empty_dir = tempdir().unwrap();
        assert_eq!(
            classify_join_folder(empty_dir.path(), &host_meta),
            FolderStatus::Empty
        );

        let same_dir = tempdir().unwrap();
        fs::write(same_dir.path().join("app.rs"), "fn main() {}").unwrap();
        assert_eq!(
            classify_join_folder(same_dir.path(), &host_meta),
            FolderStatus::ExactMatch
        );

        let other_dir = tempdir().unwrap();
        fs::write(other_dir.path().join("other.txt"), "different").unwrap();
        assert_eq!(
            classify_join_folder(other_dir.path(), &host_meta),
            FolderStatus::Conflict {
                local_file_count: 1
            }
        );
    }

    #[test]
    fn test_git_bundle_and_uncommitted_diff_roundtrip() {
        let host_dir = tempdir().unwrap();
        Command::new("git")
            .arg("-C")
            .arg(host_dir.path())
            .args(["init", "--quiet"])
            .status()
            .unwrap();
        Command::new("git")
            .arg("-C")
            .arg(host_dir.path())
            .args(["config", "user.email", "test@turf.local"])
            .status()
            .unwrap();
        Command::new("git")
            .arg("-C")
            .arg(host_dir.path())
            .args(["config", "user.name", "Tester"])
            .status()
            .unwrap();
        fs::write(host_dir.path().join("committed.txt"), "v1").unwrap();
        Command::new("git")
            .arg("-C")
            .arg(host_dir.path())
            .args(["add", "."])
            .status()
            .unwrap();
        Command::new("git")
            .arg("-C")
            .arg(host_dir.path())
            .args(["commit", "-m", "init", "--quiet"])
            .status()
            .unwrap();
        // Uncommitted edit
        fs::write(host_dir.path().join("uncommitted.txt"), "draft").unwrap();

        let (host_meta, host_entries) = build_workspace_snapshot(host_dir.path());
        assert!(host_meta.git_head.is_some());

        let bundle = create_git_bundle(host_dir.path()).expect("bundle should be created");
        let join_dir = tempdir().unwrap();
        apply_git_bundle(
            &bundle,
            host_meta.git_branch.as_deref(),
            host_meta.git_head.as_deref(),
            join_dir.path(),
        )
        .unwrap();

        let (_, local_entries) = build_workspace_snapshot(join_dir.path());
        let (to_fetch, to_delete) = diff_manifests(&host_entries, &local_entries);
        assert_eq!(to_fetch, vec!["uncommitted.txt".to_string()]);
        assert!(to_delete.is_empty());

        let files = read_workspace_files(host_dir.path(), &to_fetch);
        write_synced_files(join_dir.path(), &files).unwrap();
        assert_eq!(
            classify_join_folder(join_dir.path(), &host_meta),
            FolderStatus::ExactMatch
        );
    }
}
