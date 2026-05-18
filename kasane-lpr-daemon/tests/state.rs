use kasane_lpr_daemon::state::DaemonState;
use kasane_lpr_protocol::{Side, ThreadState};
use proptest::prelude::*;

fn fresh_state() -> DaemonState {
    let mut s = DaemonState::default();
    s.create_session("feature/foo".into(), "main".into(), Some("abc".into()), "def".into());
    s
}

#[test]
fn create_session_idempotent_per_branch_pair() {
    let mut s = DaemonState::default();
    let id1 = s
        .create_session("a".into(), "b".into(), Some("x".into()), "y".into())
        .id
        .clone();
    let id2 = s
        .create_session("a".into(), "b".into(), Some("x".into()), "y".into())
        .id
        .clone();
    assert_eq!(id1, id2);
    assert_eq!(s.registry.reviews.len(), 1);
}

#[test]
fn resolve_unknown_thread_errs() {
    let mut s = fresh_state();
    let r = s.resolve_thread("nonexistent", true);
    assert!(r.is_err());
}

#[test]
fn delete_thread_removes_it() {
    let mut s = fresh_state();
    let tid = s
        .create_thread(
            "src/foo.rs".into(),
            1,
            1,
            Side::New,
            "x".into(),
            "me".into(),
        )
        .unwrap()
        .id
        .clone();
    assert_eq!(s.comment_count(), 1);
    s.delete_thread(&tid).unwrap();
    assert_eq!(s.comment_count(), 0);
}

#[test]
fn resolve_is_idempotent() {
    let mut s = fresh_state();
    let tid = s
        .create_thread(
            "src/foo.rs".into(),
            1,
            1,
            Side::New,
            "x".into(),
            "me".into(),
        )
        .unwrap()
        .id
        .clone();
    s.resolve_thread(&tid, true).unwrap();
    s.resolve_thread(&tid, true).unwrap();
    let session_id = s.active().unwrap().id.clone();
    let thread = &s.comments[&session_id].threads[0];
    assert_eq!(thread.state, ThreadState::Resolved);
}

#[test]
fn mark_reviewed_no_dup() {
    let mut s = fresh_state();
    s.mark_reviewed("src/foo.rs".into(), true).unwrap();
    s.mark_reviewed("src/foo.rs".into(), true).unwrap();
    assert_eq!(s.active().unwrap().reviewed_files.len(), 1);
}

#[test]
fn delete_session_clears_active() {
    let mut s = fresh_state();
    let id = s.active().unwrap().id.clone();
    s.delete_session(&id).unwrap();
    assert!(s.active().is_none());
    assert_eq!(s.registry.reviews.len(), 0);
}

proptest! {
    #[test]
    fn comment_count_is_sum_of_thread_comments(
        bodies in proptest::collection::vec(any::<String>(), 0..20)
    ) {
        let mut s = fresh_state();
        for body in &bodies {
            s.create_thread(
                "src/foo.rs".into(), 1, 1, Side::New, body.clone(), "me".into()
            ).unwrap();
        }
        prop_assert_eq!(s.comment_count(), bodies.len());
    }
}
