use kasane_renderer_test_utils::TestSession;

const CURSOR_LINE_WASM: &str = "../kasane-wasm/fixtures/cursor-line.wasm";
const CURSOR_LINE_KDL: &str = "../kasane-wasm/fixtures/cursor-line.kdl";

#[test]
fn load_a_known_fixture_wasm() {
    let mut session = TestSession::new();
    session.load_plugin(CURSOR_LINE_WASM, CURSOR_LINE_KDL).unwrap();
    // No assertion on outputs; load succeeding is the test. Drive
    // methods exercise this in subsequent steps.
}

#[test]
fn load_replaces_previous_load() {
    let mut session = TestSession::new();
    session.load_plugin(CURSOR_LINE_WASM, CURSOR_LINE_KDL).unwrap();
    // Loading a second time should not error.
    session.load_plugin(CURSOR_LINE_WASM, CURSOR_LINE_KDL).unwrap();
}

#[test]
fn missing_wasm_path_errors() {
    let mut session = TestSession::new();
    match session.load_plugin("/nonexistent/wasm", CURSOR_LINE_KDL) {
        Ok(_) => panic!("expected error"),
        Err(err) => {
            let msg = format!("{err:#}");
            assert!(msg.contains("read wasm"), "msg={msg}");
        }
    }
}

#[test]
fn missing_manifest_errors() {
    let mut session = TestSession::new();
    match session.load_plugin(CURSOR_LINE_WASM, "/nonexistent/manifest") {
        Ok(_) => panic!("expected error"),
        Err(err) => {
            let msg = format!("{err:#}");
            assert!(msg.contains("read manifest"), "msg={msg}");
        }
    }
}
