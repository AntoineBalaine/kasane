//! Diff renderer integration tests. Load the built wasm, set the
//! `kasane_lpr_diff_hunks` + `kasane_lpr_repo_root` ui_options to a
//! hand-crafted hunk dict, assert annotate emits the expected glyphs
//! and display emits the expected InsertAfter rows.
//!
//! Build the wasm before running:
//!
//!     cargo build --release --target wasm32-wasip2 -p kasane-wasm-lpr-diff

use kasane_plugin_test_utils::{TestSession, dirty};
use serde_json::json;

const WASM: &str =
    "../target/wasm32-wasip2/release/kasane_wasm_lpr_diff.wasm";
const MANIFEST: &str = "kasane-plugin.kdl";
const REPO_ROOT: &str = "/repo";

fn session_for(hunks: serde_json::Value, buffer_path: &str) -> TestSession {
    let mut s = TestSession::new();
    s.set_ui_option("kasane_lpr_repo_root", REPO_ROOT);
    s.set_ui_option("kasane_lpr_diff_hunks", &hunks.to_string());
    s.set_buffer_file_path(buffer_path);
    s.set_buffer_total_lines(20);
    s.load_plugin(WASM, MANIFEST).unwrap();
    s.notify_state_changed(dirty::OPTIONS);
    s
}

#[test]
fn modified_line_emits_tilde_glyph_and_inline_removed_row() {
    let mut session = session_for(
        json!({
            "src/a.txt": [{
                "new_start": 2, "new_count": 1,
                "removed": ["two"], "added": ["TWO"]
            }]
        }),
        "/repo/src/a.txt",
    );
    let anns = session.collect_annotations(0..10);
    insta::assert_debug_snapshot!("modified_line_anns", anns);
    let directives = session.collect_display_directives();
    insta::assert_debug_snapshot!("modified_line_display", directives);
}

#[test]
fn pure_addition_emits_plus_glyph_no_inline_row() {
    let mut session = session_for(
        json!({
            "src/a.txt": [{
                "new_start": 5, "new_count": 2,
                "removed": [], "added": ["new1", "new2"]
            }]
        }),
        "/repo/src/a.txt",
    );
    let anns = session.collect_annotations(0..10);
    // 1-indexed lines 5..=6 → 0-indexed 4..=5.
    let lines: Vec<usize> = anns.iter().map(|(l, _)| *l).collect();
    assert_eq!(lines, vec![4, 5]);
    let directives = session.collect_display_directives();
    assert!(directives.is_empty(), "got: {directives:?}");
}

#[test]
fn pure_deletion_emits_deletion_marker_and_inline_rows() {
    // Pure deletion: -3,2 +2,0 — two lines deleted between NEW lines.
    let mut session = session_for(
        json!({
            "src/a.txt": [{
                "new_start": 2, "new_count": 0,
                "removed": ["gone1", "gone2"], "added": []
            }]
        }),
        "/repo/src/a.txt",
    );
    let anns = session.collect_annotations(0..10);
    insta::assert_debug_snapshot!("pure_deletion_anns", anns);
    let directives = session.collect_display_directives();
    insta::assert_debug_snapshot!("pure_deletion_display", directives);
}

#[test]
fn mixed_hunk_modified_first_then_added() {
    // -A / +B / +C / +D — one line replaced, two appended.
    let mut session = session_for(
        json!({
            "src/a.txt": [{
                "new_start": 10, "new_count": 3,
                "removed": ["A"], "added": ["B", "C", "D"]
            }]
        }),
        "/repo/src/a.txt",
    );
    let anns = session.collect_annotations(0..15);
    insta::assert_debug_snapshot!("mixed_hunk_anns", anns);
}

#[test]
fn buffer_outside_repo_renders_nothing() {
    let mut session = session_for(
        json!({
            "src/a.txt": [{
                "new_start": 2, "new_count": 1,
                "removed": ["two"], "added": ["TWO"]
            }]
        }),
        "/elsewhere/a.txt",
    );
    assert!(session.collect_annotations(0..10).is_empty());
    assert!(session.collect_display_directives().is_empty());
}

#[test]
fn unrelated_file_in_payload_renders_nothing() {
    // Payload has hunks for src/a.txt, but the buffer is src/b.txt.
    let mut session = session_for(
        json!({
            "src/a.txt": [{
                "new_start": 2, "new_count": 1,
                "removed": ["x"], "added": ["X"]
            }]
        }),
        "/repo/src/b.txt",
    );
    assert!(session.collect_annotations(0..10).is_empty());
    assert!(session.collect_display_directives().is_empty());
}

#[test]
fn empty_payload_renders_nothing() {
    let mut session = session_for(json!({}), "/repo/src/a.txt");
    assert!(session.collect_annotations(0..10).is_empty());
    assert!(session.collect_display_directives().is_empty());
}
