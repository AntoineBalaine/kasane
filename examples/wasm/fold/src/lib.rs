//! Fold plugin — computes fold ranges on demand and emits them as
//! `DisplayDirective::Fold` for as long as folds are "active".
//!
//! ## Lifecycle
//!
//! 1. User runs `:fold-indent` in the Kakoune prompt; the accompanying kakrc
//!    publishes `kasane_fold_request=indent` on the window's `ui_options`.
//! 2. Our `on_state_changed_effects` handler observes the request via the
//!    bound `request` field, dispatches to the matching compute method, and
//!    stores the resulting ranges in `fold_ranges`.
//! 3. `display()` emits one `FoldDirective` per stored range every frame
//!    until the request transitions to `clear` (or `dirty::BUFFER` fires and
//!    auto-clears stale ranges).
//!
//! Computation logic lives in `compute.rs` so it can be exercised by the SDK
//! test harness natively (no WASM runtime required).

#![cfg_attr(target_arch = "wasm32", allow(dead_code))]

pub mod compute;

#[cfg(target_arch = "wasm32")]
mod plugin {
    use crate::compute;

    /// Method names recognised on `kasane_fold_request`. Unknown values are
    /// silently ignored so a future kakrc revision can introduce new methods
    /// without breaking older plugin builds.
    const REQUEST_INDENT: &str = "indent";
    const REQUEST_CLEAR: &str = "clear";

    /// Default summary atom rendered in place of a folded range. Matches the
    /// Vim convention (`···`-style ellipsis).
    const FOLD_SUMMARY_TEXT: &str = "…";

    kasane_plugin_sdk::define_plugin! {
        manifest: "kasane-plugin.kdl",

        state {
            // Live fold request from the kakrc. Empty string means "no
            // request currently pending"; we treat `None` and `Some("")` as
            // equivalent so a `set-option ... kasane_fold_request=` clear is
            // a no-op on the dispatcher (the `clear` value below is what
            // actually empties stored ranges).
            #[bind(
                host_state::get_ui_option("kasane_fold_request"),
                on: dirty::OPTIONS
            )]
            request: Option<String> = None,

            // Tab width / indent step. Pulls from typed plugin settings
            // first, then the kakoune `indentwidth` option, then the
            // hard-coded Vim default of 8.
            #[bind(
                host_state::get_setting_integer("shiftwidth")
                    .map(|n| n as u32)
                    .or_else(|| host_state::get_config_string("indentwidth")
                        .and_then(|s| s.parse().ok()))
                    .unwrap_or(8),
                on: dirty::OPTIONS | dirty::SETTINGS
            )]
            shiftwidth: u32 = 8,

            // ----- Internal -----

            // Last request value the dispatcher processed. Used to detect
            // transitions without re-running compute on every tick.
            last_processed_request: Option<String> = None,

            // Computed (start, end) ranges. Empty when folds are inactive.
            fold_ranges: Vec<(u32, u32)> = Vec::new(),

            // True when `fold_ranges` reflects a successfully computed set
            // (i.e. `:fold-indent` has been invoked at least once and no
            // subsequent buffer-content change has invalidated the ranges).
            folds_active: bool = false,
        },

        on_state_changed_effects(flags) {
            // Auto-clear: any buffer-content change drops stale ranges so we
            // never emit FoldDirectives pointing at byte offsets that no
            // longer exist. Also reset `last_processed_request` so the next
            // `:fold-indent` (which leaves the ui_option value unchanged from
            // pre-invalidation) is recognised as a fresh request and
            // re-triggers compute.
            if state.folds_active && (flags & dirty::BUFFER_CONTENT) != 0 {
                state.fold_ranges.clear();
                state.folds_active = false;
                state.last_processed_request = None;
            }

            // Dispatch on request transitions only. Holding the same value
            // across multiple ticks is a no-op (relevant when other dirty
            // bits fire but the request hasn't moved).
            let request_changed = state.request != state.last_processed_request;
            log_debug(&format!(
                "fold: tick flags={:#x} request={:?} last={:?} changed={} active={} ranges={}",
                flags, state.request, state.last_processed_request,
                request_changed, state.folds_active, state.fold_ranges.len()
            ));
            if request_changed {
                state.last_processed_request = state.request.clone();
                match state.request.as_deref() {
                    Some(REQUEST_INDENT) => {
                        let total = host_state::get_buffer_total_lines();
                        let lines = if total == 0 {
                            Vec::new()
                        } else {
                            host_state::get_raw_lines_text(0, total)
                        };
                        for (i, line) in lines.iter().enumerate() {
                            log_debug(&format!(
                                "fold: line[{}] len={} bytes={:?}",
                                i, line.len(),
                                line.as_bytes().iter().take(16).collect::<Vec<_>>()
                            ));
                        }
                        let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
                        let levels = compute::resolve_levels(
                            &refs, state.shiftwidth,
                            compute::DEFAULT_FOLDIGNORE,
                            compute::DEFAULT_FOLDNESTMAX,
                        );
                        log_info(&format!(
                            "fold: levels={:?} (sw={})",
                            levels, state.shiftwidth
                        ));
                        state.fold_ranges = compute::ranges_from_levels(&levels);
                        state.folds_active = !state.fold_ranges.is_empty();
                        log_info(&format!(
                            "fold: computed {} ranges from {} lines (sw={}); ranges={:?}",
                            state.fold_ranges.len(), total, state.shiftwidth,
                            state.fold_ranges
                        ));
                    }
                    Some(REQUEST_CLEAR) => {
                        state.fold_ranges.clear();
                        state.folds_active = false;
                        log_info("fold: cleared all ranges");
                    }
                    // Empty string / None / unknown method → no-op. Unknown
                    // methods are silently ignored to keep kakrc/plugin
                    // version skew non-fatal.
                    _ => {
                        log_debug(&format!("fold: ignoring request={:?}", state.request));
                    }
                }
            }

            KakouneSideEffects {
                redraw: if request_changed { 1 } else { 0 },
                commands: Vec::new(),
                scroll_plans: Vec::new(),
            }
        },

        display() {
            if !state.folds_active {
                return Vec::new();
            }
            let style = default_style();
            state
                .fold_ranges
                .iter()
                .map(|&(start, end)| plain_fold(start, end, FOLD_SUMMARY_TEXT, style.clone()))
                .collect()
        },
    }
}
