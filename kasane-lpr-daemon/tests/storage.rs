use chrono::{TimeZone, Utc};
use kasane_lpr_daemon::model::{
    CommentsFile, LocalPr, LocalPrRegistry, ReviewComment, ReviewThread,
};
use kasane_lpr_daemon::storage::Storage;
use kasane_lpr_protocol::{Side, ThreadState};
use proptest::prelude::*;
use std::fs;
use tempfile::tempdir;

fn pr() -> LocalPr {
    LocalPr {
        id: "session-1".into(),
        source_branch: "feature/foo".into(),
        target_branch: "main".into(),
        source_commit: Some("abc1234".into()),
        target_commit: "def5678".into(),
        created_at: Utc::now(),
        reviewed_files: vec![],
    }
}

#[test]
fn registry_roundtrip() {
    let dir = tempdir().unwrap();
    let storage = Storage::new(dir.path());
    let reg = LocalPrRegistry {
        version: 1,
        reviews: vec![pr()],
        active_review_id: Some("session-1".into()),
    };
    storage.save_registry(&reg).unwrap();
    let loaded = storage.load_registry().unwrap();
    assert_eq!(loaded, reg);
}

#[test]
fn comments_roundtrip() {
    let dir = tempdir().unwrap();
    let storage = Storage::new(dir.path());
    let pr = pr();
    let comments = CommentsFile {
        version: 1,
        source_branch: pr.source_branch.clone(),
        target_branch: pr.target_branch.clone(),
        source_commit: pr.source_commit.clone(),
        target_commit: pr.target_commit.clone(),
        threads: vec![ReviewThread {
            id: "t1".into(),
            file_path: "src/foo.rs".into(),
            start_line: 42,
            end_line: 42,
            side: Side::New,
            state: ThreadState::Unresolved,
            comments: vec![ReviewComment {
                id: "c1".into(),
                body: "look here".into(),
                author: "test".into(),
                timestamp: Utc::now(),
            }],
        }],
    };
    storage.save_comments(&pr, &comments).unwrap();
    let loaded = storage.load_comments(&pr).unwrap().unwrap();
    assert_eq!(loaded, comments);
}

#[test]
fn vscode_compat_fixture_loads() {
    // Place the fixture file where storage expects it for the canonical
    // branch pair (`feature/foo` → `main`, dir name `feature-foo_main`).
    let dir = tempdir().unwrap();
    let storage = Storage::new(dir.path());
    let pr = pr();
    let session_dir = dir.path().join(".kasane/local-reviews/feature-foo_main");
    fs::create_dir_all(&session_dir).unwrap();
    fs::copy(
        "tests/fixtures/comments_v1.json",
        session_dir.join("comments.json"),
    )
    .unwrap();

    let loaded = storage.load_comments(&pr).unwrap().unwrap();
    assert_eq!(loaded.threads.len(), 1);
    assert_eq!(loaded.threads[0].file_path, "src/foo.rs");
    assert_eq!(
        loaded.threads[0].comments[0].body,
        "Consider extracting this to a helper"
    );
}

#[test]
fn empty_registry_when_missing() {
    let dir = tempdir().unwrap();
    let storage = Storage::new(dir.path());
    let reg = storage.load_registry().unwrap();
    assert!(reg.reviews.is_empty());
}

// --- proptest: save+load is identity on randomized registries ---

fn arb_pr() -> impl Strategy<Value = LocalPr> {
    // Branch names without slashes (the dirname-replace logic for slashes
    // is exercised in example tests; the proptest covers the
    // serialization roundtrip property, not the path-mangling property).
    let branch = "[a-z][a-z0-9-]{0,15}";
    let id = "[a-z0-9-]{1,20}";
    let sha = "[a-f0-9]{7,40}";
    (
        id,
        branch,
        branch,
        sha,
        sha,
        proptest::collection::vec("[a-z][a-z0-9./-]{0,30}", 0..5),
    )
        .prop_map(|(id, src, tgt, src_c, tgt_c, files)| LocalPr {
            id: id.to_string(),
            source_branch: src.to_string(),
            target_branch: tgt.to_string(),
            source_commit: Some(src_c.to_string()),
            target_commit: tgt_c.to_string(),
            // Fixed timestamp — DateTime<Utc> roundtrips exactly via
            // RFC3339 serde, but generating arbitrary timestamps is
            // pointless for the property under test (save+load identity).
            created_at: Utc.with_ymd_and_hms(2026, 5, 15, 12, 0, 0).unwrap(),
            reviewed_files: files,
        })
}

fn arb_registry() -> impl Strategy<Value = LocalPrRegistry> {
    proptest::collection::vec(arb_pr(), 0..5).prop_map(|reviews| {
        let active = reviews.first().map(|r| r.id.clone());
        LocalPrRegistry {
            version: 1,
            reviews,
            active_review_id: active,
        }
    })
}

fn arb_comment() -> impl Strategy<Value = ReviewComment> {
    (
        "[a-z0-9-]{1,20}",
        ".{0,200}",
        "[a-z][a-z0-9._-]{0,30}",
    )
        .prop_map(|(id, body, author)| ReviewComment {
            id,
            body,
            author,
            timestamp: Utc.with_ymd_and_hms(2026, 5, 15, 12, 0, 0).unwrap(),
        })
}

fn arb_thread() -> impl Strategy<Value = ReviewThread> {
    (
        "[a-z0-9-]{1,20}",
        "[a-z][a-z0-9./-]{1,40}",
        any::<u32>(),
        any::<u32>(),
        prop_oneof![Just(Side::Old), Just(Side::New)],
        prop_oneof![Just(ThreadState::Resolved), Just(ThreadState::Unresolved)],
        proptest::collection::vec(arb_comment(), 1..4),
    )
        .prop_map(|(id, file, sl, el, side, state, comments)| ReviewThread {
            id,
            file_path: file,
            start_line: sl,
            end_line: el,
            side,
            state,
            comments,
        })
}

fn arb_comments_file(branch: &str) -> impl Strategy<Value = CommentsFile> + '_ {
    proptest::collection::vec(arb_thread(), 0..6).prop_map(move |threads| CommentsFile {
        version: 1,
        source_branch: branch.to_string(),
        target_branch: "main".to_string(),
        source_commit: Some("abc1234".to_string()),
        target_commit: "def5678".to_string(),
        threads,
    })
}

proptest! {
    #[test]
    fn registry_save_load_is_identity(reg in arb_registry()) {
        let dir = tempdir().unwrap();
        let storage = Storage::new(dir.path());
        storage.save_registry(&reg).unwrap();
        let loaded = storage.load_registry().unwrap();
        prop_assert_eq!(loaded, reg);
    }

    #[test]
    fn comments_save_load_is_identity(
        pr in arb_pr(),
        comments in arb_comments_file("feat"),
    ) {
        let dir = tempdir().unwrap();
        let storage = Storage::new(dir.path());
        storage.save_comments(&pr, &comments).unwrap();
        let loaded = storage.load_comments(&pr).unwrap().unwrap();
        prop_assert_eq!(loaded, comments);
    }
}

#[test]
fn delete_session_removes_dir() {
    let dir = tempdir().unwrap();
    let storage = Storage::new(dir.path());
    let pr = pr();
    let comments = CommentsFile {
        version: 1,
        source_branch: pr.source_branch.clone(),
        target_branch: pr.target_branch.clone(),
        source_commit: pr.source_commit.clone(),
        target_commit: pr.target_commit.clone(),
        threads: vec![],
    };
    storage.save_comments(&pr, &comments).unwrap();
    assert!(storage.comments_path(&pr).exists());
    storage.delete_session(&pr).unwrap();
    assert!(!storage.comments_path(&pr).exists());
}
