//! Closes status.md item #7 (the long-deferred "Integration test for
//! git-diff inline view end-to-end").
//!
//! Scope of this test:
//! - Load the production git-diff wasm via the public TestSession API.
//! - Toggle the `kasane_git_diff_show_gutter` and
//!   `kasane_git_diff_show_inline` ui_options and confirm the plugin
//!   reads them through its state binds (no panic, render pipeline
//!   produces valid output).
//! - Confirm the plugin's pub/sub `git.diff.marks` topic publishes
//!   even when no marks have been computed yet (empty payload).
//!
//! What this DOES NOT test (deferred):
//! - Annotation/display emission for actual diff content. git-diff's
//!   marks are populated by an internal `git diff -U0` subprocess via
//!   Command::SpawnProcess — TestSession doesn't currently support
//!   driving SpawnProcess + capturing stdout + delivering the IO
//!   event back. Adding that to TestSession is a separate piece of
//!   harness work; until then the "with real diff output" assertion
//!   stays a tmux-driven integration test.

use kasane_plugin_test_utils::{TestSession, dirty};

const WASM: &str = "/tank/projects/kasane/plugins/git-diff/target/wasm32-wasip2/release/kasane_wasm_git_diff.wasm";
const KDL: &str = "/tank/projects/kasane/plugins/git-diff/kasane-plugin.kdl";

fn fresh_session() -> TestSession {
    let mut s = TestSession::new();
    s.set_buffer_file_path("/tmp/test-file");
    s.load_plugin(WASM, KDL).unwrap();
    s
}

#[test]
fn loads_without_panic() {
    let _ = fresh_session();
}

#[test]
fn gutter_off_yields_no_annotations() {
    let mut session = fresh_session();
    // Default state: no marks, no toggle. annotate should return None
    // for every line.
    session.notify_state_changed(dirty::ALL);
    let anns = session.collect_annotations(0..50);
    assert!(anns.is_empty(), "no marks → no annotations");
}

#[test]
fn gutter_toggle_state_change_runs_cleanly() {
    let mut session = fresh_session();
    // Toggle on; the bind should fire on OPTIONS dirty.
    session.set_ui_option("kasane_git_diff_show_gutter", "true");
    session.notify_state_changed(dirty::OPTIONS);
    // Still no marks → still no annotations. Test point is that the
    // option-flip path doesn't panic and returns a clean Vec.
    let anns = session.collect_annotations(0..10);
    assert!(anns.is_empty());

    // Toggle off again; same expectation.
    session.set_ui_option("kasane_git_diff_show_gutter", "false");
    session.notify_state_changed(dirty::OPTIONS);
    let anns = session.collect_annotations(0..10);
    assert!(anns.is_empty());
}

#[test]
fn inline_toggle_state_change_runs_cleanly() {
    let mut session = fresh_session();
    session.set_ui_option("kasane_git_diff_show_inline", "true");
    session.notify_state_changed(dirty::OPTIONS);
    // No marks → no display directives.
    let directives = session.collect_display_directives();
    assert!(directives.is_empty());
}

#[test]
fn publishes_empty_marks_topic() {
    let mut session = fresh_session();
    session.notify_state_changed(dirty::ALL);
    let value = session.publish_value("git.diff.marks");
    assert!(
        value.is_some(),
        "git-diff publishes git.diff.marks unconditionally (empty payload when no marks)"
    );
}
