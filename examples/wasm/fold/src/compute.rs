//! Pure indent-fold computation, decoupled from the WASM host so it can be
//! exercised with native unit tests via `cargo test --features test-harness`.
//!
//! Algorithm ported from Neovim's `foldlevelIndent()`
//! (`reference/nvim_fold.c:2846` in this workspace), with the resolution of
//! "undefined" levels (Vim's `-1`) folded into a single pass: blank lines and
//! `foldignore`-leading lines inherit the minimum foldlevel of their nearest
//! defined neighbours, except first/last buffer lines which always anchor at
//! `0`.
//!
//! Range emission follows Vim's "fold at level N covers consecutive lines
//! whose level ≥ N" semantics, producing one entry per (level, run) — nested
//! folds appear as multiple overlapping ranges in the output.

/// Per-line foldlevel before undefined-line resolution.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RawLevel {
    Defined(u32),
    /// Vim's `-1`: depends on surrounding lines. Set for empty lines and lines
    /// whose first non-whitespace byte is a `foldignore` character.
    Undefined,
}

/// Vim's default `foldignore`: lines starting with `#` (C preprocessor) are
/// excluded from level computation and inherit from neighbours instead.
pub const DEFAULT_FOLDIGNORE: &[char] = &[];

/// Vim's default `foldnestmax`. Anything deeper gets clamped to this.
pub const DEFAULT_FOLDNESTMAX: u32 = 20;

/// Width in cells of the leading whitespace of `line`, expanding each tab to
/// the next multiple of `shiftwidth`. Stops at the first non-whitespace byte.
pub fn leading_indent_cells(line: &str, shiftwidth: u32) -> u32 {
    let sw = shiftwidth.max(1);
    let mut col = 0u32;
    for ch in line.chars() {
        match ch {
            ' ' => col = col.saturating_add(1),
            '\t' => col = ((col / sw) + 1) * sw,
            _ => break,
        }
    }
    col
}

/// Single-line foldlevel computation, mirroring Neovim's `foldlevelIndent`.
///
/// Returns `Undefined` for empty lines and lines starting with a foldignore
/// char (after leading whitespace is skipped). Otherwise returns
/// `Defined(indent_cells / shiftwidth)`.
pub fn raw_foldlevel(line: &str, shiftwidth: u32, foldignore: &[char]) -> RawLevel {
    let trimmed = line.trim_start_matches([' ', '\t']);
    if trimmed.is_empty() {
        return RawLevel::Undefined;
    }
    if let Some(first) = trimmed.chars().next()
        && foldignore.contains(&first)
    {
        return RawLevel::Undefined;
    }
    let cells = leading_indent_cells(line, shiftwidth);
    RawLevel::Defined(cells / shiftwidth.max(1))
}

/// Compute the resolved per-line foldlevel vector for a buffer.
///
/// Two passes:
/// 1. Per-line raw foldlevel (defined or undefined)
/// 2. Resolve each undefined entry to `min(behind, ahead)` of its nearest
///    defined neighbours, with first/last buffer lines anchored at `0` and
///    runs of undefined lines with no defined neighbour on one side anchored
///    at `0` as well (matches Vim's `lnum == 1 || lnum == last` rule).
///
/// Levels are clamped to `foldnestmax`.
pub fn resolve_levels(
    lines: &[&str],
    shiftwidth: u32,
    foldignore: &[char],
    foldnestmax: u32,
) -> Vec<u32> {
    let n = lines.len();
    if n == 0 {
        return Vec::new();
    }

    let raw: Vec<RawLevel> = lines
        .iter()
        .map(|line| raw_foldlevel(line, shiftwidth, foldignore))
        .collect();

    let cap = |lvl: u32| lvl.min(foldnestmax);
    let mut out = vec![0u32; n];

    for i in 0..n {
        match raw[i] {
            RawLevel::Defined(level) => out[i] = cap(level),
            RawLevel::Undefined => {
                // First or last buffer line must be concrete per Neovim.
                if i == 0 || i == n - 1 {
                    out[i] = 0;
                    continue;
                }
                let behind = (0..i).rev().find_map(|j| match raw[j] {
                    RawLevel::Defined(l) => Some(l),
                    RawLevel::Undefined => None,
                });
                let ahead = (i + 1..n).find_map(|j| match raw[j] {
                    RawLevel::Defined(l) => Some(l),
                    RawLevel::Undefined => None,
                });
                out[i] = match (behind, ahead) {
                    (Some(b), Some(a)) => cap(b.min(a)),
                    // Only one side has a neighbour → the other side hits a
                    // boundary; per Neovim the boundary is `0`, so MIN is 0.
                    _ => 0,
                };
            }
        }
    }
    out
}

/// Walk a foldlevel vector and emit `(start, end)` half-open ranges for every
/// fold at every level. Nested folds appear as overlapping entries.
///
/// Ranges use 0-indexed buffer-line coordinates with `end` exclusive — the
/// shape the Kasane `FoldDirective` consumes directly.
pub fn ranges_from_levels(levels: &[u32]) -> Vec<(u32, u32)> {
    let mut ranges = Vec::new();
    let max_level = levels.iter().copied().max().unwrap_or(0);
    for target in 1..=max_level {
        let mut i = 0;
        while i < levels.len() {
            if levels[i] >= target {
                let start = i;
                while i < levels.len() && levels[i] >= target {
                    i += 1;
                }
                // Single-line "folds" would render as a fold over one line —
                // not useful, drop them.
                if i - start >= 2 {
                    ranges.push((start as u32, i as u32));
                }
            } else {
                i += 1;
            }
        }
    }
    // Sort by (start asc, end desc) so outer folds precede their nested children
    // at the same start line. The host's resolution layer doesn't require this
    // order, but it makes debug output more readable.
    ranges.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)));
    ranges
}

/// Convenience: end-to-end indent fold computation from buffer lines.
pub fn compute_indent_folds(lines: &[&str], shiftwidth: u32) -> Vec<(u32, u32)> {
    let levels = resolve_levels(lines, shiftwidth, DEFAULT_FOLDIGNORE, DEFAULT_FOLDNESTMAX);
    ranges_from_levels(&levels)
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------
//
// Tests are ported from Neovim's `test/functional/editor/fold_spec.lua`
// (mirrored at `reference/nvim_fold_spec.lua` in this workspace) for every
// case whose assertion exercises pure indent-fold computation on the
// post-operation buffer. The 7 `:move` tests in that file (lines 180, 195,
// 216, 233, 251, 266, 279) are intentionally skipped — they verify Vim's
// `:move`-with-existing-folds incremental update behaviour, which is a thing
// our on-demand recompute model deliberately doesn't implement.
//
// Each test names its Neovim spec origin (line in `nvim_fold_spec.lua`) and
// fixes the buffer in literal Rust strings rather than relying on lua
// `[[...]]`-style indent stripping. Default Vim/Neovim folding settings used
// throughout unless noted: `shiftwidth = 8`, `tabstop = 8`, `foldignore`
// defaulting to empty for our purposes (so blank lines still inherit but `#`
// lines participate normally — matches our chosen default).

#[cfg(test)]
mod tests {
    use super::*;

    /// Helper: compute resolved foldlevels with the defaults used by all
    /// tests in this module unless overridden.
    fn levels(lines: &[&str], shiftwidth: u32) -> Vec<u32> {
        resolve_levels(lines, shiftwidth, DEFAULT_FOLDIGNORE, DEFAULT_FOLDNESTMAX)
    }

    // -----------------------------------------------------------------------
    // Per-line primitives
    // -----------------------------------------------------------------------

    #[test]
    fn leading_indent_cells_counts_spaces() {
        assert_eq!(leading_indent_cells("    abc", 4), 4);
        assert_eq!(leading_indent_cells("abc", 4), 0);
    }

    #[test]
    fn leading_indent_cells_expands_tabs_to_shiftwidth_boundary() {
        // 1 tab with shiftwidth 8 → 8 cells
        assert_eq!(leading_indent_cells("\tabc", 8), 8);
        // 2 tabs with shiftwidth 8 → 16 cells
        assert_eq!(leading_indent_cells("\t\tabc", 8), 16);
        // 1 tab with shiftwidth 2 → 2 cells
        assert_eq!(leading_indent_cells("\tabc", 2), 2);
    }

    #[test]
    fn leading_indent_cells_mixes_spaces_and_tabs() {
        // 4 spaces then tab: col=4, tab → next multiple of 8 = 8
        assert_eq!(leading_indent_cells("    \tabc", 8), 8);
        // 1 space then tab: col=1, tab → next multiple of 8 = 8
        assert_eq!(leading_indent_cells(" \tabc", 8), 8);
    }

    #[test]
    fn raw_foldlevel_undefined_for_empty_or_whitespace_only_lines() {
        assert_eq!(raw_foldlevel("", 8, &[]), RawLevel::Undefined);
        assert_eq!(raw_foldlevel("   ", 8, &[]), RawLevel::Undefined);
        assert_eq!(raw_foldlevel("\t\t", 8, &[]), RawLevel::Undefined);
    }

    #[test]
    fn raw_foldlevel_undefined_for_foldignore_lines() {
        // Default Vim foldignore is '#' for C preprocessor lines.
        assert_eq!(raw_foldlevel("#include", 8, &['#']), RawLevel::Undefined);
        // Leading whitespace doesn't shield the marker.
        assert_eq!(raw_foldlevel("   #foo", 8, &['#']), RawLevel::Undefined);
    }

    #[test]
    fn raw_foldlevel_defined_from_indent() {
        assert_eq!(raw_foldlevel("a", 8, &[]), RawLevel::Defined(0));
        assert_eq!(raw_foldlevel("\ta", 8, &[]), RawLevel::Defined(1));
        assert_eq!(raw_foldlevel("\t\ta", 8, &[]), RawLevel::Defined(2));
    }

    // -----------------------------------------------------------------------
    // Resolved level vectors (full buffer)
    // -----------------------------------------------------------------------

    /// Ported from Neovim `fold_spec.lua:102` — "neither closes nor corrupts
    /// folds". Asserts that the post-move buffer has the expected per-line
    /// foldlevels: lines 1, 7, 13 → 0; line 4 → 2; others → 1.
    #[test]
    fn nvim_102_basic_indent_levels() {
        let lines = [
            "a",       // 1: 0
            "\ta",     // 2: 1
            "\ta",     // 3: 1
            "\t\ta",   // 4: 2
            "\ta",     // 5: 1
            "\ta",     // 6: 1
            "a",       // 7: 0
            "\ta",     // 8: 1
            "\ta",     // 9: 1
            "\ta",     // 10: 1
            "\ta",     // 11: 1
            "\ta",     // 12: 1
            "a",       // 13: 0
            "\ta",     // 14: 1
            "\ta",     // 15: 1
            "\ta",     // 16: 1
            "\ta",     // 17: 1
            "\ta",     // 18: 1
        ];
        let expected = [0, 1, 1, 2, 1, 1, 0, 1, 1, 1, 1, 1, 0, 1, 1, 1, 1, 1];
        assert_eq!(levels(&lines, 8), expected);
    }

    /// Ported from Neovim `fold_spec.lua:162` — "doesn't split a fold when
    /// the move is within it". The `:5m6` move shuffles two identical lines
    /// so the post-move buffer equals the pre-move buffer; what we actually
    /// verify is the per-line foldlevel of the (unchanged) buffer.
    #[test]
    fn nvim_162_nested_fold_levels_match_indent() {
        let lines = [
            "a",       // 0
            "\ta",     // 1
            "\ta",     // 1
            "\t\ta",   // 2
            "\t\ta",   // 2
            "\t\ta",   // 2
            "\t\ta",   // 2
            "\ta",     // 1
            "\ta",     // 1
            "a",       // 0
        ];
        let expected = [0, 1, 1, 2, 2, 2, 2, 1, 1, 0];
        assert_eq!(levels(&lines, 8), expected);
    }

    /// Ported from Neovim `fold_spec.lua:303` — "updates correctly on :read".
    /// The post-:read buffer mixes indented blocks separated by blank lines,
    /// exercising the undefined-level resolution path (blanks adopt the lower
    /// of their two neighbours, here `0`).
    #[test]
    fn nvim_303_blank_lines_inherit_lower_neighbour() {
        let lines = [
            "\ta",   // 1: 1
            "\ta",   // 2: 1
            "a",     // 3: 0
            "",      // 4: blank, undefined → min(0, 1) = 0
            "",      // 5: blank, undefined → min(0, 1) = 0
            "\ta",   // 6: 1
            "\ta",   // 7: 1
            "\ta",   // 8: 1
        ];
        let expected = [1, 1, 0, 0, 0, 1, 1, 1];
        assert_eq!(levels(&lines, 8), expected);
    }

    /// Ported from Neovim `fold_spec.lua:345` — "combines folds when removing
    /// separating space". After the 3-line separator block is deleted, the
    /// remaining 5 indented lines form a single contiguous fold at level 1.
    #[test]
    fn nvim_345_combine_fold_after_separator_removed() {
        let lines = [
            "\ta", "\ta", "\ta", "\ta", "\ta",
        ];
        let expected = [1, 1, 1, 1, 1];
        assert_eq!(levels(&lines, 8), expected);
        // And: the emitted range collapses to a single level-1 fold.
        let ranges = ranges_from_levels(&levels(&lines, 8));
        assert_eq!(ranges, vec![(0, 5)]);
    }

    /// Ported from Neovim `fold_spec.lua:486` — "fdm=indent updates correctly
    /// with visual blockwise insertion #22898". After two 2-space-indented
    /// lines are produced by the visual-block insert, both sit at foldlevel
    /// 1 with `shiftwidth=2`.
    #[test]
    fn nvim_486_visual_blockwise_insertion_levels() {
        let lines = [
            "  a", // 1: 2 spaces / sw=2 → level 1
            "  b", // 2: same
        ];
        let expected = [1, 1];
        assert_eq!(levels(&lines, 2), expected);
    }

    /// Ported from Neovim `fold_spec.lua:497` — "fdm=indent doesn't open
    /// folds when inserting lower foldlevel line". We verify the post-insert
    /// foldlevels (second assertion block in the lua test); the first block
    /// asserts pre-insert levels, which our compute also reproduces (covered
    /// by `nvim_497_pre_insert_levels`).
    #[test]
    fn nvim_497_post_insert_levels() {
        let lines = [
            "  insert an unindented line under this line", // 1: 1
            "a",                                            // 2: 0
            "  keep the lines under this line folded",     // 3: 1
            "    keep this line folded 1",                  // 4: 2
            "    keep this line folded 2",                  // 5: 2
        ];
        let expected = [1, 0, 1, 2, 2];
        assert_eq!(levels(&lines, 2), expected);
    }

    /// Companion to `nvim_497_post_insert_levels`: the pre-insert buffer
    /// (before the `oa<Esc>` injection) has the test's first assertion block:
    /// lines 1-2 at level 1, lines 3-4 at level 2.
    #[test]
    fn nvim_497_pre_insert_levels() {
        let lines = [
            "  insert an unindented line under this line",
            "  keep the lines under this line folded",
            "    keep this line folded 1",
            "    keep this line folded 2",
            "",
            "    .",
            "",
        ];
        // Lines 1-2: level 1; lines 3-4: level 2; blank line 5 resolves to
        // min(2, 2) = 2 (between two level-2 lines); line 6 (".") is level 2;
        // trailing blank at last position anchors to 0.
        let expected = [1, 1, 2, 2, 2, 2, 0];
        assert_eq!(levels(&lines, 2), expected);
    }

    // -----------------------------------------------------------------------
    // Range emission
    // -----------------------------------------------------------------------

    #[test]
    fn ranges_nested_indent_yields_outer_and_inner() {
        // levels: 0,1,2,2,2,1,0
        let levels = vec![0, 1, 2, 2, 2, 1, 0];
        let ranges = ranges_from_levels(&levels);
        // Level-1 run: lines 1..6 (inclusive 1-5, exclusive 6)
        // Level-2 run: lines 2..5 (inclusive 2-4, exclusive 5)
        assert!(ranges.contains(&(1, 6)));
        assert!(ranges.contains(&(2, 5)));
        assert_eq!(ranges.len(), 2);
    }

    #[test]
    fn ranges_skips_single_line_folds() {
        // A single foldlevel-1 line between zeros is not a useful fold.
        let levels = vec![0, 1, 0];
        let ranges = ranges_from_levels(&levels);
        assert!(ranges.is_empty());
    }

    #[test]
    fn ranges_empty_for_all_zeros() {
        let levels = vec![0, 0, 0, 0];
        assert!(ranges_from_levels(&levels).is_empty());
    }

    #[test]
    fn ranges_clamps_to_foldnestmax() {
        // 25 spaces, sw=1 → raw level 25, capped to default foldnestmax 20.
        let lines = [" ".repeat(25) + "a"];
        let levels = resolve_levels(
            &lines.iter().map(|s| s.as_str()).collect::<Vec<_>>(),
            1,
            &[],
            DEFAULT_FOLDNESTMAX,
        );
        assert_eq!(levels, vec![20]);
    }

    #[test]
    fn ranges_first_and_last_undefined_anchor_at_zero() {
        let lines = ["", "\ta", "\ta", ""];
        let levels = levels(&lines, 8);
        // First and last blanks anchor to 0; middle lines are level 1.
        assert_eq!(levels, vec![0, 1, 1, 0]);
    }

    #[test]
    fn compute_indent_folds_end_to_end() {
        let lines = ["a", "\tb", "\tc", "a"];
        let ranges = compute_indent_folds(&lines, 8);
        // Single level-1 fold over lines 1..3 (b, c).
        assert_eq!(ranges, vec![(1, 3)]);
    }
}

#[cfg(test)]
mod fixture_tests {
    use super::*;

    #[test]
    fn four_space_indent_with_shiftwidth_8_produces_no_ranges() {
        let lines = vec![
            "fn main() {",
            "    if let Some(x) = get() {",
            "        for item in x {",
            "        }",
            "    }",
            "}",
        ];
        let levels = resolve_levels(&lines, 8, DEFAULT_FOLDIGNORE, DEFAULT_FOLDNESTMAX);
        let ranges = ranges_from_levels(&levels);
        assert!(ranges.is_empty(), "shiftwidth=8 collapses 4-space indentation to level 0, expected no ranges, got {ranges:?}");
    }

    #[test]
    fn four_space_indent_with_shiftwidth_4_produces_ranges() {
        let lines = vec![
            "fn main() {",
            "    if let Some(x) = get() {",
            "        for item in x {",
            "        }",
            "    }",
            "}",
        ];
        let levels = resolve_levels(&lines, 4, DEFAULT_FOLDIGNORE, DEFAULT_FOLDNESTMAX);
        let ranges = ranges_from_levels(&levels);
        assert!(!ranges.is_empty(), "shiftwidth=4 should produce ranges for 4-space indented code, got none");
    }
}
