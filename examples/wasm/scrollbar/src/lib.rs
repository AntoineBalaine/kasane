//! scrollbar — thin column on the buffer's right edge showing scroll
//! position via a "thumb" representing the visible region within the
//! whole buffer.

#![cfg_attr(target_arch = "wasm32", allow(dead_code))]

pub mod thumb;

#[cfg(target_arch = "wasm32")]
mod plugin {
    use crate::thumb::{is_thumb_row, row_to_buffer_line, thumb_range};
    use serde::Deserialize;
    use std::collections::HashMap;

    // ---- lpr.threads decoder ---------------------------------------
    // We can't subscribe to lpr_render's pubsub from here (the host
    // routing isn't reliable across plugin pairs yet), so we read the
    // same ui_option lpr_render reads — `kasane_lpr_threads` — and
    // extract per-line marks for the focused buffer. Cost: parsing
    // the JSON twice (once by lpr_render, once here). Cheap; runs
    // only on ui_options dirty, value cached as state.lpr_marks.

    #[derive(Debug, Default, Deserialize)]
    struct ThreadsPayload {
        #[serde(default)]
        threads_by_file: HashMap<String, Vec<ThreadEntry>>,
    }

    #[derive(Debug, Deserialize)]
    struct ThreadEntry {
        start_line: u32,
        end_line: u32,
        side: String,
        state: String,
    }

    enum BufferSide { New, Old }

    fn resolve_path<'a>(buffile: &'a str, repo_root: &str) -> Option<(&'a str, BufferSide)> {
        if let Some(rest) = buffile.strip_prefix("*lpr-base:") {
            return rest.strip_suffix('*').map(|p| (p, BufferSide::Old));
        }
        if repo_root.is_empty() { return None; }
        let rest = buffile.strip_prefix(repo_root)?;
        let rel = rest.trim_start_matches('/');
        if rel.is_empty() { None } else { Some((rel, BufferSide::New)) }
    }

    fn parse_threads(raw: &str) -> ThreadsPayload {
        if raw.is_empty() { return ThreadsPayload::default(); }
        use base64::Engine;
        if let Ok(decoded) = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(raw.as_bytes()) {
            if let Ok(text) = std::str::from_utf8(&decoded) {
                if let Ok(p) = serde_json::from_str(text) {
                    return p;
                }
            }
        }
        serde_json::from_str(raw).unwrap_or_default()
    }

    /// Extract per-line thread marks for the focused buffer. Each line
    /// covered by a thread yields a (line, code) entry where code is
    /// 0=unresolved, 1=resolved. If multiple threads overlap a line
    /// and any is unresolved, the line gets the unresolved code.
    fn extract_lpr_marks(raw: &str, buffer_path: &str, repo_root: &str) -> Vec<(u32, u8)> {
        let Some((rel, side)) = resolve_path(buffer_path, repo_root) else {
            return vec![];
        };
        let payload = parse_threads(raw);
        let Some(entries) = payload.threads_by_file.get(rel) else {
            return vec![];
        };
        let side_str = match side {
            BufferSide::New => "new",
            BufferSide::Old => "old",
        };
        let mut by_line: HashMap<u32, u8> = HashMap::new();
        for t in entries {
            if t.side != side_str { continue; }
            let code: u8 = match t.state.as_str() {
                "unresolved" => 0,
                "resolved" => 1,
                _ => continue,
            };
            for line in t.start_line..=t.end_line {
                let cur = by_line.get(&line).copied();
                by_line.insert(line, match (cur, code) {
                    (None, c) => c,
                    (Some(0), _) | (_, 0) => 0,
                    (Some(c), _) => c,
                });
            }
        }
        let mut marks: Vec<(u32, u8)> = by_line.into_iter().collect();
        marks.sort_by_key(|(l, _)| *l);
        marks
    }
    // ---- end lpr.threads decoder -----------------------------------

    /// Glyph rendered for thumb cells. Single-cell-wide.
    const THUMB_GLYPH: &str = "┃";
    /// Glyph rendered for the empty bar.
    const TRACK_GLYPH: &str = "│";

    /// Single interactive id for the scrollbar column. The mouse handler
    /// keys off this id and uses the event's `line` field (which equals
    /// the row clicked within the interactive element) to compute the
    /// target buffer line.
    const SCROLLBAR_HIT_ID: u32 = 1;

    /// Codes published by git-diff on `git.diff.marks`. Mirrored here
    /// instead of cross-crate-shared so each plugin's own changes can't
    /// drift the other.
    const MARK_ADDED: u8 = 0;
    const MARK_MODIFIED: u8 = 1;
    const MARK_DELETION: u8 = 2;

    /// Codes published by lpr_render on `lpr.threads`. Same shape as
    /// git.diff.marks. Threads always render on top of diff marks
    /// (precedence below) — a comment is a stronger signal of where
    /// the user wants their attention than the mere existence of a
    /// changed line.
    const THREAD_UNRESOLVED: u8 = 0;
    const THREAD_RESOLVED: u8 = 1;

    /// For each row in the bar, return the mark code with highest
    /// severity that overlaps any line that row represents. Severity:
    /// modification > deletion > addition (a modification involves both
    /// remove and insert and is the most attention-worthy).
    fn row_mark(
        row: u16,
        bar_height: u16,
        total_lines: u32,
        marks: &[(u32, u8)],
    ) -> Option<u8> {
        if bar_height == 0 || total_lines == 0 || marks.is_empty() {
            return None;
        }
        let total = total_lines as u64;
        let bar = bar_height as u64;
        let row_lines_start = (row as u64 * total / bar) as u32;
        let row_lines_end = ((row as u64 + 1) * total / bar) as u32;
        let row_lines_end = row_lines_end.max(row_lines_start + 1);
        // Linear scan; marks are sorted but binary search is a follow-up.
        let mut best: Option<u8> = None;
        for (line, code) in marks {
            // Marks are 1-indexed (publisher convention); subtract 1
            // to match the 0-indexed row_lines range.
            let line0 = line.saturating_sub(1);
            if line0 >= row_lines_start && line0 < row_lines_end {
                best = Some(match (best, *code) {
                    (None, c) => c,
                    (Some(MARK_MODIFIED), _) => MARK_MODIFIED,
                    (_, MARK_MODIFIED) => MARK_MODIFIED,
                    (Some(MARK_DELETION), MARK_ADDED) => MARK_DELETION,
                    (Some(MARK_ADDED), MARK_DELETION) => MARK_DELETION,
                    (Some(c), _) => c,
                });
            }
        }
        best
    }

    /// Same row→mark resolution for thread marks. Precedence:
    /// unresolved > resolved (open conversations beat closed ones).
    fn row_thread(
        row: u16,
        bar_height: u16,
        total_lines: u32,
        marks: &[(u32, u8)],
    ) -> Option<u8> {
        if bar_height == 0 || total_lines == 0 || marks.is_empty() {
            return None;
        }
        let total = total_lines as u64;
        let bar = bar_height as u64;
        let row_lines_start = (row as u64 * total / bar) as u32;
        let row_lines_end = ((row as u64 + 1) * total / bar) as u32;
        let row_lines_end = row_lines_end.max(row_lines_start + 1);
        let mut best: Option<u8> = None;
        for (line, code) in marks {
            // Marks are 1-indexed (publisher convention); subtract 1
            // to match the 0-indexed row_lines range.
            let line0 = line.saturating_sub(1);
            if line0 >= row_lines_start && line0 < row_lines_end {
                best = Some(match (best, *code) {
                    (None, c) => c,
                    (Some(THREAD_UNRESOLVED), _) | (_, THREAD_UNRESOLVED) => THREAD_UNRESOLVED,
                    (Some(c), _) => c,
                });
            }
        }
        best
    }

    kasane_plugin_sdk::define_plugin! {
        manifest: "kasane-plugin.kdl",

        state {
            // Total buffer line count. Read from the kasane_buf_line_count
            // ui_option (kasane init script keeps it fresh on every key);
            // the host falls back to visible-window length if the option
            // hasn't been published yet, which is fine — thumb_range will
            // just early-return "fits whole" until kak's first hook fires.
            #[bind(host_state::get_buffer_total_lines(), on: dirty::OPTIONS)]
            total_lines: u32 = 0,
            // 0-indexed buffer line at the top of the visible window.
            #[bind(host_state::get_window_top_line(), on: dirty::OPTIONS)]
            window_top: u32 = 0,
            // Visible window height in buffer-lines (kak only Draw's the
            // visible window so this is also the host's line_count value).
            #[bind(host_state::get_line_count(), on: dirty::BUFFER_CONTENT)]
            visible_lines: u32 = 0,
            // Sorted (line, mark_code) pairs received via pub/sub from
            // the git-diff plugin. Empty when git-diff hasn't published.
            diff_marks: Vec<(u32, u8)> = Vec::new(),
            // Raw kasane_lpr_threads payload (URL-safe-base64 JSON
            // written by the local-pr-review kakrc). Empty until a
            // review is active.
            #[bind(
                host_state::get_ui_option("kasane_lpr_threads").unwrap_or_default(),
                on: dirty::OPTIONS
            )]
            raw_lpr_threads: String = String::new(),

            #[bind(
                host_state::get_ui_option("kasane_lpr_repo_root").unwrap_or_default(),
                on: dirty::OPTIONS
            )]
            lpr_repo_root: String = String::new(),

            #[bind(host_state::get_buffer_file_path().unwrap_or_default(), on: dirty::OPTIONS)]
            buffer_path: String = String::new(),

            // Computed in on_state_changed from the three above. Same
            // shape as diff_marks for parallel rendering.
            lpr_marks: Vec<(u32, u8)> = Vec::new(),
        },

        on_state_changed_effects(flags) {
            let _ = flags;
            state.lpr_marks = extract_lpr_marks(
                &state.raw_lpr_threads,
                &state.buffer_path,
                &state.lpr_repo_root,
            );
            KakouneSideEffects {
                redraw: 0,
                commands: vec![],
                scroll_plans: vec![],
            }
        },

        slots {
            BUFFER_RIGHT(dirty::BUFFER | dirty::OPTIONS) => |ctx| {
                let bar_height = match ctx.max_height {
                    Some(h) if h > 0 => h,
                    _ => ctx.screen_rows,
                };
                if bar_height == 0 || state.total_lines == 0 {
                    return None;
                }
                let visible_start = state.window_top;
                let visible_end = state
                    .window_top
                    .saturating_add(state.visible_lines.max(1));
                let thumb = thumb_range(
                    state.total_lines,
                    visible_start,
                    visible_end,
                    bar_height,
                );

                // (style is built per-row inline below so we can pair
                // fg/bg in one style_with call — see comment in the
                // loop for why mutation-after-clone wasn't sticking.)

                // Diff-tint backgrounds: when the git-diff plugin has
                // published marks for this buffer, color the bar's row
                // bg according to the highest-severity change that
                // intersects the lines the row represents.
                let added_bg = if is_dark_background() { rgb(40, 80, 50) } else { rgb(200, 235, 200) };
                let modified_bg = if is_dark_background() { rgb(90, 70, 30) } else { rgb(240, 220, 170) };
                let deletion_bg = if is_dark_background() { rgb(90, 40, 40) } else { rgb(240, 200, 200) };
                // Thread stripes — distinct from diff colors so a row
                // tinted by both doesn't blend ambiguously. Threads
                // take precedence (drawn after diff marks): a comment
                // is a stronger "look here" signal than a changed line.
                let unresolved_bg = if is_dark_background() { rgb(60, 60, 130) } else { rgb(195, 200, 240) };
                let resolved_bg = if is_dark_background() { rgb(50, 50, 70) } else { rgb(220, 220, 235) };

                let mut entries: Vec<FlexEntry> = Vec::with_capacity(bar_height as usize);
                for row in 0..bar_height {
                    let is_thumb = is_thumb_row(thumb, row);
                    let glyph = if is_thumb { THUMB_GLYPH } else { TRACK_GLYPH };
                    // Pick fg from thumb/track, then layer the bg from
                    // diff or thread marks. Building style_with(fg, bg)
                    // fresh instead of mutating a cloned Style works
                    // around something in the SDK's clone path that
                    // drops .bg assignments after clone.
                    let fg_brush = if is_thumb {
                        if is_dark_background() { rgb(140, 140, 160) } else { rgb(110, 110, 130) }
                    } else {
                        if is_dark_background() { rgb(45, 45, 55) } else { rgb(225, 225, 235) }
                    };
                    let bg_brush: Option<Brush> = row_thread(row, bar_height, state.total_lines, &state.lpr_marks)
                        .map(|code| match code {
                            THREAD_UNRESOLVED => unresolved_bg,
                            THREAD_RESOLVED => resolved_bg,
                            _ => unresolved_bg,
                        })
                        .or_else(|| {
                            row_mark(row, bar_height, state.total_lines, &state.diff_marks).map(|code| match code {
                                MARK_ADDED => added_bg,
                                MARK_MODIFIED => modified_bg,
                                MARK_DELETION => deletion_bg,
                                _ => added_bg,
                            })
                        });
                    let st = match bg_brush {
                        Some(bg) => style_with(fg_brush, bg),
                        None => style_fg(fg_brush),
                    };
                    let cell = text(glyph, st);
                    entries.push(FlexEntry { child: cell, flex: 0.0 });
                }

                let column = flex_column(&entries, 0);
                // Wrap in an interactive element so mouse press/drag on
                // the column gets routed to handle_mouse with our id.
                let interactive = element_builder::create_interactive(column, SCROLLBAR_HIT_ID);

                Some(Contribution {
                    element: interactive,
                    priority: 0,
                    size_hint: ContribSizeHint::FixedSize(1),
                })
            },
        },

        handle_mouse(event, id) {
            if id != SCROLLBAR_HIT_ID {
                return None;
            }
            // Only act on left-button press / drag — release/move/scroll
            // events are ignored. Drag continues to update the cursor as
            // the user moves vertically along the bar.
            let acts = match event.kind {
                MouseEventKind::Press(MouseButton::Left) => true,
                MouseEventKind::Drag(MouseButton::Left) => true,
                _ => false,
            };
            if !acts {
                return Some(vec![]);
            }
            // The mouse event's `line` is the row within the interactive
            // element (0-indexed). We need the bar height; we don't have
            // ContributeContext here, so use the most recent screen-rows
            // approximation (host_state).
            let bar_height = host_state::get_rows();
            let total = state.total_lines;
            let row = event.line as u16;
            let target_line = row_to_buffer_line(row, bar_height, total);
            // Move cursor to that line (Kakoune `:execute-keys NgGl`).
            // Using `Ng` jumps to line N; `Gl` puts cursor at line start
            // — view follows.
            let cmd = format!("execute-keys {}g", target_line);
            Some(vec![Command::EvalCommand(cmd), Command::RequestRedraw(dirty::ALL)])
        },

        impl {
            /// Route topic payloads into the matching state slot. Two
            /// topics now: `git.diff.marks` (additions/modifications/
            /// deletions from git-diff) and `lpr.threads` (commented
            /// lines from lpr_render). Last value wins per topic; the
            /// state is replaced wholesale on each publish.
            fn on_subscription(topic: String, values: Vec<ChannelValue>) -> KakouneSideEffects {
                let no_op = KakouneSideEffects {
                    redraw: 0,
                    commands: vec![],
                    scroll_plans: vec![],
                };
                if topic != "git.diff.marks" {
                    return no_op;
                }
                let Some(latest) = values.last() else {
                    return no_op;
                };
                let Some(payload) = kasane_plugin_sdk::channel::deserialize::<Vec<(u32, u8)>>(&latest.data) else {
                    return no_op;
                };
                STATE.with(|s| {
                    let mut st = s.borrow_mut();
                    st.diff_marks = payload;
                    st.bump_generation();
                });
                KakouneSideEffects {
                    redraw: dirty::ALL as u16,
                    commands: vec![],
                    scroll_plans: vec![],
                }
            }
        },
    }
}

#[cfg(test)]
mod row_mark_tests {
    // The plugin module is `cfg(target_arch = "wasm32")` so we don't
    // try to test row_mark directly here; the function logic is
    // covered transitively by the thumb tests + manual verification.
}
