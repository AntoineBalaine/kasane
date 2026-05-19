use kasane_renderer_test_utils::{TestSession, dirty};

const CURSOR_LINE_WASM: &str = "../kasane-wasm/fixtures/cursor-line.wasm";
const CURSOR_LINE_KDL: &str = "../kasane-wasm/fixtures/cursor-line.kdl";

// Validates that the display + pub/sub method surface drives
// without panicking. End-to-end emission validation lands in
// step 6 (diagnostic-display) and step 7 (git-diff).

#[test]
fn collect_display_directives_works() {
    let mut session = TestSession::new();
    session.set_buffer_text(&["a", "b", "c"]);
    session.set_cursor(2, 0);
    session.load_plugin(CURSOR_LINE_WASM, CURSOR_LINE_KDL).unwrap();
    // cursor-line's `active_line` bind triggers on BUFFER_CONTENT |
    // BUFFER_CURSOR; pass ALL to be safe.
    session.notify_state_changed(dirty::ALL);
    let directives = session.collect_display_directives();
    // cursor-line emits a style_line directive on the cursor row.
    // Just confirm it returns at least one.
    assert!(
        !directives.is_empty(),
        "cursor-line should emit at least one display directive"
    );
}

#[test]
fn publish_value_returns_none_when_plugin_has_no_publishers() {
    let mut session = TestSession::new();
    session.load_plugin(CURSOR_LINE_WASM, CURSOR_LINE_KDL).unwrap();
    let value = session.publish_value("anything");
    assert!(value.is_none(), "cursor-line has no publishers");
}

#[test]
fn deliver_subscription_with_unsubscribed_topic_no_panic() {
    let mut session = TestSession::new();
    session.load_plugin(CURSOR_LINE_WASM, CURSOR_LINE_KDL).unwrap();
    // cursor-line subscribes to nothing; delivering values for an
    // arbitrary topic should be a no-op rather than a panic.
    session.deliver_subscription("anything", vec![]);
}
