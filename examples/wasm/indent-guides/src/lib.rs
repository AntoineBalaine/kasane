//! Indent guides — vertical bars on whitespace at each indent level.
//!
//! For each visible line, replaces leading whitespace at columns
//! `indent_w, 2*indent_w, ...` (less than the line's own indent depth)
//! with a `│` glyph, leaving the surrounding cells as spaces.
//!
//! ## Style modes
//!
//! - `"rainbow"` (default): each indent level gets a different colour from
//!   a 7-entry palette, cycled with `level % 7`. Palette entries are theme
//!   tokens `indent.guide.1` … `indent.guide.7`; if a token isn't defined,
//!   the plugin falls back to the indent-blankline.nvim One Dark default
//!   palette (red, yellow, blue, orange, green, violet, cyan).
//! - `"monochrome"`: every guide uses a single theme token `indent.guide`.
//!   Useful when rainbow is too noisy for the user's eyes / terminal.
//!
//! Lines that are entirely whitespace are skipped (the indent level is
//! ambiguous; this matches most indent-guide implementations).

#![cfg_attr(target_arch = "wasm32", allow(dead_code))]

pub mod compute;

#[cfg(target_arch = "wasm32")]
mod plugin {
    use crate::compute::{plan_guides, scan_leading_whitespace};

    /// Number of palette slots we cycle through. Six was chosen because the
    /// 16-colour ANSI table only offers six maximally-distinct hues (red,
    /// yellow, green, cyan, blue, magenta) once white/black variants are
    /// excluded — those would clash with default text and dim guides.
    const PALETTE_LEN: usize = 6;

    /// Rainbow defaults: ANSI named colours so the palette renders distinctly
    /// in any terminal, including 8/16-colour and 256-colour-only setups
    /// where 24-bit pastels collapse to near-indistinguishable warm tones.
    /// Users with truecolor terminals can override per slot via the theme
    /// tokens `indent.guide.{1..6}` (any face spec — RGB, hex, etc).
    const DEFAULT_RAINBOW: [NamedColor; PALETTE_LEN] = [
        NamedColor::BrightRed,
        NamedColor::BrightYellow,
        NamedColor::BrightGreen,
        NamedColor::BrightCyan,
        NamedColor::BrightBlue,
        NamedColor::BrightMagenta,
    ];

    fn rainbow_style_for(level: u32) -> Style {
        let idx = ((level.saturating_sub(1)) as usize) % PALETTE_LEN;
        let token = match idx {
            0 => "indent.guide.1",
            1 => "indent.guide.2",
            2 => "indent.guide.3",
            3 => "indent.guide.4",
            4 => "indent.guide.5",
            _ => "indent.guide.6",
        };
        theme_style_or(token, style_fg(named(DEFAULT_RAINBOW[idx])))
    }

    fn monochrome_style() -> Style {
        theme_style_or(
            "indent.guide",
            style_fg(if is_dark_background() {
                rgb(108, 112, 128)
            } else {
                rgb(160, 160, 175)
            }),
        )
    }

    kasane_plugin_sdk::define_plugin! {
        manifest: "kasane-plugin.kdl",

        state {
            #[bind(
                host_state::get_setting_integer("indent_width")
                    .map(|n| n as u32)
                    .or_else(|| host_state::get_config_string("indentwidth")
                        .and_then(|s| s.parse().ok()))
                    .unwrap_or(4),
                on: dirty::OPTIONS | dirty::SETTINGS
            )]
            indent_width: u32 = 4,

            // "rainbow" (default) or "monochrome".
            #[bind(
                host_state::get_setting_string("style")
                    .unwrap_or_else(|| "rainbow".to_string()),
                on: dirty::SETTINGS
            )]
            style: String = "rainbow".to_string(),
        },

        annotate(line, _ctx) {
            let text = host_state::get_line_text(line)?;
            let indent_w = state.indent_width.max(1) as usize;
            let lw = scan_leading_whitespace(&text, indent_w);
            if lw.all_whitespace || lw.column_depth == 0 {
                return None;
            }
            let plan = plan_guides(&lw, indent_w);
            if plan.is_empty() {
                return None;
            }

            let rainbow = state.style.as_str() == "rainbow";
            // Cache the active style set once per annotate() call so we don't
            // hammer the host on every cell.
            let mono = monochrome_style();
            let palette: [Style; PALETTE_LEN] = if rainbow {
                [
                    rainbow_style_for(1),
                    rainbow_style_for(2),
                    rainbow_style_for(3),
                    rainbow_style_for(4),
                    rainbow_style_for(5),
                    rainbow_style_for(6),
                ]
            } else {
                [
                    mono.clone(), mono.clone(), mono.clone(),
                    mono.clone(), mono.clone(), mono.clone(),
                ]
            };
            let space_style = default_style();

            // Host invariant INV-INLINE-1: ops must be sorted by sort_key,
            // which orders Insert (variant 0) before Hide (variant 1) at the
            // same byte position. Emit Insert first per edit to satisfy it.
            let mut ops: Vec<InlineOp> = Vec::with_capacity(plan.len() * 2);
            for edit in &plan {
                let mut atoms: Vec<Atom> = Vec::with_capacity(edit.cells.len());
                for cell in &edit.cells {
                    if cell.is_guide {
                        let idx = ((cell.level.saturating_sub(1)) as usize) % PALETTE_LEN;
                        let mut style = palette[idx].clone();
                        // Terminals don't have alpha. The closest approximation is
                        // the SGR `dim` attribute, which most terminals render as
                        // ~50% intensity of the active colour. Combined with the
                        // ANSI palette this softens the rainbow without losing
                        // hue distinction.
                        style.dim = true;
                        atoms.push(Atom { style, contents: "│".into() });
                    } else {
                        atoms.push(Atom { style: space_style.clone(), contents: " ".into() });
                    }
                }
                ops.push(InlineOp::Insert(InsertOp {
                    at: edit.byte_start,
                    content: atoms,
                }));
                ops.push(InlineOp::HideRange(HideRangeOp {
                    start: edit.byte_start,
                    end: edit.byte_end,
                }));
            }

            Some(LineAnnotation {
                left_gutter: None,
                right_gutter: None,
                background: None,
                priority: -10,
                inline: Some(InlineDecoration { ops }),
                virtual_text: vec![],
            })
        },
    }
}
