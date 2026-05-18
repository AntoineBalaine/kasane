use kasane_lpr_daemon::git::{FileChange, FileChangeStatus, Git};
use std::process::Command;
use tempfile::tempdir;

/// Helper: deterministically sort by path so the snapshot is stable
/// regardless of git's internal ordering. The proptests on the parser
/// don't care about order; insta snapshots do.
fn sort_changes(mut changes: Vec<FileChange>) -> Vec<FileChange> {
    changes.sort_by(|a, b| a.path.cmp(&b.path));
    changes
}

/// Build a hermetic git repo for testing. Returns its root path.
fn hermetic_repo() -> tempfile::TempDir {
    let dir = tempdir().unwrap();
    let p = dir.path();

    let run = |args: &[&str]| Command::new("git").args(args).current_dir(p).output().unwrap();

    run(&["init", "-q", "-b", "main"]);
    run(&["config", "user.email", "test@example.com"]);
    run(&["config", "user.name", "Test"]);
    run(&["commit", "--allow-empty", "-m", "initial"]);

    std::fs::write(p.join("a.txt"), "alpha\n").unwrap();
    run(&["add", "a.txt"]);
    run(&["commit", "-m", "add a"]);

    run(&["checkout", "-q", "-b", "feature"]);
    std::fs::write(p.join("a.txt"), "alpha\nbeta\n").unwrap();
    std::fs::write(p.join("b.txt"), "gamma\n").unwrap();
    run(&["add", "a.txt", "b.txt"]);
    run(&["commit", "-m", "modify a, add b"]);

    dir
}

#[test]
fn diff_name_status_lists_files() {
    let repo = hermetic_repo();
    let git = Git::new(repo.path());
    let changes = git.diff_name_status("main", Some("feature")).unwrap();
    let mut paths: Vec<&String> = changes.iter().map(|c| &c.path).collect();
    paths.sort();
    assert_eq!(paths, vec!["a.txt", "b.txt"]);
    let a = changes.iter().find(|c| c.path == "a.txt").unwrap();
    let b = changes.iter().find(|c| c.path == "b.txt").unwrap();
    assert_eq!(a.status, FileChangeStatus::Modified);
    assert_eq!(b.status, FileChangeStatus::Added);
}

#[test]
fn show_file_returns_base_content() {
    let repo = hermetic_repo();
    let git = Git::new(repo.path());
    let base = git.show_file("main", "a.txt").unwrap();
    assert_eq!(base, "alpha\n");
}

#[test]
fn current_branch_works() {
    let repo = hermetic_repo();
    let git = Git::new(repo.path());
    assert_eq!(git.current_branch().unwrap(), "feature");
}

#[test]
fn list_branches_includes_both() {
    let repo = hermetic_repo();
    let git = Git::new(repo.path());
    let branches = git.list_branches().unwrap();
    assert!(branches.contains(&"main".to_string()));
    assert!(branches.contains(&"feature".to_string()));
}

// --- insta snapshots on the parsed shape ---

#[test]
fn snapshot_diff_name_status_parsed_shape() {
    let repo = hermetic_repo();
    let git = Git::new(repo.path());
    let changes = sort_changes(git.diff_name_status("main", Some("feature")).unwrap());
    insta::assert_debug_snapshot!(changes);
}

/// A second hermetic fixture with a rename + a delete to cover the
/// `R<score>\0old\0new` and `D\0path` entries through git's own
/// `--name-status -z` output.
fn hermetic_repo_with_rename_and_delete() -> tempfile::TempDir {
    let dir = tempdir().unwrap();
    let p = dir.path();
    let run = |args: &[&str]| Command::new("git").args(args).current_dir(p).output().unwrap();
    run(&["init", "-q", "-b", "main"]);
    run(&["config", "user.email", "t@t.com"]);
    run(&["config", "user.name", "T"]);
    run(&["commit", "--allow-empty", "-q", "-m", "initial"]);

    std::fs::write(p.join("keep.txt"), "k\n").unwrap();
    std::fs::write(p.join("removed.txt"), "r\n").unwrap();
    std::fs::write(p.join("rename-me.txt"), "long enough body to make rename detection trigger\n").unwrap();
    run(&["add", "."]);
    run(&["commit", "-q", "-m", "seed"]);

    run(&["checkout", "-q", "-b", "feature"]);
    run(&["rm", "-q", "removed.txt"]);
    run(&["mv", "rename-me.txt", "renamed.txt"]);
    run(&["add", "-A"]);
    run(&["commit", "-q", "-m", "rename + delete"]);

    dir
}

#[test]
fn snapshot_diff_name_status_with_rename_and_delete() {
    let repo = hermetic_repo_with_rename_and_delete();
    let git = Git::new(repo.path());
    let changes = sort_changes(git.diff_name_status("main", Some("feature")).unwrap());
    insta::assert_debug_snapshot!(changes);
}
