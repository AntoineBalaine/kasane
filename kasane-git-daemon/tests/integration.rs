//! Integration tests against the real kasane-git-daemon and a
//! temporary git working tree.
//!
//! Each test creates a fresh repo with deterministic content,
//! spawns the daemon in a background thread, drives it through the
//! socket, and asserts on parsed responses. No kak, no tmux.

use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use kasane_git_daemon::{serve, socket_path};
use kasane_git_protocol::{
    DaemonEnvelope, DaemonResponse, HostEnvelope, HostRequest, decode_payload, encode_payload,
    read_frame, write_frame,
};

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct Fixture {
    session: String,
    repo: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let pid = std::process::id();
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let session = format!("git-test-{pid}-{n}-{nanos:x}");
        let repo = std::env::temp_dir().join(format!("kasane-git-fixture-{}", session));
        std::fs::create_dir_all(&repo).unwrap();
        run_git(&repo, &["init", "-q"]);
        run_git(&repo, &["config", "user.email", "t@t"]);
        run_git(&repo, &["config", "user.name", "Test"]);
        run_git(&repo, &["config", "commit.gpgsign", "false"]);
        Self { session, repo }
    }

    fn write(&self, name: &str, contents: &str) {
        std::fs::write(self.repo.join(name), contents).unwrap();
    }

    fn commit(&self, message: &str) {
        run_git(&self.repo, &["add", "-A"]);
        run_git(&self.repo, &["commit", "-q", "-m", message]);
    }

    fn start_daemon(&self) {
        let session = self.session.clone();
        let repo = self.repo.clone();
        thread::spawn(move || {
            let _ = serve(&session, &repo);
        });
        let path = socket_path(&self.session);
        let deadline = Instant::now() + Duration::from_secs(2);
        while !path.exists() {
            if Instant::now() >= deadline {
                panic!("daemon socket {path:?} never appeared");
            }
            thread::sleep(Duration::from_millis(10));
        }
        thread::sleep(Duration::from_millis(20));
    }

    fn connect(&self) -> UnixStream {
        let path = socket_path(&self.session);
        let stream = UnixStream::connect(&path).expect("connect daemon socket");
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .ok();
        stream
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.repo);
        let _ = std::fs::remove_file(socket_path(&self.session));
    }
}

fn run_git(repo: &PathBuf, args: &[&str]) {
    let status = Command::new("git")
        .current_dir(repo)
        .args(args)
        .status()
        .expect("spawn git");
    if !status.success() {
        panic!("git {args:?} failed in {repo:?}");
    }
}

fn send_request(stream: &mut UnixStream, request_id: u32, request: HostRequest) -> DaemonResponse {
    let payload = encode_payload(&request).unwrap();
    write_frame(
        stream,
        &HostEnvelope::Request {
            request_id,
            payload,
        },
    )
    .unwrap();
    let envelope: DaemonEnvelope = read_frame(stream).unwrap().unwrap();
    match envelope {
        DaemonEnvelope::Response {
            request_id: rid,
            payload,
        } => {
            assert_eq!(rid, request_id);
            decode_payload(&payload).unwrap()
        }
        other => panic!("unexpected envelope: {other:?}"),
    }
}

#[test]
fn ls_tree_lists_committed_files() {
    let fx = Fixture::new();
    fx.write("a.txt", "alpha\n");
    fx.write("b.txt", "beta\n");
    fx.commit("initial");
    fx.start_daemon();
    let mut stream = fx.connect();
    let response = send_request(
        &mut stream,
        1,
        HostRequest::LsTree {
            revision: "HEAD".into(),
            path: String::new(),
        },
    );
    match response {
        DaemonResponse::LsTree(entries) => {
            let names: Vec<&str> = entries.iter().map(|e| e.path.as_str()).collect();
            assert!(names.contains(&"a.txt"), "got: {names:?}");
            assert!(names.contains(&"b.txt"), "got: {names:?}");
        }
        other => panic!("unexpected response: {other:?}"),
    }
}

#[test]
fn diff_reports_hunks_for_uncommitted_change() {
    let fx = Fixture::new();
    fx.write("file.txt", "line1\nline2\nline3\nline4\n");
    fx.commit("baseline");
    // Modify the working tree without committing.
    fx.write("file.txt", "line1\nLINE2 CHANGED\nline3\nline4\nline5 added\n");
    fx.start_daemon();
    let mut stream = fx.connect();
    let response = send_request(
        &mut stream,
        2,
        HostRequest::Diff {
            base: "HEAD".into(),
            compare: String::new(),
            path: "file.txt".into(),
            context: 0,
        },
    );
    match response {
        DaemonResponse::Diff(hunks) => {
            assert!(!hunks.is_empty(), "expected at least one hunk");
            let all_lines: Vec<&str> =
                hunks.iter().flat_map(|h| h.lines.iter().map(|s| s.as_str())).collect();
            assert!(all_lines.iter().any(|l| l.starts_with("-line2")), "got: {all_lines:?}");
            assert!(
                all_lines.iter().any(|l| l.starts_with("+LINE2 CHANGED")),
                "got: {all_lines:?}"
            );
        }
        other => panic!("unexpected response: {other:?}"),
    }
}

#[test]
fn blame_attributes_each_line_to_a_commit() {
    let fx = Fixture::new();
    fx.write("file.txt", "first\n");
    fx.commit("c1");
    fx.write("file.txt", "first\nsecond\n");
    fx.commit("c2");
    fx.start_daemon();
    let mut stream = fx.connect();
    let response = send_request(
        &mut stream,
        3,
        HostRequest::Blame {
            revision: "HEAD".into(),
            path: "file.txt".into(),
        },
    );
    match response {
        DaemonResponse::Blame(lines) => {
            assert_eq!(lines.len(), 2);
            assert_eq!(lines[0].line, 1);
            assert_eq!(lines[1].line, 2);
            // Each line should have a SHA.
            assert_eq!(lines[0].sha.len(), 40);
            assert_eq!(lines[1].sha.len(), 40);
            // The two commits should be different.
            assert_ne!(lines[0].sha, lines[1].sha);
        }
        other => panic!("unexpected response: {other:?}"),
    }
}

#[test]
fn ls_tree_for_missing_path_returns_empty_list() {
    let fx = Fixture::new();
    fx.write("only.txt", "x\n");
    fx.commit("init");
    fx.start_daemon();
    let mut stream = fx.connect();
    let response = send_request(
        &mut stream,
        4,
        HostRequest::LsTree {
            revision: "HEAD".into(),
            path: "nonexistent".into(),
        },
    );
    match response {
        DaemonResponse::LsTree(entries) => {
            assert!(entries.is_empty(), "expected empty list, got: {entries:?}");
        }
        other => panic!("unexpected response: {other:?}"),
    }
}
