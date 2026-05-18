//! lpr_diff — branch-vs-branch inline diff overlay for an active
//! local-pr-review session.
//!
//! Reads two ui_options:
//!
//! - `kasane_lpr_repo_root` — absolute path of the review repo, used
//!   to translate the focused buffer's absolute path into the
//!   repo-relative key that `kasane_lpr_diff_hunks` is indexed by.
//! - `kasane_lpr_diff_hunks` — JSON dict `{ "<rel-path>": [<Hunk>] }`
//!   where each Hunk matches `kasane_lpr_protocol::Hunk`. The kakrc
//!   refreshes the per-file slot when the user switches buffers.
//!
//! Rendering pattern lifted from the git-diff plugin (same gutter
//! glyphs, same red-tinted virtual rows for removed-from-base
//! content) — the only difference is the data source: git-diff
//! shells out per-buffer to `git diff -U0 -- <file>`, lpr_diff reads
//! pre-parsed hunks pushed by the daemon via the kakrc.

#![cfg_attr(target_arch = "wasm32", allow(dead_code))]

#[cfg(target_arch = "wasm32")]
mod plugin {
    use kasane_lpr_protocol::Hunk;
    use serde::Deserialize;
    use std::collections::HashMap;

    /// Per-line classification used by the gutter renderer. Mirrors
    /// git-diff's `Mark` — kept private to this crate since the kak
    /// host doesn't need it over the wire.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Mark {
        Added,
        Modified,
        DeletionMarker,
    }

    #[derive(Debug, Default, Deserialize)]
    struct DiffPayload {
        #[serde(flatten)]
        by_file: HashMap<String, Vec<Hunk>>,
    }

    /// Decode the publisher's payload. The kakrc encodes the JSON
    /// dict as URL-safe base64 without padding — kak's ui_options
    /// strmap is space-delimited AND values containing '=' get
    /// silently dropped (the '=' is parsed as a key/value separator).
    /// URL-safe-no-pad avoids both: no spaces, no '='.
    ///
    /// Falls back to treating the input as raw JSON for the test
    /// harness, which sets options directly without going through
    /// kak's strmap serializer.
    fn parse_payload(raw: &str) -> DiffPayload {
        if raw.is_empty() {
            return DiffPayload::default();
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

    /// Strip repo_root prefix from an absolute buffer path. Returns
    /// None for buffers outside the repo (the lpr_diff overlay is
    /// only meaningful for files under review).
    fn buffer_rel<'a>(buffile: &'a str, repo_root: &str) -> Option<&'a str> {
        if repo_root.is_empty() {
            return None;
        }
        let rest = buffile.strip_prefix(repo_root)?;
        let rel = rest.trim_start_matches('/');
        if rel.is_empty() { None } else { Some(rel) }
    }

    /// Map hunks → per-line marks. Identical classification rules to
    /// git-diff: a mixed hunk's first `min(removed, added)` new lines
    /// are Modified, the rest are Added; pure-add hunks mark every
    /// new line Added; pure-deletion hunks place one DeletionMarker
    /// on `new_start` (or line 1 if new_start == 0).
    fn marks_for_hunks(hunks: &[Hunk]) -> HashMap<u32, Mark> {
        let mut out = HashMap::new();
        for h in hunks {
            let n_added = h.added.len() as u32;
            let n_removed = h.removed.len() as u32;
            if n_added == 0 && n_removed > 0 {
                let line = if h.new_start == 0 { 1 } else { h.new_start };
                out.insert(line, Mark::DeletionMarker);
            } else if n_added > 0 {
                let modified_count = n_removed.min(n_added);
                for i in 0..n_added {
                    let mark = if i < modified_count {
                        Mark::Modified
                    } else {
                        Mark::Added
                    };
                    out.insert(h.new_start + i, mark);
                }
            }
        }
        out
    }

    /// Anchor + removed-content pairs for the inline virtual rows.
    /// Anchors at `new_start` (the modified line), matching git-diff's
    /// fix for EOF-anchored hunks being dropped by the renderer.
    fn inline_removals(hunks: &[Hunk]) -> Vec<(u32, Vec<String>)> {
        let mut out = Vec::new();
        for h in hunks {
            if h.removed.is_empty() {
                continue;
            }
            let anchor = if h.new_count == 0 {
                if h.new_start == 0 { 1 } else { h.new_start }
            } else {
                h.new_start
            };
            out.push((anchor, h.removed.clone()));
        }
        out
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

    fn pick_bg(
        subtle_dark: (u8, u8, u8),
        saturated_dark: (u8, u8, u8),
        subtle_light: (u8, u8, u8),
        saturated_light: (u8, u8, u8),
    ) -> Style {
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
                    (35, 75, 40),
                    (60, 130, 70),
                    (200, 235, 200),
                    (190, 230, 195),
                ),
            )),
            Mark::DeletionMarker => None,
        }
    }

    fn removed_bg_style() -> Style {
        theme_style_or(
            "git.diff.removed_bg",
            pick_bg(
                (85, 35, 40),
                (140, 60, 65),
                (245, 215, 215),
                (240, 200, 200),
            ),
        )
    }

    kasane_plugin_sdk::define_plugin! {
        manifest: "kasane-plugin.kdl",

        state {
            #[bind(
                host_state::get_ui_option("kasane_lpr_diff_hunks").unwrap_or_default(),
                on: dirty::OPTIONS
            )]
            raw_payload: String = String::new(),

            #[bind(
                host_state::get_ui_option("kasane_lpr_repo_root").unwrap_or_default(),
                on: dirty::OPTIONS
            )]
            repo_root: String = String::new(),

            #[bind(host_state::get_buffer_file_path().unwrap_or_default(), on: dirty::OPTIONS)]
            file_path: String = String::new(),

            // Computed per refresh from raw_payload + file_path + repo_root.
            marks: HashMap<u32, Mark> = HashMap::new(),
            removals: Vec<(u32, Vec<String>)> = Vec::new(),
        },

        on_state_changed_effects(flags) {
            let _ = flags;
            let payload = parse_payload(&state.raw_payload);
            let rel = buffer_rel(&state.file_path, &state.repo_root);
            let hunks_for_buffer: Vec<Hunk> = rel
                .and_then(|r| payload.by_file.get(r).cloned())
                .unwrap_or_default();
            state.marks = marks_for_hunks(&hunks_for_buffer);
            state.removals = inline_removals(&hunks_for_buffer);
            KakouneSideEffects {
                redraw: 0,
                commands: vec![],
                scroll_plans: vec![],
            }
        },

        annotate(line, _ctx) {
            // Always run — gutter glyphs + line tints are the "always
            // on for files under review" experience. If the user wants
            // them off, the kakrc clears `kasane_lpr_diff_hunks`.
            let line_1 = line.saturating_add(1) as u32;
            let mark = *state.marks.get(&line_1)?;

            let left_gutter = Some(text(mark_glyph(mark), mark_style(mark)));
            let background = mark_bg_style(mark).map(|bg| BackgroundLayer {
                style: bg,
                z_order: 0,
                blend_opaque: false,
            });
            Some(LineAnnotation {
                left_gutter,
                right_gutter: None,
                background,
                priority: 0,
                inline: None,
                virtual_text: vec![],
            })
        },

        display() {
            if state.removals.is_empty() {
                return vec![];
            }
            let row_style = removed_bg_style();
            let pad: String = " ".repeat(512);
            let mut directives: Vec<DisplayDirective> = Vec::new();
            for (anchor_1, lines_) in &state.removals {
                let anchor_0 = anchor_1.saturating_sub(1);
                for old in lines_ {
                    let prefix_atom = Atom {
                        style: row_style.clone(),
                        contents: "- ".into(),
                    };
                    let body_atom = Atom {
                        style: row_style.clone(),
                        contents: old.clone(),
                    };
                    let pad_atom = Atom {
                        style: row_style.clone(),
                        contents: pad.clone(),
                    };
                    let row = element_builder::create_styled_line(&[
                        prefix_atom, body_atom, pad_atom,
                    ]);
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
