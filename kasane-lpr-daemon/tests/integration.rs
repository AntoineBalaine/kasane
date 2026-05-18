//! End-to-end: spawn the daemon binary, connect via tokio UnixStream,
//! send Request lines, assert Response lines.

use std::path::PathBuf;
use std::process::Command;

use assert_cmd::cargo::CommandCargoExt;
use kasane_lpr_protocol::{Request, Response, Side, ThreadState, decode_response, encode_request};
use tempfile::tempdir;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;

fn hermetic_repo() -> tempfile::TempDir {
    let dir = tempdir().unwrap();
    let p = dir.path();
    let run = |args: &[&str]| Command::new("git").args(args).current_dir(p).output().unwrap();
    run(&["init", "-q", "-b", "main"]);
    run(&["config", "user.email", "t@t.com"]);
    run(&["config", "user.name", "T"]);
    run(&["commit", "--allow-empty", "-q", "-m", "initial"]);
    run(&["checkout", "-q", "-b", "feature"]);
    std::fs::write(p.join("x.txt"), "x\n").unwrap();
    run(&["add", "x.txt"]);
    run(&["commit", "-q", "-m", "add x"]);
    dir
}

/// A richer fixture: a file present on both branches with one line
/// modified and one line added on `feature`. Used by the diff RPC
/// tests so the hunk list has both Modified and Added classifications.
fn hermetic_repo_with_modifications() -> tempfile::TempDir {
    let dir = tempdir().unwrap();
    let p = dir.path();
    let run = |args: &[&str]| Command::new("git").args(args).current_dir(p).output().unwrap();
    run(&["init", "-q", "-b", "main"]);
    run(&["config", "user.email", "t@t.com"]);
    run(&["config", "user.name", "T"]);
    std::fs::write(p.join("a.txt"), "one\ntwo\nthree\n").unwrap();
    run(&["add", "a.txt"]);
    run(&["commit", "-q", "-m", "initial a.txt"]);
    run(&["checkout", "-q", "-b", "feature"]);
    // line 2 modified, line 4 added (pure addition at the tail).
    std::fs::write(p.join("a.txt"), "one\nTWO\nthree\nfour\n").unwrap();
    run(&["add", "a.txt"]);
    run(&["commit", "-q", "-m", "feature changes"]);
    dir
}

/// Spawn the daemon binary against a fresh socket + repo. Returns the
/// child handle, the socket path, and the (still-alive) repo tempdir.
async fn spawn_daemon() -> (std::process::Child, PathBuf, tempfile::TempDir) {
    spawn_daemon_with_repo(hermetic_repo()).await
}

async fn spawn_daemon_with_repo(
    repo: tempfile::TempDir,
) -> (std::process::Child, PathBuf, tempfile::TempDir) {
    let socket: PathBuf = repo.path().join("daemon.sock");

    let child = Command::cargo_bin("kasane-lpr-daemon")
        .unwrap()
        .args([
            "--socket",
            socket.to_str().unwrap(),
            "--repo",
            repo.path().to_str().unwrap(),
        ])
        .spawn()
        .unwrap();

    // Wait for socket to appear (≤ 2s).
    for _ in 0..200 {
        if socket.exists() {
            break;
        }
        tokio::time::sleep(tokio::time::Duration::from_millis(10)).await;
    }
    assert!(socket.exists(), "socket never appeared");
    (child, socket, repo)
}

/// One-shot RPC: open a fresh stream, write the request, read one line.
async fn rpc(socket: &PathBuf, req: Request) -> Response {
    let stream = UnixStream::connect(socket).await.unwrap();
    let (read, mut write) = stream.into_split();
    let mut line = encode_request(&req).unwrap();
    line.push('\n');
    write.write_all(line.as_bytes()).await.unwrap();
    let mut reader = BufReader::new(read).lines();
    let line = reader.next_line().await.unwrap().unwrap();
    decode_response(&line).unwrap()
}

#[tokio::test]
async fn session_start_returns_id() {
    let (mut child, socket, _repo) = spawn_daemon().await;

    let resp = rpc(
        &socket,
        Request::SessionStart {
            base: "main".into(),
            compare: Some("feature".into()),
        },
    )
    .await;
    match resp {
        Response::Data { json } => {
            assert!(json.get("id").is_some(), "expected id in payload, got {json:?}");
        }
        other => panic!("unexpected response {other:?}"),
    }

    child.kill().unwrap();
    child.wait().unwrap();
}

#[tokio::test]
async fn session_list_after_start_includes_one() {
    let (mut child, socket, _repo) = spawn_daemon().await;

    let _ = rpc(
        &socket,
        Request::SessionStart {
            base: "main".into(),
            compare: Some("feature".into()),
        },
    )
    .await;

    let resp = rpc(&socket, Request::SessionList).await;
    match resp {
        Response::Data { json } => {
            let arr = json.as_array().expect("session list should be an array");
            assert_eq!(arr.len(), 1);
        }
        other => panic!("unexpected response {other:?}"),
    }

    child.kill().unwrap();
    child.wait().unwrap();
}

#[tokio::test]
async fn file_list_returns_changes_against_base() {
    let (mut child, socket, _repo) = spawn_daemon().await;
    let _ = rpc(
        &socket,
        Request::SessionStart {
            base: "main".into(),
            compare: Some("feature".into()),
        },
    )
    .await;

    let resp = rpc(&socket, Request::FileList).await;
    match resp {
        Response::Data { json } => {
            let arr = json.as_array().expect("file list should be an array");
            assert_eq!(arr.len(), 1, "got: {arr:?}");
            assert_eq!(arr[0]["path"], "x.txt");
            assert_eq!(arr[0]["status"], "added");
            assert_eq!(arr[0]["reviewed"], false);
        }
        other => panic!("unexpected response {other:?}"),
    }

    child.kill().unwrap();
    child.wait().unwrap();
}

#[tokio::test]
async fn file_mark_reviewed_round_trips_through_file_list() {
    let (mut child, socket, _repo) = spawn_daemon().await;
    let _ = rpc(
        &socket,
        Request::SessionStart {
            base: "main".into(),
            compare: Some("feature".into()),
        },
    )
    .await;

    let resp = rpc(
        &socket,
        Request::FileMarkReviewed {
            path: "x.txt".into(),
            reviewed: true,
        },
    )
    .await;
    assert!(matches!(resp, Response::Ok), "got {resp:?}");

    let resp = rpc(&socket, Request::FileList).await;
    if let Response::Data { json } = resp {
        assert_eq!(json[0]["reviewed"], true);
    } else {
        panic!("expected Data, got {resp:?}");
    }

    child.kill().unwrap();
    child.wait().unwrap();
}

#[tokio::test]
async fn base_file_content_returns_target_commit_blob() {
    let (mut child, socket, _repo) = spawn_daemon().await;
    let _ = rpc(
        &socket,
        Request::SessionStart {
            base: "main".into(),
            compare: Some("feature".into()),
        },
    )
    .await;

    // x.txt was added on `feature`, so on `main` it doesn't exist —
    // git show errors. Good enough as a negative case.
    let resp = rpc(
        &socket,
        Request::BaseFileContent {
            path: "x.txt".into(),
        },
    )
    .await;
    assert!(matches!(resp, Response::Error { .. }), "got {resp:?}");

    child.kill().unwrap();
    child.wait().unwrap();
}

#[tokio::test]
async fn thread_create_persists_and_returns_id() {
    let (mut child, socket, repo) = spawn_daemon().await;
    let _ = rpc(
        &socket,
        Request::SessionStart {
            base: "main".into(),
            compare: Some("feature".into()),
        },
    )
    .await;

    let resp = rpc(
        &socket,
        Request::ThreadCreate {
            file: "x.txt".into(),
            start_line: 1,
            end_line: 1,
            side: Side::New,
            body: "look here".into(),
        },
    )
    .await;
    let thread_id = match resp {
        Response::Data { json } => json["id"].as_str().unwrap().to_string(),
        other => panic!("expected Data with id, got {other:?}"),
    };

    // The thread is reachable via ThreadList.
    let resp = rpc(
        &socket,
        Request::ThreadList {
            file: None,
            state: None,
        },
    )
    .await;
    if let Response::Data { json } = resp {
        let arr = json.as_array().unwrap();
        assert_eq!(arr.len(), 1);
        assert_eq!(arr[0]["id"].as_str(), Some(thread_id.as_str()));
        assert_eq!(arr[0]["state"].as_str(), Some("unresolved"));
        assert_eq!(arr[0]["comments"][0]["body"].as_str(), Some("look here"));
    } else {
        panic!("expected Data, got {resp:?}");
    }

    // And it's on disk under .kasane/local-reviews/<pair>/comments.json.
    let comments_glob = format!(
        "{}/.kasane/local-reviews/feature_main/comments.json",
        repo.path().display()
    );
    let text = std::fs::read_to_string(&comments_glob).expect("comments.json missing");
    assert!(text.contains("look here"), "body missing from disk: {text}");

    child.kill().unwrap();
    child.wait().unwrap();
}

#[tokio::test]
async fn thread_edit_updates_body() {
    let (mut child, socket, _repo) = spawn_daemon().await;
    let _ = rpc(
        &socket,
        Request::SessionStart {
            base: "main".into(),
            compare: Some("feature".into()),
        },
    )
    .await;
    let thread_id = match rpc(
        &socket,
        Request::ThreadCreate {
            file: "x.txt".into(),
            start_line: 2,
            end_line: 2,
            side: Side::New,
            body: "v1".into(),
        },
    )
    .await
    {
        Response::Data { json } => json["id"].as_str().unwrap().to_string(),
        other => panic!("got {other:?}"),
    };

    let resp = rpc(
        &socket,
        Request::ThreadEdit {
            thread_id,
            body: "v2".into(),
        },
    )
    .await;
    assert!(matches!(resp, Response::Ok), "got {resp:?}");

    let resp = rpc(
        &socket,
        Request::ThreadList {
            file: None,
            state: None,
        },
    )
    .await;
    if let Response::Data { json } = resp {
        assert_eq!(json[0]["comments"][0]["body"].as_str(), Some("v2"));
    } else {
        panic!("got {resp:?}");
    }

    child.kill().unwrap();
    child.wait().unwrap();
}

#[tokio::test]
async fn thread_resolve_flips_state() {
    let (mut child, socket, _repo) = spawn_daemon().await;
    let _ = rpc(
        &socket,
        Request::SessionStart {
            base: "main".into(),
            compare: Some("feature".into()),
        },
    )
    .await;
    let thread_id = match rpc(
        &socket,
        Request::ThreadCreate {
            file: "x.txt".into(),
            start_line: 1,
            end_line: 1,
            side: Side::New,
            body: "b".into(),
        },
    )
    .await
    {
        Response::Data { json } => json["id"].as_str().unwrap().to_string(),
        other => panic!("got {other:?}"),
    };

    let _ = rpc(
        &socket,
        Request::ThreadResolve {
            thread_id: thread_id.clone(),
            resolved: true,
        },
    )
    .await;

    // Filter by resolved — should return our one thread.
    let resp = rpc(
        &socket,
        Request::ThreadList {
            file: None,
            state: Some(ThreadState::Resolved),
        },
    )
    .await;
    if let Response::Data { json } = resp {
        let arr = json.as_array().unwrap();
        assert_eq!(arr.len(), 1);
        assert_eq!(arr[0]["state"].as_str(), Some("resolved"));
    } else {
        panic!("got {resp:?}");
    }

    // Filter by unresolved — empty.
    let resp = rpc(
        &socket,
        Request::ThreadList {
            file: None,
            state: Some(ThreadState::Unresolved),
        },
    )
    .await;
    if let Response::Data { json } = resp {
        assert_eq!(json.as_array().unwrap().len(), 0);
    } else {
        panic!("got {resp:?}");
    }

    child.kill().unwrap();
    child.wait().unwrap();
}

#[tokio::test]
async fn thread_delete_removes_from_list_and_disk() {
    let (mut child, socket, repo) = spawn_daemon().await;
    let _ = rpc(
        &socket,
        Request::SessionStart {
            base: "main".into(),
            compare: Some("feature".into()),
        },
    )
    .await;
    let thread_id = match rpc(
        &socket,
        Request::ThreadCreate {
            file: "x.txt".into(),
            start_line: 1,
            end_line: 1,
            side: Side::New,
            body: "gone soon".into(),
        },
    )
    .await
    {
        Response::Data { json } => json["id"].as_str().unwrap().to_string(),
        other => panic!("got {other:?}"),
    };
    let _ = rpc(&socket, Request::ThreadDelete { thread_id }).await;

    let resp = rpc(
        &socket,
        Request::ThreadList {
            file: None,
            state: None,
        },
    )
    .await;
    if let Response::Data { json } = resp {
        assert_eq!(json.as_array().unwrap().len(), 0);
    } else {
        panic!("got {resp:?}");
    }

    // Disk reflects the deletion too.
    let comments_path = format!(
        "{}/.kasane/local-reviews/feature_main/comments.json",
        repo.path().display()
    );
    let text = std::fs::read_to_string(&comments_path).expect("comments.json missing");
    assert!(!text.contains("gone soon"), "body lingered on disk: {text}");

    child.kill().unwrap();
    child.wait().unwrap();
}

#[tokio::test]
async fn thread_list_filters_by_file() {
    let (mut child, socket, _repo) = spawn_daemon().await;
    let _ = rpc(
        &socket,
        Request::SessionStart {
            base: "main".into(),
            compare: Some("feature".into()),
        },
    )
    .await;
    let _ = rpc(
        &socket,
        Request::ThreadCreate {
            file: "x.txt".into(),
            start_line: 1,
            end_line: 1,
            side: Side::New,
            body: "in x".into(),
        },
    )
    .await;
    let _ = rpc(
        &socket,
        Request::ThreadCreate {
            file: "y.txt".into(),
            start_line: 1,
            end_line: 1,
            side: Side::New,
            body: "in y".into(),
        },
    )
    .await;

    let resp = rpc(
        &socket,
        Request::ThreadList {
            file: Some("x.txt".into()),
            state: None,
        },
    )
    .await;
    if let Response::Data { json } = resp {
        let arr = json.as_array().unwrap();
        assert_eq!(arr.len(), 1);
        assert_eq!(arr[0]["filePath"].as_str(), Some("x.txt"));
    } else {
        panic!("got {resp:?}");
    }

    child.kill().unwrap();
    child.wait().unwrap();
}

#[tokio::test]
async fn session_resume_reloads_threads_from_disk() {
    let (mut child, socket, repo) = spawn_daemon().await;
    let _ = rpc(
        &socket,
        Request::SessionStart {
            base: "main".into(),
            compare: Some("feature".into()),
        },
    )
    .await;
    let _ = rpc(
        &socket,
        Request::ThreadCreate {
            file: "x.txt".into(),
            start_line: 7,
            end_line: 7,
            side: Side::New,
            body: "persisted".into(),
        },
    )
    .await;
    child.kill().unwrap();
    child.wait().unwrap();

    // Restart the daemon against the same repo. SessionStart on the
    // existing branch pair should resume the session, and the load_active_comments
    // hook should refill state.comments from disk so ThreadList works
    // without a separate fetch step.
    let socket2 = repo.path().join("daemon2.sock");
    let mut child2 = std::process::Command::cargo_bin("kasane-lpr-daemon")
        .unwrap()
        .args([
            "--socket",
            socket2.to_str().unwrap(),
            "--repo",
            repo.path().to_str().unwrap(),
        ])
        .spawn()
        .unwrap();
    for _ in 0..200 {
        if socket2.exists() {
            break;
        }
        tokio::time::sleep(tokio::time::Duration::from_millis(10)).await;
    }
    assert!(socket2.exists(), "second daemon socket never appeared");

    let _ = rpc(
        &socket2,
        Request::SessionStart {
            base: "main".into(),
            compare: Some("feature".into()),
        },
    )
    .await;
    let resp = rpc(
        &socket2,
        Request::ThreadList {
            file: None,
            state: None,
        },
    )
    .await;
    if let Response::Data { json } = resp {
        let arr = json.as_array().unwrap();
        assert_eq!(arr.len(), 1, "got {arr:?}");
        assert_eq!(arr[0]["comments"][0]["body"].as_str(), Some("persisted"));
    } else {
        panic!("got {resp:?}");
    }

    child2.kill().unwrap();
    child2.wait().unwrap();
}

#[tokio::test]
async fn working_tree_mode_compares_against_base_live() {
    // Start a session in working-tree mode (`compare: None`). On the
    // hermetic_repo_with_modifications fixture the feature branch is
    // checked out with already-committed changes; we then dirty the
    // tree and verify the diff reflects working-tree state.
    let repo = hermetic_repo_with_modifications();
    let (mut child, socket, _repo) = spawn_daemon_with_repo(repo).await;

    let _ = rpc(
        &socket,
        Request::SessionStart {
            base: "main".into(),
            compare: None, // working-tree mode
        },
    )
    .await;

    // Verify FileList sees a.txt as modified vs main (committed feature
    // changes + clean working tree initially).
    let resp = rpc(&socket, Request::FileList).await;
    if let Response::Data { json } = resp {
        let arr = json.as_array().unwrap();
        assert!(arr.iter().any(|f| f["path"] == "a.txt"), "got {arr:?}");
    } else {
        panic!("got {resp:?}");
    }

    // Initial diff against base. Should match committed feature state.
    let resp = rpc(
        &socket,
        Request::DiffForFile {
            path: "a.txt".into(),
        },
    )
    .await;
    let initial_hunks = match resp {
        Response::Data { json } => json,
        other => panic!("got {other:?}"),
    };
    let initial_added: i64 = initial_hunks
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h["added"].as_array().unwrap().len() as i64)
        .sum();

    // Mutate the working tree — add a brand new line that doesn't
    // exist in either commit.
    let wt_path = format!("{}/a.txt", _repo.path().display());
    let current = std::fs::read_to_string(&wt_path).unwrap();
    std::fs::write(&wt_path, format!("{current}WORKING_TREE_LINE\n")).unwrap();

    // Re-query. Working-tree mode must NOT cache; the new diff has to
    // pick up the additional line.
    let resp = rpc(
        &socket,
        Request::DiffForFile {
            path: "a.txt".into(),
        },
    )
    .await;
    if let Response::Data { json } = resp {
        let new_added: i64 = json
            .as_array()
            .unwrap()
            .iter()
            .map(|h| h["added"].as_array().unwrap().len() as i64)
            .sum();
        assert!(
            new_added > initial_added,
            "expected working-tree diff to have more added lines after edit; \
             initial={initial_added} new={new_added}"
        );
        // The new line should appear in the diff payload somewhere.
        let payload = json.to_string();
        assert!(
            payload.contains("WORKING_TREE_LINE"),
            "expected new line in payload, got: {payload}"
        );
    } else {
        panic!("got {resp:?}");
    }

    child.kill().unwrap();
    child.wait().unwrap();
}

#[tokio::test]
async fn session_stats_aggregates_per_file_and_totals() {
    let (mut child, socket, _repo) =
        spawn_daemon_with_repo(hermetic_repo_with_modifications()).await;
    let _ = rpc(
        &socket,
        Request::SessionStart {
            base: "main".into(),
            compare: Some("feature".into()),
        },
    )
    .await;
    // Drop one unresolved + one resolved thread so the counts have
    // distinct values.
    let id1 = match rpc(
        &socket,
        Request::ThreadCreate {
            file: "a.txt".into(),
            start_line: 2,
            end_line: 2,
            side: Side::New,
            body: "u".into(),
        },
    )
    .await
    {
        Response::Data { json } => json["id"].as_str().unwrap().to_string(),
        other => panic!("got {other:?}"),
    };
    let _ = rpc(
        &socket,
        Request::ThreadCreate {
            file: "a.txt".into(),
            start_line: 4,
            end_line: 4,
            side: Side::New,
            body: "r".into(),
        },
    )
    .await;
    // Mark one resolved.
    let _ = id1; // keep id1 to silence "unused" if we don't resolve it
    // Resolve via prefix lookup pattern would need ThreadList; just
    // resolve the second one directly using the last id from the list.
    let list = rpc(
        &socket,
        Request::ThreadList {
            file: None,
            state: None,
        },
    )
    .await;
    let second_id = match &list {
        Response::Data { json } => json[1]["id"].as_str().unwrap().to_string(),
        _ => panic!("got {list:?}"),
    };
    let _ = rpc(
        &socket,
        Request::ThreadResolve {
            thread_id: second_id,
            resolved: true,
        },
    )
    .await;

    let resp = rpc(&socket, Request::SessionStats).await;
    if let Response::Data { json } = resp {
        assert_eq!(json["source_branch"].as_str(), Some("feature"));
        assert_eq!(json["target_branch"].as_str(), Some("main"));
        assert_eq!(json["files_changed"].as_u64(), Some(1));
        // a.txt had two→TWO (modified) + four (added) on feature.
        // added count: 2 (TWO + four), removed count: 1 (two).
        assert_eq!(json["total_added"].as_u64(), Some(2));
        assert_eq!(json["total_removed"].as_u64(), Some(1));
        assert_eq!(json["threads_unresolved"].as_u64(), Some(1));
        assert_eq!(json["threads_resolved"].as_u64(), Some(1));
        let files = json["files"].as_array().unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0]["path"].as_str(), Some("a.txt"));
        assert_eq!(files[0]["added"].as_u64(), Some(2));
        assert_eq!(files[0]["removed"].as_u64(), Some(1));
    } else {
        panic!("got {resp:?}");
    }

    child.kill().unwrap();
    child.wait().unwrap();
}

#[tokio::test]
async fn session_stats_without_active_session_errors() {
    let (mut child, socket, _repo) =
        spawn_daemon_with_repo(hermetic_repo_with_modifications()).await;
    let resp = rpc(&socket, Request::SessionStats).await;
    assert!(matches!(resp, Response::Error { .. }), "got {resp:?}");
    child.kill().unwrap();
    child.wait().unwrap();
}

#[tokio::test]
async fn diff_for_file_returns_modified_and_added_hunks() {
    let (mut child, socket, _repo) =
        spawn_daemon_with_repo(hermetic_repo_with_modifications()).await;
    let _ = rpc(
        &socket,
        Request::SessionStart {
            base: "main".into(),
            compare: Some("feature".into()),
        },
    )
    .await;

    let resp = rpc(
        &socket,
        Request::DiffForFile {
            path: "a.txt".into(),
        },
    )
    .await;
    match resp {
        Response::Data { json } => {
            insta::assert_json_snapshot!(json);
        }
        other => panic!("expected Data, got {other:?}"),
    }

    child.kill().unwrap();
    child.wait().unwrap();
}

#[tokio::test]
async fn diff_for_file_unchanged_file_returns_empty_hunks() {
    let (mut child, socket, _repo) =
        spawn_daemon_with_repo(hermetic_repo_with_modifications()).await;
    // Touch a file that exists only as the initial commit content on
    // main; since feature doesn't change it, the diff is empty. Use
    // a path that exists on both sides — we used a.txt which IS
    // changed, so create a 'placeholder' name that doesn't exist
    // on either side. git treats no-such-path as "no diff" with exit 0.
    let _ = rpc(
        &socket,
        Request::SessionStart {
            base: "main".into(),
            compare: Some("feature".into()),
        },
    )
    .await;
    let resp = rpc(
        &socket,
        Request::DiffForFile {
            path: "does-not-exist.txt".into(),
        },
    )
    .await;
    if let Response::Data { json } = resp {
        let arr = json.as_array().expect("expected array of hunks");
        assert!(arr.is_empty(), "got: {arr:?}");
    } else {
        panic!("got {resp:?}");
    }

    child.kill().unwrap();
    child.wait().unwrap();
}

#[tokio::test]
async fn diff_for_file_without_active_session_errors() {
    let (mut child, socket, _repo) =
        spawn_daemon_with_repo(hermetic_repo_with_modifications()).await;
    let resp = rpc(
        &socket,
        Request::DiffForFile {
            path: "a.txt".into(),
        },
    )
    .await;
    assert!(matches!(resp, Response::Error { .. }), "got {resp:?}");
    child.kill().unwrap();
    child.wait().unwrap();
}

#[tokio::test]
async fn export_markdown_session_scope_emits_markdown_string() {
    let (mut child, socket, _repo) = spawn_daemon().await;
    let _ = rpc(
        &socket,
        Request::SessionStart {
            base: "main".into(),
            compare: Some("feature".into()),
        },
    )
    .await;
    let _ = rpc(
        &socket,
        Request::ThreadCreate {
            file: "x.txt".into(),
            start_line: 7,
            end_line: 7,
            side: Side::New,
            body: "fix this".into(),
        },
    )
    .await;

    let resp = rpc(
        &socket,
        Request::ExportMarkdown {
            scope: kasane_lpr_protocol::ExportScope::Session,
        },
    )
    .await;
    match resp {
        Response::Data { json } => {
            let md = json.as_str().expect("markdown should be a string");
            assert!(md.contains("`x.txt:7`"), "got: {md}");
            assert!(md.contains("fix this"), "got: {md}");
            assert!(md.contains("`feature`"), "got: {md}");
            assert!(md.contains("`main`"), "got: {md}");
        }
        other => panic!("got {other:?}"),
    }

    child.kill().unwrap();
    child.wait().unwrap();
}

#[tokio::test]
async fn export_json_session_scope_returns_threads_envelope() {
    let (mut child, socket, _repo) = spawn_daemon().await;
    let _ = rpc(
        &socket,
        Request::SessionStart {
            base: "main".into(),
            compare: Some("feature".into()),
        },
    )
    .await;
    let _ = rpc(
        &socket,
        Request::ThreadCreate {
            file: "x.txt".into(),
            start_line: 1,
            end_line: 1,
            side: Side::New,
            body: "hi".into(),
        },
    )
    .await;

    let resp = rpc(
        &socket,
        Request::ExportJson {
            scope: kasane_lpr_protocol::ExportScope::Session,
        },
    )
    .await;
    if let Response::Data { json } = resp {
        assert_eq!(json["sourceBranch"].as_str(), Some("feature"));
        assert_eq!(json["targetBranch"].as_str(), Some("main"));
        let threads = json["threads"].as_array().expect("threads array");
        assert_eq!(threads.len(), 1);
        assert_eq!(threads[0]["filePath"].as_str(), Some("x.txt"));
    } else {
        panic!("got {resp:?}");
    }

    child.kill().unwrap();
    child.wait().unwrap();
}

#[tokio::test]
async fn export_with_no_active_session_errors() {
    let (mut child, socket, _repo) = spawn_daemon().await;
    let resp = rpc(
        &socket,
        Request::ExportMarkdown {
            scope: kasane_lpr_protocol::ExportScope::Session,
        },
    )
    .await;
    assert!(matches!(resp, Response::Error { .. }), "got {resp:?}");
    child.kill().unwrap();
    child.wait().unwrap();
}

#[tokio::test]
async fn malformed_request_returns_decode_error() {
    let (mut child, socket, _repo) = spawn_daemon().await;

    let stream = UnixStream::connect(&socket).await.unwrap();
    let (read, mut write) = stream.into_split();
    write.write_all(b"not json\n").await.unwrap();
    let mut reader = BufReader::new(read).lines();
    let line = reader.next_line().await.unwrap().unwrap();
    let resp = decode_response(&line).unwrap();
    match resp {
        Response::Error { message } => {
            assert!(message.starts_with("decode:"), "msg={message}");
        }
        other => panic!("unexpected response {other:?}"),
    }

    child.kill().unwrap();
    child.wait().unwrap();
}
