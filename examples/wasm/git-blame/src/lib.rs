//! git-blame — inline EOL `(author · short_sha · age · summary)` for
//! the cursor's current line.
//!
//! Toggle by setting the kak ui_option key
//! `kasane_git_blame_enabled` to `true` / `false` (any non-`true` value
//! disables). Typical kakrc wrapper:
//!
//!     define-command -override gitblame-toggle %{
//!         set-option -add window ui_options \
//!             "kasane_git_blame_enabled=%sh{
//!                 case \"$kak_opt_kasane_git_blame_enabled\" in
//!                     true) echo false ;;
//!                     *)    echo true  ;;
//!                 esac
//!             }"
//!     }
//!
//! When enabled, every cursor-line change kicks off
//! `git -C <dir> blame --porcelain -L N,N <file>` in the background and
//! caches the parsed result. The annotator renders the cached info on
//! whichever line the cursor is currently on. Other lines render
//! nothing (querying every visible line on every frame is too noisy).
//! Refresh is automatic — the cursor moving invalidates the cache and
//! re-queries, no explicit `:refresh` command needed.

#![cfg_attr(target_arch = "wasm32", allow(dead_code))]

pub mod parse;

#[cfg(target_arch = "wasm32")]
mod plugin {
    use crate::parse::{BlameInfo, format_blame, parse_porcelain};

    fn split_path(abs: &str) -> Option<(String, String)> {
        match abs.trim_end_matches('/').rsplit_once('/') {
            Some((dir, name)) if !name.is_empty() => Some((dir.into(), name.into())),
            _ => None,
        }
    }

    fn now_secs() -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0)
    }

    fn spawn_blame(job_id: u64, file_abs: &str, line: u32) -> Vec<Command> {
        let Some((dir, name)) = split_path(file_abs) else {
            return Vec::new();
        };
        vec![Command::SpawnProcess(SpawnProcessConfig {
            job_id,
            program: "git".to_string(),
            args: vec![
                "-C".to_string(),
                dir,
                "blame".to_string(),
                "--porcelain".to_string(),
                "-L".to_string(),
                format!("{},{}", line, line),
                "--".to_string(),
                name,
            ],
            stdin_mode: StdinMode::NullStdin,
        })]
    }

    kasane_plugin_sdk::define_plugin! {
        manifest: "kasane-plugin.kdl",

        state {
            // Toggle bound to a kak ui_options strmap key — users flip it
            // from plain kakrc, plugin observes the change like any other
            // state. No plugin action dispatch.
            #[bind(
                host_state::get_ui_option("kasane_git_blame_enabled").as_deref() == Some("true"),
                on: dirty::OPTIONS
            )]
            enabled: bool = false,
            #[bind(host_state::get_buffer_file_path().unwrap_or_default(), on: dirty::OPTIONS)]
            file_path: String = String::new(),
            // Absolute 1-indexed buffer line of the cursor.
            // get_cursor_line() is window-relative (parsed from kak's
            // draw protocol). annotate(line, ...) passes absolute file
            // line numbers (since commit 6079d66), so we must combine
            // window_top with the window-relative row to land in the
            // same coordinate system. Including OPTIONS in the deps is
            // required because window_top comes via the
            // kasane_window_range ui_option, which fires OPTIONS-dirty
            // on scroll without necessarily firing BUFFER_CURSOR.
            #[bind(
                host_state::get_window_top_line()
                    + host_state::get_cursor_line().max(0) as u32
                    + 1,
                on: dirty::BUFFER_CURSOR | dirty::BUFFER_CONTENT | dirty::OPTIONS
            )]
            cursor_line: u32 = 1,

            // Currently-displayed blame entry + the (file, line) it's for.
            cached: Option<BlameInfo> = None,
            cached_for_file: String = String::new(),
            cached_for_line: u32 = 0,

            job_gen: u64 = 0,
            stdout_buf: Vec<u8> = Vec::new(),
            in_flight_for: u32 = 0,

            // Tier-1 observer to tier-2 spawner split (ADR-044). The
            // `on_state_changed_effects` handler is tier-1 and may not
            // emit `Command::SpawnProcess`; the spawn happens in
            // `update_effects` (tier-2) which is invoked via a
            // `KakouneSideCommand::PluginMessage` self-dispatch.
            pending_refresh: bool = false,
        },

        on_state_changed_effects(flags) {
            // When the cursor moves to a new line and we're enabled, kick
            // off a fresh blame query if we don't already have a cached
            // result for this exact (file, line).
            //
            // Tier-1 side of the spawn split: decide whether a refresh
            // is needed and self-dispatch into `update_effects` (tier-2)
            // where the actual `Command::SpawnProcess` is emitted.
            let no_op = KakouneSideEffects {
                redraw: 0,
                commands: vec![],
                scroll_plans: vec![],
            };
            if !state.enabled {
                return no_op;
            }
            let want_query = (flags & (dirty::BUFFER_CURSOR | dirty::BUFFER_CONTENT)) != 0;
            if !want_query {
                return no_op;
            }
            if state.file_path.is_empty() {
                return no_op;
            }
            if state.cached_for_file == state.file_path
                && state.cached_for_line == state.cursor_line
                && state.cached.is_some()
            {
                return no_op;
            }
            if state.in_flight_for == state.cursor_line {
                return no_op;
            }
            state.pending_refresh = true;
            KakouneSideEffects {
                redraw: 0,
                commands: vec![KakouneSideCommand::PluginMessage(MessageConfig {
                    target_plugin: "git_blame".into(),
                    payload: vec![],
                })],
                scroll_plans: vec![],
            }
        },

        update_effects(_payload) {
            // Tier-2 spawner side of the refresh split. The tier-1
            // `on_state_changed_effects` set `pending_refresh` and
            // dispatched a `PluginMessage` to self; we land here with
            // the spawn capability and emit `Command::SpawnProcess`.
            if !state.pending_refresh {
                return Effects::default();
            }
            state.pending_refresh = false;
            state.job_gen = state.job_gen.wrapping_add(1);
            state.stdout_buf.clear();
            state.in_flight_for = state.cursor_line;
            effects(spawn_blame(state.job_gen, &state.file_path, state.cursor_line))
        },

        on_io_event_effects(event) {
            let IoEvent::Process(pe) = event else {
                return effects(vec![]);
            };
            if pe.job_id != state.job_gen {
                return effects(vec![]);
            }
            match pe.kind {
                ProcessEventKind::Stdout(data) => {
                    state.stdout_buf.extend_from_slice(&data);
                    effects(vec![])
                }
                ProcessEventKind::Stderr(_) => effects(vec![]),
                ProcessEventKind::Exited(_) => {
                    let raw = std::mem::take(&mut state.stdout_buf);
                    let text = String::from_utf8_lossy(&raw).into_owned();
                    state.cached = parse_porcelain(&text);
                    state.cached_for_file = state.file_path.clone();
                    state.cached_for_line = state.in_flight_for;
                    state.in_flight_for = 0;
                    effects(vec![Command::RequestRedraw(dirty::ALL)])
                }
                ProcessEventKind::SpawnFailed(_) => {
                    state.cached = None;
                    state.in_flight_for = 0;
                    effects(vec![Command::RequestRedraw(dirty::ALL)])
                }
            }
        },

        annotate(line, _ctx) {
            if !state.enabled {
                return None;
            }
            let line_1 = line.saturating_add(1);
            if line_1 != state.cursor_line {
                return None;
            }
            if state.cached_for_file != state.file_path
                || state.cached_for_line != line_1
            {
                return None;
            }
            let info = state.cached.as_ref()?;
            let summary = format_blame(info, now_secs());
            // Same fg/bg-quantization story as git-diff's pick_bg: on
            // truecolor terminals the subtle values render as the
            // intended near-comment grey, but the host downsamples
            // 24-bit RGB to the nearest 256-palette index without
            // truecolor and the subtle values collapse to a cell that's
            // either bg-identical or invisibly close. Use a more
            // saturated fallback that maps to a visible 6x6x6 cube cell.
            let truecolor = supports_truecolor();
            let dark = is_dark_background();
            let (r, g, b) = match (dark, truecolor) {
                (true, true)   => (110, 110, 130),  // subtle grey-blue on dark (truecolor)
                (true, false)  => (170, 170, 215),  // saturated on dark (256-fallback)
                (false, true)  => (140, 140, 160),  // subtle on light (truecolor)
                (false, false) => (95, 95, 135),    // saturated on light (256-fallback)
            };
            let style = theme_style_or("git.blame.inline", style_fg(rgb(r, g, b)));
            Some(LineAnnotation {
                left_gutter: None,
                right_gutter: None,
                background: None,
                priority: 0,
                inline: None,
                virtual_text: vec![VirtualTextItem {
                    atoms: vec![Atom { style, contents: summary }],
                    priority: 0,
                }],
            })
        },
    }
}
