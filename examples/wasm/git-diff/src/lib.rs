//! git-diff — gutter markers + inline removed-line view for the current
//! working-tree diff of the focused buffer's file.
//!
//! Render toggles are kak ui_options keys; the plugin observes them:
//!
//! - `kasane_git_diff_show_gutter` — `"true"` / anything else
//! - `kasane_git_diff_show_inline` — `"true"` / anything else
//!
//! Typical kakrc:
//!
//!     define-command -override gitdiff-toggle-gutter %{
//!         set-option -add window ui_options \
//!             "kasane_git_diff_show_gutter=%sh{
//!                 case \"$kak_opt_kasane_git_diff_show_gutter\" in
//!                     true) echo false ;;
//!                     *)    echo true  ;;
//!                 esac
//!             }"
//!     }
//!
//! Refresh is automatic: when the gutter or inline toggle is on AND
//! the focused buffer's file path changes, the plugin re-runs
//! `git diff -U0 -- <file>` and re-renders.
//!
//! Past-diff viewing (looking at `git diff <ref>` for arbitrary commit
//! refs) is no longer a plugin feature — see the kakrc snippet in
//! `docs/kakrc-snippets/gitdiff-show-ref.kak` for a plain
//! `:gitdiff-show-ref [ref]` command that opens the output in a
//! scratch buffer with `filetype=diff`. That's strictly nicer than the
//! plugin's composer/viewer surface: full kak buffer semantics
//! (search, motions, write to file), no custom UI state machine,
//! no host-side surface management.

#![cfg_attr(target_arch = "wasm32", allow(dead_code))]

pub mod diff;

#[cfg(target_arch = "wasm32")]
mod plugin {
    use crate::diff::{Hunk, Mark, inline_removals, marks_for_hunks, parse_unified_diff};

    fn split_path(abs: &str) -> Option<(String, String)> {
        let trimmed = abs.trim_end_matches('/');
        match trimmed.rsplit_once('/') {
            Some((dir, name)) if !name.is_empty() => Some((dir.to_string(), name.to_string())),
            _ => None,
        }
    }

    fn spawn_diff(job_id: u64, file_abs: &str) -> Vec<Command> {
        let Some((dir, name)) = split_path(file_abs) else {
            return Vec::new();
        };
        vec![Command::SpawnProcess(SpawnProcessConfig {
            job_id,
            program: "git".to_string(),
            args: vec![
                "-C".to_string(),
                dir,
                "diff".to_string(),
                "--no-color".to_string(),
                "-U0".to_string(),
                "--".to_string(),
                name,
            ],
            stdin_mode: StdinMode::NullStdin,
        })]
    }

    /// Color each diff line based on its prefix. Used by the inline
    /// removed-line view (see `display()`).
    fn diff_line_atom(line: &str) -> Atom {
        let st = if line.starts_with("@@ ") {
            theme_style_or("git.diff.hunk", style_fg(rgb(120, 180, 220)))
        } else if line.starts_with("+++") || line.starts_with("---") || line.starts_with("diff ") || line.starts_with("index ") {
            theme_style_or("git.diff.meta", style_fg(rgb(140, 140, 140)))
        } else if line.starts_with('+') {
            theme_style_or("git.diff.added", style_fg(rgb(120, 200, 120)))
        } else if line.starts_with('-') {
            theme_style_or("git.diff.deleted", style_fg(rgb(220, 100, 100)))
        } else {
            default_style()
        };
        Atom { style: st, contents: line.to_string() }
    }

    fn mark_glyph(m: Mark) -> &'static str {
        match m {
            Mark::Added => "+",
            Mark::Modified => "~",
            Mark::DeletionMarker => "_",
        }
    }

    fn mark_style(m: Mark) -> Style {
        let token = match m {
            Mark::Added => "git.diff.added",
            Mark::Modified => "git.diff.modified",
            Mark::DeletionMarker => "git.diff.deleted",
        };
        let fallback_dark = match m {
            Mark::Added => style_fg(rgb(120, 200, 120)),
            Mark::Modified => style_fg(rgb(220, 180, 90)),
            Mark::DeletionMarker => style_fg(rgb(220, 100, 100)),
        };
        let fallback_light = match m {
            Mark::Added => style_fg(rgb(40, 130, 40)),
            Mark::Modified => style_fg(rgb(150, 110, 30)),
            Mark::DeletionMarker => style_fg(rgb(170, 40, 40)),
        };
        theme_style_or(
            token,
            if is_dark_background() { fallback_dark } else { fallback_light },
        )
    }

    /// Line-background tint for Added / Modified rows. Terminals can't
    /// blend alpha, so we pick low-saturation colours that read like a
    /// translucent tint on top of the default background. Modified rows
    /// get the same green tint as added (a modification is a removal +
    /// addition; the removed half is shown inline below with a red tint).
    /// Returns `None` for DeletionMarker (no buffer line to tint).
    /// Pick a tint based on the host's truecolor capability. On truecolor
    /// terminals we use a subtle GitHub-style tint; without truecolor the
    /// host downsamples 24-bit RGB to the nearest 256-palette index and
    /// subtle values collapse to near-default, so we use a more saturated
    /// fallback that maps to a visible 6x6x6-cube cell.
    fn pick_bg(subtle_dark: (u8, u8, u8), saturated_dark: (u8, u8, u8),
               subtle_light: (u8, u8, u8), saturated_light: (u8, u8, u8)) -> Style {
        let truecolor = supports_truecolor();
        let dark = is_dark_background();
        let (r, g, b) = match (dark, truecolor) {
            (true, true) => subtle_dark,
            (true, false) => saturated_dark,
            (false, true) => subtle_light,
            (false, false) => saturated_light,
        };
        style_bg(rgb(r, g, b))
    }

    fn mark_bg_style(m: Mark) -> Option<Style> {
        match m {
            Mark::Added | Mark::Modified => Some(theme_style_or(
                "git.diff.added_bg",
                pick_bg(
                    (35, 75, 40),     // subtle green on dark (truecolor)
                    (60, 130, 70),    // saturated green on dark (256-fallback)
                    (200, 235, 200),  // subtle green on light (truecolor)
                    (190, 230, 195),  // saturated green on light (256-fallback)
                ),
            )),
            Mark::DeletionMarker => None,
        }
    }

    /// Background tint for the inline removed-line view.
    fn removed_bg_style() -> Style {
        theme_style_or(
            "git.diff.removed_bg",
            pick_bg(
                (85, 35, 40),     // subtle red on dark (truecolor)
                (140, 60, 65),    // saturated red on dark (256-fallback)
                (245, 215, 215),  // subtle red on light (truecolor)
                (240, 200, 200),  // saturated red on light (256-fallback)
            ),
        )
    }

    kasane_plugin_sdk::define_plugin! {
        manifest: "kasane-plugin.kdl",

        state {
            #[bind(host_state::get_buffer_file_path().unwrap_or_default(), on: dirty::OPTIONS)]
            file_path: String = String::new(),

            hunks: Vec<Hunk> = Vec::new(),
            marks: std::collections::HashMap<u32, Mark> = std::collections::HashMap::new(),
            removals: Vec<(u32, Vec<String>)> = Vec::new(),
            last_path: String = String::new(),

            // Render toggles bound directly to kak ui_options strmap keys.
            // Users toggle by setting these keys via plain kakrc (e.g.
            // `set-option -add window ui_options "kasane_git_diff_show_gutter=true"`),
            // and the plugin observes the change like any other state.
            // No plugin "action" dispatch — the option IS the source of truth.
            #[bind(
                host_state::get_ui_option("kasane_git_diff_show_gutter").as_deref() == Some("true"),
                on: dirty::OPTIONS
            )]
            gutter_on: bool = false,
            #[bind(
                host_state::get_ui_option("kasane_git_diff_show_inline").as_deref() == Some("true"),
                on: dirty::OPTIONS
            )]
            inline_on: bool = false,

            // External refresh trigger. Kakrc bumps this on save
            // (BufWritePost) and any other event that should re-run
            // `git diff` against the file on disk. Token-vs-last_refresh_token
            // comparison so a fresh diff fires exactly once per bump.
            #[bind(
                host_state::get_ui_option("kasane_git_diff_refresh").unwrap_or_default(),
                on: dirty::OPTIONS
            )]
            refresh_token: String = String::new(),
            last_refresh_token: String = String::new(),

            job_gen: u64 = 0,
            stdout_buf: Vec<u8> = Vec::new(),

            // Tier-1 observer to tier-2 spawner split (ADR-044). The
            // `on_state_changed_effects` handler is tier-1 and may not
            // emit `Command::SpawnProcess`; the spawn happens in
            // `update_effects` (tier-2) which is invoked via a
            // `KakouneSideCommand::PluginMessage` self-dispatch from the
            // tier-1 handler. This flag carries the decision between the
            // two passes.
            pending_refresh: bool = false,
        },

        on_state_changed_effects(flags) {
            // Option-observing refresh: whenever the gutter or inline view
            // is enabled and the focused buffer's file path differs from
            // what marks were last computed against, kick a fresh
            // `git diff -U0` so the annotations match what's in the
            // working tree. No explicit "refresh" command — toggling on
            // the ui_option key (or switching buffers) is the trigger.
            //
            // Tier-1 side of the spawn split: decide whether a refresh
            // is needed and self-dispatch into `update_effects` (tier-2)
            // where the actual `Command::SpawnProcess` is emitted.
            let _ = flags;
            let needs_refresh = (state.gutter_on || state.inline_on)
                && !state.file_path.is_empty()
                && (state.file_path != state.last_path
                    || state.refresh_token != state.last_refresh_token);
            let no_op = KakouneSideEffects {
                redraw: 0,
                commands: vec![],
                scroll_plans: vec![],
            };
            if !needs_refresh {
                return no_op;
            }
            state.pending_refresh = true;
            KakouneSideEffects {
                redraw: 0,
                commands: vec![KakouneSideCommand::PluginMessage(MessageConfig {
                    target_plugin: "git_diff".into(),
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
            //
            // `state.last_path` / `state.last_refresh_token` stay
            // unmodified until `on_io_event_effects` observes the
            // process exit — this matches the original (pre-tier
            // split) behaviour and preserves automatic retry on
            // `SpawnFailed`.
            if !state.pending_refresh {
                return Effects::default();
            }
            state.pending_refresh = false;
            state.job_gen = state.job_gen.wrapping_add(1);
            state.stdout_buf.clear();
            effects(spawn_diff(state.job_gen, &state.file_path))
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
                    let hunks = parse_unified_diff(&text);
                    state.marks = marks_for_hunks(&hunks);
                    state.removals = inline_removals(&hunks);
                    state.hunks = hunks;
                    state.last_path = state.file_path.clone();
                    state.last_refresh_token = state.refresh_token.clone();
                    effects(vec![Command::RequestRedraw(dirty::ALL)])
                }
                ProcessEventKind::SpawnFailed(_) => {
                    state.hunks.clear();
                    state.marks.clear();
                    state.removals.clear();
                    effects(vec![Command::RequestRedraw(dirty::ALL)])
                }
            }
        },

        annotate(line, _ctx) {
            // The gutter glyph and the row background are independent
            // diff-visualization concerns — the user can have one on
            // without the other. The shared precondition is just that we
            // have fresh marks for the focused file.
            if state.last_path != state.file_path {
                return None;
            }
            let line_1 = line.saturating_add(1);
            let mark = state.marks.get(&line_1).copied()?;

            let left_gutter = if state.gutter_on {
                Some(text(mark_glyph(mark), mark_style(mark)))
            } else {
                None
            };
            // Background tints belong to the inline view: they pair the
            // green-tinted new line with the red-tinted removed line
            // shown directly below it. Gutter-only mode just wants the
            // glyph in the left margin — the bg highlight there is
            // noise without the paired removed-line context. Blend
            // non-opaque so kak's syntax-highlighted foreground survives.
            let background = if state.inline_on
                && let Some(bg) = mark_bg_style(mark)
            {
                Some(BackgroundLayer { style: bg, z_order: 0, blend_opaque: false })
            } else {
                None
            };
            if left_gutter.is_none() && background.is_none() {
                return None;
            }
            Some(LineAnnotation {
                left_gutter,
                right_gutter: None,
                background,
                priority: 0,
                inline: None,
                virtual_text: vec![],
            })
        },

        impl {
            /// Publish the per-line mark map on `git.diff.marks` so other
            /// plugins (notably scrollbar) can render diff tints without
            /// running their own `git diff`. Encoded as `Vec<(u32, u8)>`
            /// where the u8 is `0=Added, 1=Modified, 2=DeletionMarker`.
            fn publish_value(topic: String) -> Option<ChannelValue> {
                if topic != "git.diff.marks" { return None; }
                STATE.with(|s| {
                    let st = s.borrow();
                    let mut payload: Vec<(u32, u8)> = st
                        .marks
                        .iter()
                        .map(|(line, mark)| {
                            let code: u8 = match *mark {
                                Mark::Added => 0,
                                Mark::Modified => 1,
                                Mark::DeletionMarker => 2,
                            };
                            (*line, code)
                        })
                        .collect();
                    payload.sort_by_key(|(l, _)| *l);
                    let (data, type_hint) = kasane_plugin_sdk::channel::serialize(&payload);
                    Some(ChannelValue { data, type_hint })
                })
            }

        },

        display() {
            if !state.inline_on || state.last_path != state.file_path {
                return vec![];
            }
            // Removed-line content: theme-default foreground (no syntax
            // highlighting yet — we only have the raw old-side string),
            // red-tinted background so the row reads as a deletion at a
            // glance. `Element::StyledLine` doesn't fill unused row width,
            // so we append a long pad atom with the same bg — the grid
            // clips to the actual column width.
            let row_style = removed_bg_style();
            let pad_str: String = " ".repeat(512);
            let mut directives: Vec<DisplayDirective> = Vec::new();
            for (anchor_1, lines_) in &state.removals {
                let anchor_0 = anchor_1.saturating_sub(1);
                for old in lines_ {
                    let prefix_atom = Atom { style: row_style.clone(), contents: "- ".into() };
                    let body_atom = Atom { style: row_style.clone(), contents: old.clone() };
                    let pad_atom = Atom { style: row_style.clone(), contents: pad_str.clone() };
                    let row = element_builder::create_styled_line(&[prefix_atom, body_atom, pad_atom]);
                    directives.push(DisplayDirective::InsertAfter(InterlineDirective {
                        line: anchor_0,
                        content: row,
                        priority: 0,
                    }));
                }
            }
            directives
        },
    }
}
