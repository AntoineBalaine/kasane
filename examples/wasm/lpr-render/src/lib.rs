//! local-pr-review renderer — gutter glyphs marking threaded lines.
//!
//! Observes two ui_options:
//!
//! - `kasane_lpr_repo_root` — absolute path of the review repo, used
//!   to translate the focused buffer's absolute path into the repo-
//!   relative key that `threads_by_file` is indexed by.
//! - `kasane_lpr_threads` — JSON payload describing the active
//!   session's threads. Schema:
//!
//!   ```text
//!   {
//!     "active_session": "<uuid>",
//!     "threads_by_file": {
//!       "<rel-path>": [
//!         { "id": "...", "start_line": 1-indexed,
//!           "end_line": 1-indexed, "side": "new"|"old",
//!           "state": "unresolved"|"resolved",
//!           "body_preview": "...", "comment_count": N }
//!       ]
//!     }
//!   }
//!   ```
//!
//! For working-tree buffers (kak_buffile is the absolute file path),
//! the renderer strips repo_root and looks up the NEW-side threads.
//! For *lpr-base:<rel-path>* scratch buffers, it extracts <rel-path>
//! and looks up OLD-side threads.
//!
//! Step 8 emits gutter glyphs only. Inline thread-body previews land
//! in step 9 via DisplayDirective::InsertAfter.

#![cfg_attr(target_arch = "wasm32", allow(dead_code))]

#[cfg(target_arch = "wasm32")]
mod plugin {
    use serde::Deserialize;
    use std::collections::HashMap;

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
        #[serde(default)]
        body_preview: String,
        #[serde(default)]
        comment_count: u32,
    }

    enum BufferSide {
        New,
        Old,
    }

    /// Translate (buffer_file_path, repo_root) into the
    /// (relative-path, side) pair we look threads up by. Returns None
    /// for buffers that don't belong to the review (no repo_root
    /// prefix match, not an *lpr-base:* scratch).
    fn resolve_path<'a>(buffile: &'a str, repo_root: &str) -> Option<(&'a str, BufferSide)> {
        if let Some(rest) = buffile.strip_prefix("*lpr-base:") {
            return rest.strip_suffix('*').map(|p| (p, BufferSide::Old));
        }
        if !repo_root.is_empty() {
            if let Some(rest) = buffile.strip_prefix(repo_root) {
                let rel = rest.trim_start_matches('/');
                if !rel.is_empty() {
                    return Some((rel, BufferSide::New));
                }
            }
        }
        None
    }

    /// Decode the publisher's payload. The kakrc encodes the JSON
    /// payload as URL-safe base64 without padding because kak's
    /// ui_options strmap is space-delimited AND drops values
    /// containing '=' — raw JSON loses both ways (see commit
    /// dbaf5bf for the diff overlay's hit with the same trap).
    /// Falls back to raw JSON for the test harness, which sets
    /// ui_options directly bypassing kak's strmap serializer.
    fn parse_payload(raw: &str) -> ThreadsPayload {
        if raw.is_empty() {
            return ThreadsPayload::default();
        }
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

    fn thread_glyph_for_line(
        threads: &ThreadsPayload,
        rel_path: &str,
        side: BufferSide,
        line_1_indexed: u32,
    ) -> Option<&'static str> {
        let entries = threads.threads_by_file.get(rel_path)?;
        let side_str = match side {
            BufferSide::New => "new",
            BufferSide::Old => "old",
        };
        // The strongest signal wins — an unresolved thread anywhere on
        // the line beats a resolved one. Resolved-only lines get the
        // dimmer check glyph.
        let mut has_unresolved = false;
        let mut has_resolved = false;
        for t in entries {
            if t.side != side_str {
                continue;
            }
            if line_1_indexed < t.start_line || line_1_indexed > t.end_line {
                continue;
            }
            match t.state.as_str() {
                "unresolved" => has_unresolved = true,
                "resolved" => has_resolved = true,
                _ => {}
            }
        }
        if has_unresolved {
            Some("💬")
        } else if has_resolved {
            Some("✓")
        } else {
            None
        }
    }

    kasane_plugin_sdk::define_plugin! {
        manifest: "kasane-plugin.kdl",

        state {
            #[bind(
                host_state::get_ui_option("kasane_lpr_threads").unwrap_or_default(),
                on: dirty::OPTIONS
            )]
            raw_threads: String = String::new(),

            #[bind(
                host_state::get_ui_option("kasane_lpr_repo_root").unwrap_or_default(),
                on: dirty::OPTIONS
            )]
            repo_root: String = String::new(),

            #[bind(host_state::get_buffer_file_path().unwrap_or_default(), on: dirty::OPTIONS)]
            buffer_path: String = String::new(),

            // Optional toggle for the inline body-preview rows. Gutter
            // glyphs (annotate) always render — this only controls
            // whether display() emits InsertAfter virtual rows. Default
            // ON when unset; flip to false via :lpr-toggle-inline-threads.
            #[bind(
                host_state::get_ui_option("kasane_lpr_show_inline_threads").as_deref() != Some("false"),
                on: dirty::OPTIONS
            )]
            show_inline: bool = true,

            // Parsed once per refresh and reused across every annotate
            // call for that frame.
            threads: ThreadsPayload = ThreadsPayload::default(),
        },

        on_state_changed_effects(flags) {
            let _ = flags;
            state.threads = parse_payload(&state.raw_threads);
            KakouneSideEffects {
                redraw: 0,
                commands: vec![],
                scroll_plans: vec![],
            }
        },

        annotate(line, _ctx) {
            let Some((rel, side)) = resolve_path(&state.buffer_path, &state.repo_root) else {
                return None;
            };
            // Host gives us 0-indexed line numbers; the protocol uses
            // 1-indexed throughout.
            let line_1 = line.saturating_add(1) as u32;
            let glyph = thread_glyph_for_line(&state.threads, rel, side, line_1)?;
            Some(LineAnnotation {
                left_gutter: Some(text(glyph, default_style())),
                right_gutter: None,
                background: None,
                priority: 0,
                inline: None,
                virtual_text: vec![],
            })
        },

        display() {
            // The user can suppress inline body previews via the
            // kasane_lpr_show_inline_threads ui_option (e.g. when
            // using :lpr-threads as the overview surface instead).
            // Gutter glyphs from annotate() still render either way.
            if !state.show_inline {
                return vec![];
            }
            let Some((rel, side)) = resolve_path(&state.buffer_path, &state.repo_root) else {
                return vec![];
            };
            let Some(entries) = state.threads.threads_by_file.get(rel) else {
                return vec![];
            };
            let side_str = match side {
                BufferSide::New => "new",
                BufferSide::Old => "old",
            };
            // Tint the virtual row so it reads as inline annotation rather
            // than buffer content. Same low-saturation green/yellow shape
            // git-diff uses for its inline blocks.
            let row_style = theme_style_or(
                "lpr.thread.preview_bg",
                if is_dark_background() {
                    style_bg(rgb(60, 55, 30))
                } else {
                    style_bg(rgb(245, 235, 200))
                },
            );
            let pad: String = " ".repeat(512);
            let mut directives: Vec<DisplayDirective> = Vec::new();
            for t in entries {
                if t.side != side_str {
                    continue;
                }
                if t.state != "unresolved" {
                    // Resolved threads collapse — gutter glyph only,
                    // no inline preview to keep the buffer scannable.
                    continue;
                }
                // Anchor the inline preview after the LAST line of the
                // thread's range so it doesn't visually break the
                // commented region itself.
                let anchor_0 = t.end_line.saturating_sub(1);
                let lead = format!("  💬 ");
                let count = if t.comment_count > 1 {
                    format!("  ({} comments)", t.comment_count)
                } else {
                    String::new()
                };
                let prefix_atom = Atom { style: row_style.clone(), contents: lead };
                let body_atom = Atom { style: row_style.clone(), contents: t.body_preview.clone() };
                let count_atom = Atom { style: row_style.clone(), contents: count };
                let pad_atom = Atom { style: row_style.clone(), contents: pad.clone() };
                let row = element_builder::create_styled_line(&[
                    prefix_atom, body_atom, count_atom, pad_atom,
                ]);
                directives.push(DisplayDirective::InsertAfter(InterlineDirective {
                    line: anchor_0,
                    content: row,
                    priority: 0,
                }));
            }
            directives
        },

        impl {
            /// Publish the focused buffer's threaded-line map on
            /// `lpr.threads` so the scrollbar (and any future consumer)
            /// can render stripes without keeping its own thread state.
            /// Payload: `Vec<(line, code)>` where `code` is `0=unresolved`,
            /// `1=resolved` — same shape as git-diff's `git.diff.marks`.
            ///
            /// Only emits marks for the FOCUSED buffer — the scrollbar
            /// renders against the current buffer, so cross-file threads
            /// would just be noise. Buffer-name resolution mirrors
            /// annotate(): working-tree path → NEW-side, *lpr-base:*
            /// scratch → OLD-side.
            fn publish_value(topic: String) -> Option<ChannelValue> {
                if topic != "lpr.threads" { return None; }
                STATE.with(|s| {
                    let st = s.borrow();
                    let Some((rel, side)) = resolve_path(&st.buffer_path, &st.repo_root) else {
                        let (data, type_hint) = kasane_plugin_sdk::channel::serialize::<Vec<(u32, u8)>>(&vec![]);
                        return Some(ChannelValue { data, type_hint });
                    };
                    let Some(entries) = st.threads.threads_by_file.get(rel) else {
                        let (data, type_hint) = kasane_plugin_sdk::channel::serialize::<Vec<(u32, u8)>>(&vec![]);
                        return Some(ChannelValue { data, type_hint });
                    };
                    let side_str = match side {
                        BufferSide::New => "new",
                        BufferSide::Old => "old",
                    };
                    // One mark per line covered by a thread. If multiple
                    // threads overlap the same line and any are
                    // unresolved, the line gets the unresolved code —
                    // matches the visual precedence in annotate().
                    let mut by_line: std::collections::HashMap<u32, u8> = std::collections::HashMap::new();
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
                    let mut payload: Vec<(u32, u8)> = by_line.into_iter().collect();
                    payload.sort_by_key(|(l, _)| *l);
                    let (data, type_hint) = kasane_plugin_sdk::channel::serialize(&payload);
                    Some(ChannelValue { data, type_hint })
                })
            }
        },
    }
}
