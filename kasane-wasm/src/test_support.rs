//! Public test support for plugin authors.
//!
//! Exposes a small set of helpers — `AppStateBuilder`,
//! `AnnotateContext::default_for_test()`, `WasmPluginLoader::load_from_path`
//! (the last lives on the loader itself in lib.rs) — so external plugins
//! can write proper Rust unit tests for their wasm renderers via the
//! `kasane-plugin-test-utils` crate without touching wasmtime or
//! kasane-core internals directly.
//!
//! See `docs/plans/kasane-plugin-test-utils.md` for the design.

use std::sync::Arc;

use kasane_core::plugin::AnnotateContext;
use kasane_core::protocol::{Atom, Coord};
use kasane_core::state::AppState;

// ---------------------------------------------------------------------------
// AppStateBuilder
// ---------------------------------------------------------------------------

/// Mutable builder for an `AppState` configured to drive plugin tests.
///
/// Methods take `&mut self` and return `&mut Self` so the builder can
/// be chained AND embedded as a field in another struct (the
/// `TestSession` in `kasane-plugin-test-utils`) — owned-self builders
/// don't compose well as struct fields.
///
/// `build()` takes `&self` (not consuming) so the same builder can
/// produce a fresh `AppState` per drive call without resetting.
#[derive(Debug, Default)]
pub struct AppStateBuilder {
    ui_options: std::collections::HashMap<String, String>,
    buffer_text: Vec<String>,
    cursor: Option<(u32, u32)>,
}

impl AppStateBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    /// Set a `kasane_*` ui_option key=value. Equivalent to the user
    /// running `:set-option -add window ui_options "<key>=<value>"`.
    pub fn ui_option(&mut self, key: &str, value: &str) -> &mut Self {
        self.ui_options.insert(key.to_string(), value.to_string());
        self
    }

    /// Convenience: set the focused buffer's file path. Sets the
    /// `kasane_buffile` ui_option (which is what
    /// `host_state::get_buffer_file_path()` reads on the plugin side).
    pub fn buffer_file_path(&mut self, path: &str) -> &mut Self {
        self.ui_option("kasane_buffile", path)
    }

    /// Set the buffer text. Each `&str` is one line (no trailing newline).
    /// Plain default-styled atoms; sufficient for plugins that only care
    /// about the line text and not styling.
    pub fn buffer_text(&mut self, lines: &[&str]) -> &mut Self {
        self.buffer_text = lines.iter().map(|s| s.to_string()).collect();
        self
    }

    /// Set cursor position (1-indexed line, 0-indexed column to match
    /// kakoune's draw protocol).
    pub fn cursor(&mut self, line: u32, col: u32) -> &mut Self {
        self.cursor = Some((line, col));
        self
    }

    /// Set the 0-indexed buffer line at the top of the visible window.
    /// Sets the `kasane_window_range` ui_option in the format kakoune
    /// emits: `<line> <col> <rows> <cols>`. Only the first integer
    /// (line) is read by `host_state::get_window_top_line()`.
    pub fn window_top(&mut self, line: u32) -> &mut Self {
        // Default rows/cols are mostly unused by plugins; pick sane values.
        self.ui_option(
            "kasane_window_range",
            &format!("{} 0 50 80", line),
        )
    }

    /// Set the total line count of the focused buffer (for the
    /// `kasane_buf_line_count` ui_option, read by
    /// `host_state::get_buffer_total_lines()`).
    pub fn buffer_total_lines(&mut self, n: u32) -> &mut Self {
        self.ui_option("kasane_buf_line_count", &n.to_string())
    }

    /// Build a fresh `AppState` from the current builder values. Does
    /// NOT consume the builder; subsequent `build()` calls produce
    /// equivalent (cloned-data) states.
    pub fn build(&self) -> AppState {
        let mut state = AppState::default();
        for (k, v) in &self.ui_options {
            state.observed.ui_options.insert(k.clone(), v.clone());
        }
        if !self.buffer_text.is_empty() {
            let lines: Vec<Vec<Atom>> = self
                .buffer_text
                .iter()
                .map(|line| vec![Atom::plain(line.clone())])
                .collect();
            state.observed.lines = Arc::new(lines);
        }
        if let Some((line, column)) = self.cursor {
            state.observed.cursor_pos = Coord {
                line: line as i32,
                column: column as i32,
            };
        }
        state
    }
}

// ---------------------------------------------------------------------------
// AnnotateContext default
// ---------------------------------------------------------------------------

/// Build an `AnnotateContext` with sensible defaults for plugin tests.
/// `line_width: 80`, `gutter_width: 2`, focused pane, no display map,
/// no surface ID, `window_top: 0` (use `AppStateBuilder::window_top`
/// to override the buffer-side window_top — this default just reflects
/// the context shape, not the actual scroll position).
pub fn default_annotate_context() -> AnnotateContext {
    AnnotateContext {
        line_width: 80,
        gutter_width: 2,
        display_map: None,
        pane_surface_id: None,
        pane_focused: true,
        window_top: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builder_sets_ui_option() {
        let mut b = AppStateBuilder::new();
        b.ui_option("k", "v");
        let state = b.build();
        assert_eq!(state.observed.ui_options.get("k"), Some(&"v".to_string()));
    }

    #[test]
    fn builder_sets_buffer_text_and_cursor() {
        let mut b = AppStateBuilder::new();
        b.buffer_text(&["alpha", "beta", "gamma"]).cursor(2, 0);
        let state = b.build();
        assert_eq!(state.observed.lines.len(), 3);
        assert_eq!(state.observed.lines[1][0].contents.as_str(), "beta");
        assert_eq!(state.observed.cursor_pos.line, 2);
    }

    #[test]
    fn builder_buffer_file_path_sets_kasane_buffile() {
        let mut b = AppStateBuilder::new();
        b.buffer_file_path("/tmp/foo.rs");
        let state = b.build();
        assert_eq!(
            state.observed.ui_options.get("kasane_buffile"),
            Some(&"/tmp/foo.rs".to_string())
        );
    }

    #[test]
    fn builder_window_top_sets_window_range() {
        let mut b = AppStateBuilder::new();
        b.window_top(20);
        let state = b.build();
        let raw = state.observed.ui_options.get("kasane_window_range").unwrap();
        assert!(raw.starts_with("20 "));
    }

    #[test]
    fn build_can_be_called_multiple_times() {
        let mut b = AppStateBuilder::new();
        b.ui_option("k", "v");
        let s1 = b.build();
        let s2 = b.build();
        assert_eq!(
            s1.observed.ui_options.get("k"),
            s2.observed.ui_options.get("k"),
        );
    }

    #[test]
    fn default_annotate_context_is_focused_with_default_dims() {
        let ctx = default_annotate_context();
        assert_eq!(ctx.line_width, 80);
        assert_eq!(ctx.gutter_width, 2);
        assert!(ctx.pane_focused);
        assert_eq!(ctx.window_top, 0);
    }
}
