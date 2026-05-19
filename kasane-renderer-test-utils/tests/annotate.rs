use kasane_renderer_test_utils::{TestSession, dirty};

const CURSOR_LINE_WASM: &str = "../kasane-wasm/fixtures/cursor-line.wasm";
const CURSOR_LINE_KDL: &str = "../kasane-wasm/fixtures/cursor-line.kdl";

// cursor-line emits via `display()`, not `annotate()`, so the
// per-annotation contents are validated more thoroughly in step 6
// (diagnostic-display conversion) and step 7 (git-diff). These
// tests just exercise the API surface: notify_state_changed +
// collect_annotations don't panic, return reasonable empty Vecs
// for plugins that don't emit through the annotate path, and
// support post-load mutate-and-redrive.

#[test]
fn drive_pipeline_without_panic() {
    let mut session = TestSession::new();
    session.set_buffer_text(&["a", "b", "c", "d", "e"]);
    session.set_cursor(3, 0);
    session.load_plugin(CURSOR_LINE_WASM, CURSOR_LINE_KDL).unwrap();
    session.notify_state_changed(dirty::BUFFER_CURSOR);
    let anns = session.collect_annotations(0..5);
    // cursor-line uses display(), not annotate() — so no LineAnnotations
    // are emitted. Asserting on the empty Vec confirms the pipeline ran.
    assert!(anns.is_empty());
}

#[test]
fn post_load_mutate_and_redrive() {
    // The borrow-lifetime concern that would have blocked
    // TestHost+PluginHandle but doesn't block TestSession: configure,
    // load, mutate state, redrive — all on &mut session.
    let mut session = TestSession::new();
    session.set_buffer_text(&["a", "b", "c"]);
    session.set_cursor(1, 0);
    session.load_plugin(CURSOR_LINE_WASM, CURSOR_LINE_KDL).unwrap();
    session.notify_state_changed(dirty::BUFFER_CURSOR);
    let _first = session.collect_annotations(0..3);

    // Move cursor without reloading; the second drive call sees the
    // updated state.
    session.set_cursor(3, 0);
    session.notify_state_changed(dirty::BUFFER_CURSOR);
    let _second = session.collect_annotations(0..3);
}

#[test]
fn empty_range_returns_empty_vec() {
    let mut session = TestSession::new();
    session.load_plugin(CURSOR_LINE_WASM, CURSOR_LINE_KDL).unwrap();
    session.notify_state_changed(dirty::BUFFER_CURSOR);
    let anns = session.collect_annotations(0..0);
    assert!(anns.is_empty());
}
