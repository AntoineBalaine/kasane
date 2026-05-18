//! Renderer integration tests. Load the built wasm, set the
//! `kasane_lpr_threads` / `kasane_lpr_repo_root` ui_options to a
//! hand-crafted payload, assert `annotate` emits the expected glyphs
//! via insta snapshots.
//!
//! Build the renderer wasm before running these:
//!
//!     cargo build --release --target wasm32-wasip2 -p kasane-wasm-lpr

use kasane_plugin_test_utils::{TestSession, dirty};
use serde_json::json;

const RENDERER_WASM: &str =
    "../target/wasm32-wasip2/release/kasane_wasm_lpr.wasm";
const RENDERER_MANIFEST: &str = "kasane-plugin.kdl";

const REPO_ROOT: &str = "/repo";

fn session_with_threads(threads: serde_json::Value, buffer_path: &str) -> TestSession {
    let mut s = TestSession::new();
    s.set_ui_option("kasane_lpr_repo_root", REPO_ROOT);
    s.set_ui_option("kasane_lpr_threads", &threads.to_string());
    s.set_buffer_file_path(buffer_path);
    s.set_buffer_total_lines(20);
    s.load_plugin(RENDERER_WASM, RENDERER_MANIFEST).unwrap();
    s.notify_state_changed(dirty::OPTIONS);
    s
}

#[test]
fn unresolved_thread_emits_chat_glyph() {
    let mut session = session_with_threads(
        json!({
            "active_session": "s1",
            "threads_by_file": {
                "src/foo.rs": [{
                    "id": "t1",
                    "start_line": 5,
                    "end_line": 5,
                    "side": "new",
                    "state": "unresolved",
                    "body_preview": "look here",
                    "comment_count": 1
                }]
            }
        }),
        "/repo/src/foo.rs",
    );
    let anns = session.collect_annotations(0..10);
    insta::assert_debug_snapshot!(anns);
}

#[test]
fn resolved_thread_emits_check_glyph() {
    let mut session = session_with_threads(
        json!({
            "active_session": "s1",
            "threads_by_file": {
                "src/foo.rs": [{
                    "id": "t1",
                    "start_line": 5,
                    "end_line": 5,
                    "side": "new",
                    "state": "resolved",
                    "body_preview": "fixed",
                    "comment_count": 2
                }]
            }
        }),
        "/repo/src/foo.rs",
    );
    let anns = session.collect_annotations(0..10);
    insta::assert_debug_snapshot!(anns);
}

#[test]
fn no_threads_no_annotations() {
    let mut session = session_with_threads(
        json!({
            "active_session": "s1",
            "threads_by_file": {}
        }),
        "/repo/src/foo.rs",
    );
    let anns = session.collect_annotations(0..10);
    assert!(anns.is_empty(), "got {anns:?}");
}

#[test]
fn multiline_thread_marks_every_anchor_line() {
    // A thread anchored to lines 3-5 should glyph all three lines.
    let mut session = session_with_threads(
        json!({
            "active_session": "s1",
            "threads_by_file": {
                "src/foo.rs": [{
                    "id": "t1",
                    "start_line": 3,
                    "end_line": 5,
                    "side": "new",
                    "state": "unresolved",
                    "body_preview": "block comment",
                    "comment_count": 1
                }]
            }
        }),
        "/repo/src/foo.rs",
    );
    let anns = session.collect_annotations(0..10);
    let lines: Vec<usize> = anns.iter().map(|(l, _)| *l).collect();
    // 1-indexed lines 3..=5 map to 0-indexed 2..=4.
    assert_eq!(lines, vec![2, 3, 4]);
}

#[test]
fn unresolved_overrides_resolved_on_same_line() {
    // Mixed threads on the same line: the unresolved one wins, the
    // line shows the chat glyph rather than the check.
    let mut session = session_with_threads(
        json!({
            "active_session": "s1",
            "threads_by_file": {
                "src/foo.rs": [
                    { "id": "t1", "start_line": 5, "end_line": 5,
                      "side": "new", "state": "resolved",
                      "body_preview": "done", "comment_count": 1 },
                    { "id": "t2", "start_line": 5, "end_line": 5,
                      "side": "new", "state": "unresolved",
                      "body_preview": "wait", "comment_count": 1 },
                ]
            }
        }),
        "/repo/src/foo.rs",
    );
    let anns = session.collect_annotations(0..10);
    insta::assert_debug_snapshot!(anns);
}

#[test]
fn base_buffer_picks_old_side_threads() {
    // For *lpr-base:<rel>* scratch buffers, only OLD-side threads
    // should render — the NEW-side thread on the same file is hidden.
    let mut session = session_with_threads(
        json!({
            "active_session": "s1",
            "threads_by_file": {
                "src/foo.rs": [
                    { "id": "t1", "start_line": 3, "end_line": 3,
                      "side": "new", "state": "unresolved",
                      "body_preview": "new-side", "comment_count": 1 },
                    { "id": "t2", "start_line": 7, "end_line": 7,
                      "side": "old", "state": "unresolved",
                      "body_preview": "old-side", "comment_count": 1 },
                ]
            }
        }),
        "*lpr-base:src/foo.rs*",
    );
    let anns = session.collect_annotations(0..10);
    let lines: Vec<usize> = anns.iter().map(|(l, _)| *l).collect();
    // Only the OLD-side thread at 1-indexed line 7 → 0-indexed 6.
    assert_eq!(lines, vec![6]);
}

#[test]
fn unresolved_thread_emits_inline_preview() {
    let mut session = session_with_threads(
        json!({
            "active_session": "s1",
            "threads_by_file": {
                "src/foo.rs": [{
                    "id": "t1",
                    "start_line": 5,
                    "end_line": 5,
                    "side": "new",
                    "state": "unresolved",
                    "body_preview": "Consider extracting this to a helper",
                    "comment_count": 1
                }]
            }
        }),
        "/repo/src/foo.rs",
    );
    let directives = session.collect_display_directives();
    insta::assert_debug_snapshot!(directives);
}

#[test]
fn resolved_thread_does_not_emit_inline_preview() {
    // Resolved threads collapse — gutter check glyph only, no
    // virtual-row preview, so the buffer stays scannable.
    let mut session = session_with_threads(
        json!({
            "active_session": "s1",
            "threads_by_file": {
                "src/foo.rs": [{
                    "id": "t1",
                    "start_line": 5,
                    "end_line": 5,
                    "side": "new",
                    "state": "resolved",
                    "body_preview": "all addressed",
                    "comment_count": 2
                }]
            }
        }),
        "/repo/src/foo.rs",
    );
    let directives = session.collect_display_directives();
    assert!(directives.is_empty(), "got {directives:?}");
}

#[test]
fn multi_comment_thread_shows_count_in_preview() {
    let mut session = session_with_threads(
        json!({
            "active_session": "s1",
            "threads_by_file": {
                "src/foo.rs": [{
                    "id": "t1",
                    "start_line": 5,
                    "end_line": 5,
                    "side": "new",
                    "state": "unresolved",
                    "body_preview": "hot take",
                    "comment_count": 4
                }]
            }
        }),
        "/repo/src/foo.rs",
    );
    let directives = session.collect_display_directives();
    insta::assert_debug_snapshot!(directives);
}

#[test]
fn buffer_outside_repo_is_ignored() {
    // A buffer whose path doesn't start with repo_root (and isn't a
    // *lpr-base:* scratch) gets no annotations — the renderer simply
    // bails. Useful when the user opens a file outside the review
    // (e.g. their dotfiles) in the same kasane session.
    let mut session = session_with_threads(
        json!({
            "active_session": "s1",
            "threads_by_file": {
                "src/foo.rs": [{
                    "id": "t1", "start_line": 5, "end_line": 5,
                    "side": "new", "state": "unresolved",
                    "body_preview": "x", "comment_count": 1
                }]
            }
        }),
        "/elsewhere/foo.rs",
    );
    let anns = session.collect_annotations(0..10);
    assert!(anns.is_empty(), "got {anns:?}");
}
