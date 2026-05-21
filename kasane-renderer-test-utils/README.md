# kasane-plugin-test-utils

Rust test harness for kasane wasm plugin renderers. Pull as a
dev-dependency; construct a `TestSession`, configure state, load
your wasm, drive it.

See `/tank/projects/kasane/docs/plans/kasane-plugin-test-utils.md`
for the full design.

## Quick start

In your plugin's Cargo.toml:

    [dev-dependencies]
    kasane-plugin-test-utils = { path = "/tank/projects/kasane/worktrees/kasane/kasane-plugin-test-utils" }
    insta = "1"

In `tests/render.rs`:

    use kasane_renderer_test_utils::{TestSession, dirty};

    #[test]
    fn renderer_emits_glyph_for_marked_line() {
        let mut session = TestSession::new();
        session.set_buffer_file_path("src/foo.rs");
        session.set_ui_option("my_plugin_marks", r#"[{"line":42}]"#);
        session.load_plugin(
            "../target/wasm32-wasip2/release/my_plugin.wasm",
            "kasane-plugin.kdl",
        ).unwrap();
        session.notify_state_changed(dirty::OPTIONS);
        let anns = session.collect_annotations(0..100);
        insta::assert_debug_snapshot!(anns);
    }
