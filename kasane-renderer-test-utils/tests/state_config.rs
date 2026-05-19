use kasane_renderer_test_utils::TestSession;

#[test]
fn fluent_chaining_compiles() {
    // Smoke: builder methods chain cleanly. End-to-end exercise lands
    // in subsequent steps once load_plugin + drive methods exist.
    let mut s = TestSession::new();
    s.set_ui_option("k", "v")
        .set_buffer_file_path("src/foo.rs")
        .set_buffer_text(&["a", "b"])
        .set_cursor(1, 0)
        .set_window_top(0)
        .set_buffer_total_lines(2);
}

#[test]
fn default_constructible() {
    let _s: TestSession = Default::default();
}
