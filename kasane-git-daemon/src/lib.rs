//! Library half of the kasane git daemon.
//!
//! Owns the unix socket lifecycle, accepts host connections, parses
//! HostEnvelope::Request envelopes, and serves them by invoking the
//! real `git` binary in a working directory the daemon was started
//! with. The git command lines are constructed defensively — paths
//! and refs are passed as separate argv entries rather than
//! interpolated into a shell string.
//!
//! Pull-only: the daemon never pushes events. State changes that
//! plugins should react to are signalled by the daemon's owner
//! (typically the kakrc) writing to `kak -p $kak_session`.

use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

use anyhow::{Context, Result};
pub use kasane_git_protocol::{decode_payload, encode_payload, read_frame, write_frame};
use kasane_git_protocol::{
    BlameLine, DaemonEnvelope, DaemonResponse, DiffHunk, HostEnvelope, HostRequest, LsTreeEntry,
};

/// Compute the deterministic socket path for the daemon given a kak
/// session name. Both the daemon and the host construct the same path
/// from the same session id.
pub fn socket_path(kak_session: &str) -> PathBuf {
    let runtime = std::env::var("XDG_RUNTIME_DIR")
        .unwrap_or_else(|_| std::env::temp_dir().to_string_lossy().to_string());
    Path::new(&runtime).join(format!("kasane-git-{kak_session}.sock"))
}

struct Shared {
    /// Absolute path to the git working tree the daemon operates on.
    /// Every git invocation runs with this as its cwd.
    repo_root: PathBuf,
    shutdown: AtomicBool,
}

/// Run the daemon. Blocks until shutdown.
pub fn serve(kak_session: &str, repo_root: impl AsRef<Path>) -> Result<()> {
    let path = socket_path(kak_session);
    let _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(&path).with_context(|| format!("bind {path:?}"))?;

    let repo_root = repo_root.as_ref().to_path_buf();
    if !repo_root.join(".git").exists() && !repo_root.join("HEAD").exists() {
        anyhow::bail!(
            "repo_root {repo_root:?} does not look like a git working tree or a bare repo"
        );
    }

    let shared = Arc::new(Shared {
        repo_root,
        shutdown: AtomicBool::new(false),
    });

    eprintln!(
        "kasane-git-daemon listening on {path:?} (repo {:?})",
        shared.repo_root
    );

    for incoming in listener.incoming() {
        if shared.shutdown.load(Ordering::Relaxed) {
            break;
        }
        let stream = match incoming {
            Ok(s) => s,
            Err(e) => {
                eprintln!("accept failed: {e}");
                continue;
            }
        };
        let shared = Arc::clone(&shared);
        thread::spawn(move || {
            if let Err(e) = handle_connection(stream, shared) {
                eprintln!("connection error: {e}");
            }
        });
    }

    let _ = std::fs::remove_file(&path);
    Ok(())
}

fn handle_connection(stream: UnixStream, shared: Arc<Shared>) -> Result<()> {
    let reader = stream;
    let mut writer = reader.try_clone().context("clone stream")?;
    loop {
        if shared.shutdown.load(Ordering::Relaxed) {
            return Ok(());
        }
        let envelope: Option<HostEnvelope> = read_frame(&mut &reader)?;
        let Some(envelope) = envelope else {
            return Ok(());
        };
        match envelope {
            HostEnvelope::Request {
                request_id,
                payload,
            } => {
                let reply = match decode_payload::<HostRequest>(&payload) {
                    Ok(request) => {
                        let response = handle_request(request, &shared.repo_root);
                        match encode_payload(&response) {
                            Ok(payload) => DaemonEnvelope::Response {
                                request_id,
                                payload,
                            },
                            Err(e) => DaemonEnvelope::Error {
                                request_id,
                                message: format!("encode response: {e}"),
                            },
                        }
                    }
                    Err(e) => DaemonEnvelope::Error {
                        request_id,
                        message: format!("decode request: {e}"),
                    },
                };
                write_frame(&mut writer, &reply)?;
            }
        }
    }
}

fn handle_request(request: HostRequest, repo_root: &Path) -> DaemonResponse {
    match request {
        HostRequest::LsTree { revision, path } => match ls_tree(repo_root, &revision, &path) {
            Ok(entries) => DaemonResponse::LsTree(entries),
            Err(e) => DaemonResponse::Error {
                message: format!("ls-tree: {e}"),
            },
        },
        HostRequest::Diff {
            base,
            compare,
            path,
            context,
        } => match diff(repo_root, &base, &compare, &path, context) {
            Ok(hunks) => DaemonResponse::Diff(hunks),
            Err(e) => DaemonResponse::Error {
                message: format!("diff: {e}"),
            },
        },
        HostRequest::Blame { revision, path } => match blame(repo_root, &revision, &path) {
            Ok(lines) => DaemonResponse::Blame(lines),
            Err(e) => DaemonResponse::Error {
                message: format!("blame: {e}"),
            },
        },
    }
}

/// Run `git ls-tree <revision> -- [<path>]` and parse the output.
pub fn ls_tree(repo_root: &Path, revision: &str, path: &str) -> Result<Vec<LsTreeEntry>> {
    let mut cmd = Command::new("git");
    cmd.current_dir(repo_root).arg("ls-tree").arg(revision);
    if !path.is_empty() {
        cmd.arg("--").arg(path);
    }
    let out = cmd.output().context("spawn git ls-tree")?;
    if !out.status.success() {
        anyhow::bail!(
            "git ls-tree {} exited with {}: {}",
            revision,
            out.status,
            String::from_utf8_lossy(&out.stderr)
        );
    }
    let mut entries = Vec::new();
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        // Format: "<mode> <kind> <sha>\t<path>".
        let (meta, file) = match line.split_once('\t') {
            Some((a, b)) => (a, b),
            None => continue,
        };
        let parts: Vec<&str> = meta.split_whitespace().collect();
        if parts.len() != 3 {
            continue;
        }
        entries.push(LsTreeEntry {
            mode: parts[0].to_string(),
            kind: parts[1].to_string(),
            sha: parts[2].to_string(),
            path: file.to_string(),
        });
    }
    Ok(entries)
}

/// Run `git diff -U<context> <base>[..<compare>] -- <path>` and parse hunks.
pub fn diff(
    repo_root: &Path,
    base: &str,
    compare: &str,
    path: &str,
    context: u32,
) -> Result<Vec<DiffHunk>> {
    let mut cmd = Command::new("git");
    cmd.current_dir(repo_root)
        .arg("diff")
        .arg(format!("-U{context}"));
    if compare.is_empty() {
        cmd.arg(base);
    } else {
        cmd.arg(format!("{base}..{compare}"));
    }
    cmd.arg("--").arg(path);
    let out = cmd.output().context("spawn git diff")?;
    if !out.status.success() {
        anyhow::bail!(
            "git diff exited with {}: {}",
            out.status,
            String::from_utf8_lossy(&out.stderr)
        );
    }
    parse_unified_diff(&String::from_utf8_lossy(&out.stdout))
}

/// Parse a unified-diff format string into a list of DiffHunks. Skips
/// the file header lines (`diff --git`, `---`, `+++`).
pub fn parse_unified_diff(output: &str) -> Result<Vec<DiffHunk>> {
    let mut hunks = Vec::new();
    let mut current: Option<DiffHunk> = None;
    for line in output.lines() {
        if let Some(rest) = line.strip_prefix("@@ ") {
            // "@@ -old_start,old_len +new_start,new_len @@ ..." or
            // "@@ -old_start +new_start @@ ..." (default len = 1).
            if let Some(end) = rest.find(" @@") {
                let coords = &rest[..end];
                let parts: Vec<&str> = coords.split_whitespace().collect();
                if parts.len() >= 2 {
                    let (old_start, old_len) = parse_hunk_range(parts[0].trim_start_matches('-'))?;
                    let (new_start, new_len) = parse_hunk_range(parts[1].trim_start_matches('+'))?;
                    if let Some(prev) = current.take() {
                        hunks.push(prev);
                    }
                    current = Some(DiffHunk {
                        old_start,
                        old_len,
                        new_start,
                        new_len,
                        lines: Vec::new(),
                    });
                }
            }
        } else if let Some(hunk) = current.as_mut() {
            if line.starts_with('+') || line.starts_with('-') || line.starts_with(' ') {
                hunk.lines.push(line.to_string());
            }
        }
    }
    if let Some(prev) = current.take() {
        hunks.push(prev);
    }
    Ok(hunks)
}

fn parse_hunk_range(s: &str) -> Result<(u32, u32)> {
    if let Some((start, len)) = s.split_once(',') {
        Ok((start.parse()?, len.parse()?))
    } else {
        Ok((s.parse()?, 1))
    }
}

/// Run `git blame --porcelain <revision> -- <path>` and parse output.
pub fn blame(repo_root: &Path, revision: &str, path: &str) -> Result<Vec<BlameLine>> {
    let mut cmd = Command::new("git");
    cmd.current_dir(repo_root)
        .arg("blame")
        .arg("--porcelain")
        .arg(revision)
        .arg("--")
        .arg(path);
    let out = cmd.output().context("spawn git blame")?;
    if !out.status.success() {
        anyhow::bail!(
            "git blame exited with {}: {}",
            out.status,
            String::from_utf8_lossy(&out.stderr)
        );
    }
    parse_porcelain_blame(&String::from_utf8_lossy(&out.stdout))
}

/// Parse `git blame --porcelain` output. Each line is preceded by a
/// header block describing the commit; we keep author, author-time,
/// and summary per line, plus the SHA and 1-indexed line number.
pub fn parse_porcelain_blame(output: &str) -> Result<Vec<BlameLine>> {
    use std::collections::HashMap;
    #[derive(Default, Clone)]
    struct Commit {
        author: String,
        author_time: i64,
        summary: String,
    }
    let mut commits: HashMap<String, Commit> = HashMap::new();
    let mut out = Vec::new();
    let mut current_sha = String::new();
    let mut current_commit = Commit::default();
    let mut current_line: u32 = 0;
    let mut expecting_content = false;

    for line in output.lines() {
        if expecting_content {
            // The actual file line follows after a literal tab prefix.
            if let Some(_text) = line.strip_prefix('\t') {
                out.push(BlameLine {
                    line: current_line,
                    sha: current_sha.clone(),
                    author: current_commit.author.clone(),
                    author_time: current_commit.author_time,
                    summary: current_commit.summary.clone(),
                });
                expecting_content = false;
            }
            continue;
        }
        // Header line. The first header for each line starts with a
        // 40-char sha followed by the line number twice.
        let parts: Vec<&str> = line.split_whitespace().collect();
        if !parts.is_empty() && parts[0].len() == 40 && parts.len() >= 3 {
            current_sha = parts[0].to_string();
            current_line = parts[2].parse().unwrap_or(0);
            if let Some(existing) = commits.get(&current_sha) {
                current_commit = existing.clone();
            } else {
                current_commit = Commit::default();
            }
            expecting_content = true;
            continue;
        }
        // Continuation field. author / author-time / summary.
        if let Some(rest) = line.strip_prefix("author ") {
            current_commit.author = rest.to_string();
        } else if let Some(rest) = line.strip_prefix("author-time ") {
            current_commit.author_time = rest.parse().unwrap_or(0);
        } else if let Some(rest) = line.strip_prefix("summary ") {
            current_commit.summary = rest.to_string();
        }
        commits.insert(current_sha.clone(), current_commit.clone());
    }
    Ok(out)
}
