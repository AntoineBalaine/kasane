//! TestSession — single-owner test harness for wasm plugin renderers.
//!
//! State configuration, plugin loading, and drive methods all hang
//! off the same struct. No two-object dance, no borrow-lifetime
//! conflicts: tests can mutate state, load a plugin, drive it,
//! re-mutate state, drive again, all on `&mut session`.

use std::ops::Range;
use std::path::Path;

use anyhow::Result;
use kasane_core::plugin::capability_traits::{DisplayTransform, PubSubMember};
use kasane_core::plugin::{
    AppView, ChannelValue, DisplayDirective, Effects, LineAnnotation,
    PluginBackend, PluginId, TopicBus, TopicId,
};
use kasane_core::state::DirtyFlags;
use kasane_wasm::test_support::{AppStateBuilder, default_annotate_context};
use kasane_wasm::{WasmPlugin, WasmPluginLoader};

pub struct TestSession {
    state_builder: AppStateBuilder,
    loader: WasmPluginLoader,
    plugin: Option<WasmPlugin>,
}

impl TestSession {
    pub fn new() -> Self {
        Self {
            state_builder: AppStateBuilder::new(),
            loader: WasmPluginLoader::new().expect("create WasmPluginLoader"),
            plugin: None,
        }
    }

    /// Load a wasm plugin from disk and store it on the session.
    /// Subsequent drive calls dispatch into this plugin. Loading
    /// twice replaces the previous load.
    pub fn load_plugin(
        &mut self,
        wasm_path: impl AsRef<Path>,
        manifest_path: impl AsRef<Path>,
    ) -> Result<&mut Self> {
        let plugin = self.loader.load_from_path(wasm_path, manifest_path)?;
        self.plugin = Some(plugin);
        Ok(self)
    }

    /// Internal: get the loaded plugin. Panics with a clear message
    /// if `load_plugin` hasn't been called yet — a configuration error
    /// in the test, not a runtime concern worth typing.
    fn plugin_mut(&mut self) -> &mut WasmPlugin {
        self.plugin
            .as_mut()
            .expect("call load_plugin before driving the session")
    }

    /// Direct access to the underlying `WasmPlugin` for cases the
    /// drive helpers don't cover. Escape hatch.
    pub fn raw_plugin(&mut self) -> &mut WasmPlugin {
        self.plugin_mut()
    }

    // --- Drive methods. Build a fresh AppState from the current
    // builder values, wrap in an AppView, dispatch into the loaded
    // plugin, return the result. ---

    /// Fire `on_state_changed_effects` on the loaded plugin with the
    /// given dirty flags (use the constants from the crate-level
    /// `dirty` module). Returns the `Effects` the plugin emitted.
    pub fn notify_state_changed(&mut self, flags: u16) -> Effects {
        let state = self.state_builder.build();
        let view = AppView::new(&state);
        let host_flags = DirtyFlags::from_bits_truncate(flags);
        self.plugin_mut().on_state_changed_effects(&view, host_flags)
    }

    /// Drive `annotate(line, ctx)` over the half-open range of
    /// 0-indexed buffer lines and collect the annotations emitted.
    /// Returns `(line, annotation)` pairs in order. Lines for which
    /// the plugin returned `None` are omitted from the output.
    pub fn collect_annotations(
        &mut self,
        lines: Range<usize>,
    ) -> Vec<(usize, LineAnnotation)> {
        let state = self.state_builder.build();
        let view = AppView::new(&state);
        let ctx = default_annotate_context();
        let plugin = self.plugin_mut();
        let mut out = vec![];
        for line in lines {
            if let Some(ann) = plugin.annotate_line_with_ctx(line, &view, &ctx) {
                out.push((line, ann));
            }
        }
        out
    }

    // --- State configuration. Methods take &mut self; called freely
    // before AND after load_plugin (which lands in the next commit).
    // The next drive call rebuilds the AppState from the current
    // builder values. ---

    pub fn set_ui_option(&mut self, key: &str, value: &str) -> &mut Self {
        self.state_builder.ui_option(key, value);
        self
    }

    pub fn set_buffer_file_path(&mut self, path: &str) -> &mut Self {
        self.state_builder.buffer_file_path(path);
        self
    }

    pub fn set_buffer_text(&mut self, lines: &[&str]) -> &mut Self {
        self.state_builder.buffer_text(lines);
        self
    }

    pub fn set_cursor(&mut self, line: u32, col: u32) -> &mut Self {
        self.state_builder.cursor(line, col);
        self
    }

    pub fn set_window_top(&mut self, line: u32) -> &mut Self {
        self.state_builder.window_top(line);
        self
    }

    pub fn set_buffer_total_lines(&mut self, n: u32) -> &mut Self {
        self.state_builder.buffer_total_lines(n);
        self
    }

    /// Drive the plugin's display pipeline once and return ALL the
    /// directives it emits this frame. Display is whole-frame (not
    /// per-line); each directive carries its own line metadata. Tests
    /// that want to filter by line do so on the returned Vec.
    ///
    /// Internally uses `unified_display` (the post-bind, ready-for-
    /// renderer surface) when the plugin opts into it; falls back to
    /// `display_directives` (the legacy raw guest-export call) for
    /// plugins that don't.
    pub fn collect_display_directives(&mut self) -> Vec<DisplayDirective> {
        let state = self.state_builder.build();
        let view = AppView::new(&state);
        let plugin = self.plugin_mut();
        if PluginBackend::has_unified_display(plugin) {
            PluginBackend::unified_display(plugin, &view)
        } else {
            DisplayTransform::display_directives(plugin, &view)
        }
    }

    /// Call the plugin's `publish_value` for the given topic. Returns
    /// `Some(value)` if the plugin published, `None` otherwise.
    pub fn publish_value(&mut self, topic: &str) -> Option<ChannelValue> {
        let state = self.state_builder.build();
        let view = AppView::new(&state);
        let mut bus = TopicBus::new();
        self.plugin_mut().collect_publications(&mut bus, &view);
        let topic_id = TopicId::new(topic.to_string());
        bus.get_publications(&topic_id)
            .and_then(|p| p.first().map(|pv| pv.value.clone()))
    }

    /// Deliver `values` to the plugin's `on_subscription` handler for
    /// `topic`. Useful for testing how the plugin reacts to messages
    /// from peer publishers without wiring up a second plugin. The
    /// `begin/end_delivery` bookkeeping that the production
    /// `evaluate_pubsub` does for oscillation detection is `pub(crate)`
    /// and skipped here — tests don't need that signal.
    pub fn deliver_subscription(&mut self, topic: &str, values: Vec<ChannelValue>) {
        let mut bus = TopicBus::new();
        let topic_id = TopicId::new(topic.to_string());
        for v in values {
            bus.publish(topic_id.clone(), PluginId("test".into()), v);
        }
        self.plugin_mut().deliver_subscriptions(&bus);
    }
}

impl Default for TestSession {
    fn default() -> Self {
        Self::new()
    }
}
