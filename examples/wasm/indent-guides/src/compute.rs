//! Pure logic for computing indent-guide placement on a single line.
//!
//! Split out from the WIT-bound `annotate_line` body so it can be unit
//! tested without a WASM host. The plugin glue maps the plan into
//! `InlineOp::HideRange` + `InlineOp::Insert` pairs.

/// Result of scanning a line's leading whitespace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeadingWhitespace<'a> {
    /// The original leading-whitespace bytes (spaces and tabs).
    pub bytes: &'a [u8],
    /// Total visual column width of the leading whitespace
    /// (tabs expand to the next multiple of `indent_w`).
    pub column_depth: usize,
    /// True if the entire line is whitespace (or empty).
    pub all_whitespace: bool,
}

/// Walk leading whitespace, expanding tabs against `indent_w`.
///
/// `indent_w` doubles as the tab stop width — matching common indent-guide
/// behavior where guides land on indent boundaries regardless of tab size.
pub fn scan_leading_whitespace<'a>(line: &'a str, indent_w: usize) -> LeadingWhitespace<'a> {
    let bytes = line.as_bytes();
    let mut col = 0usize;
    let mut idx = 0usize;
    while idx < bytes.len() {
        match bytes[idx] {
            b' ' => {
                col += 1;
                idx += 1;
            }
            b'\t' => {
                let next = ((col / indent_w) + 1) * indent_w;
                col = next;
                idx += 1;
            }
            _ => break,
        }
    }
    LeadingWhitespace {
        bytes: &bytes[..idx],
        column_depth: col,
        all_whitespace: idx == bytes.len(),
    }
}

/// One cell in a replacement run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cell {
    pub is_guide: bool,
    /// 1-indexed indent level the guide stands for (`col / indent_w`).
    /// Zero when `is_guide` is false; consumers ignore it then.
    pub level: u32,
}

/// One whitespace byte to replace, with the cells it expands to.
///
/// A space byte yields `cells.len() == 1`. A tab byte yields one cell
/// per visual column the tab spans.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuideEdit {
    /// Byte offset in the line where this whitespace byte starts.
    pub byte_start: u32,
    /// `byte_start + 1` (each whitespace byte is 1 byte; we don't
    /// touch multi-byte chars).
    pub byte_end: u32,
    /// Visual cells produced by replacing the original byte.
    pub cells: Vec<Cell>,
}

/// Produce the list of edits that draw guides on the given leading
/// whitespace. Edits are returned in byte order. Returns empty when no
/// guide column lies within the line's indent depth.
pub fn plan_guides(lw: &LeadingWhitespace, indent_w: usize) -> Vec<GuideEdit> {
    let mut edits = Vec::new();
    if indent_w == 0 || lw.column_depth < indent_w {
        return edits;
    }
    let depth = lw.column_depth;
    let mut col = 0usize;
    for (idx, &b) in lw.bytes.iter().enumerate() {
        match b {
            b' ' => {
                let touched = col > 0 && col % indent_w == 0 && col < depth;
                if touched {
                    edits.push(GuideEdit {
                        byte_start: idx as u32,
                        byte_end: (idx + 1) as u32,
                        cells: vec![Cell {
                            is_guide: true,
                            level: (col / indent_w) as u32,
                        }],
                    });
                }
                col += 1;
            }
            b'\t' => {
                let next = ((col / indent_w) + 1) * indent_w;
                let span = next - col;
                let mut any_guide = false;
                let mut cells = Vec::with_capacity(span);
                for i in 0..span {
                    let at = col + i;
                    let is_guide = at > 0 && at % indent_w == 0 && at < depth;
                    if is_guide {
                        any_guide = true;
                    }
                    cells.push(Cell {
                        is_guide,
                        level: if is_guide { (at / indent_w) as u32 } else { 0 },
                    });
                }
                if any_guide {
                    edits.push(GuideEdit {
                        byte_start: idx as u32,
                        byte_end: (idx + 1) as u32,
                        cells,
                    });
                }
                col = next;
            }
            _ => break,
        }
    }
    edits
}

#[cfg(test)]
mod tests {
    use super::*;

    fn guide_cols(line: &str, indent_w: usize) -> Vec<usize> {
        let lw = scan_leading_whitespace(line, indent_w);
        let plan = plan_guides(&lw, indent_w);
        let mut cols = Vec::new();
        for edit in &plan {
            // Reconstruct visual column for each guide cell by re-walking.
            // For verification we just count cells preceding a guide in the run.
            // This is approximate; precise column verification is below in
            // dedicated tests.
            for (i, cell) in edit.cells.iter().enumerate() {
                if cell.is_guide {
                    // best-effort: store byte_start + intra-cell offset
                    cols.push(edit.byte_start as usize + i);
                }
            }
        }
        cols
    }

    #[test]
    fn no_indent_no_guides() {
        let lw = scan_leading_whitespace("hello", 4);
        assert_eq!(lw.column_depth, 0);
        assert!(plan_guides(&lw, 4).is_empty());
    }

    #[test]
    fn shallow_indent_no_guide() {
        // 3 spaces — less than indent_w=4, no guide column reached.
        let lw = scan_leading_whitespace("   x", 4);
        assert_eq!(lw.column_depth, 3);
        assert!(plan_guides(&lw, 4).is_empty());
    }

    #[test]
    fn one_indent_one_guide_at_col_zero() {
        // 4 spaces — depth=4. Guide columns < depth: only col 0 (excluded
        // because col > 0 is required). So no guides.
        let lw = scan_leading_whitespace("    x", 4);
        assert_eq!(lw.column_depth, 4);
        assert!(plan_guides(&lw, 4).is_empty());
    }

    #[test]
    fn two_indents_one_guide_at_col_4() {
        // 8 spaces — depth=8. Guide cols in (0, 8) at multiples of 4: just col 4.
        let lw = scan_leading_whitespace("        x", 4);
        let plan = plan_guides(&lw, 4);
        assert_eq!(plan.len(), 1);
        let e = &plan[0];
        assert_eq!(e.byte_start, 4);
        assert_eq!(e.byte_end, 5);
        assert_eq!(e.cells, vec![Cell { is_guide: true, level: 1 }]);
    }

    #[test]
    fn three_indents_two_guides() {
        // 12 spaces — depth=12. Guides at cols 4 and 8.
        let lw = scan_leading_whitespace("            x", 4);
        let plan = plan_guides(&lw, 4);
        assert_eq!(plan.len(), 2);
        assert_eq!(plan[0].byte_start, 4);
        assert_eq!(plan[0].cells, vec![Cell { is_guide: true, level: 1 }]);
        assert_eq!(plan[1].byte_start, 8);
        assert_eq!(plan[1].cells, vec![Cell { is_guide: true, level: 2 }]);
    }

    #[test]
    fn tab_indent_one_tab_no_guide() {
        // Single tab → col 4. Depth=4, no guide cols in (0,4).
        let lw = scan_leading_whitespace("\tx", 4);
        assert_eq!(lw.column_depth, 4);
        assert!(plan_guides(&lw, 4).is_empty());
    }

    #[test]
    fn tab_indent_two_tabs_one_guide() {
        // Two tabs → col 8. Guide col 4 lies inside the second tab's span.
        let lw = scan_leading_whitespace("\t\tx", 4);
        let plan = plan_guides(&lw, 4);
        assert_eq!(plan.len(), 1);
        let e = &plan[0];
        assert_eq!(e.byte_start, 1, "second tab is at byte 1");
        assert_eq!(e.byte_end, 2);
        // Tab at col 4 spans cols 4..8. Guide at col 4.
        assert_eq!(
            e.cells,
            vec![
                Cell { is_guide: true, level: 1 },
                Cell { is_guide: false, level: 0 },
                Cell { is_guide: false, level: 0 },
                Cell { is_guide: false, level: 0 },
            ]
        );
    }

    #[test]
    fn mixed_tab_then_spaces() {
        // \t + 4 spaces → col 4 then 5,6,7,8. Depth=8.
        // Guide cols in (0,8): col 4. Col 4 is the boundary between tab
        // (ends at col 4) and the first space (starts at col 4).
        // Per the algorithm, col 4 is the *space's* col after the tab
        // ends. So the guide lands on the space at byte 1, not the tab.
        let lw = scan_leading_whitespace("\t    x", 4);
        assert_eq!(lw.column_depth, 8);
        let plan = plan_guides(&lw, 4);
        assert_eq!(plan.len(), 1);
        assert_eq!(plan[0].byte_start, 1, "space immediately after tab");
        assert_eq!(plan[0].cells, vec![Cell { is_guide: true, level: 1 }]);
    }

    #[test]
    fn whitespace_only_line_skipped_by_caller() {
        let lw = scan_leading_whitespace("    ", 4);
        assert!(lw.all_whitespace);
        // plan_guides itself doesn't filter; the plugin layer does.
    }

    #[test]
    fn indent_w_one_no_guides_below_col_one() {
        // indent_w=1 ⇒ every column is a guide column (col>0 && col%1==0).
        // Depth=3, guides at cols 1,2.
        let lw = scan_leading_whitespace("   x", 1);
        let plan = plan_guides(&lw, 1);
        assert_eq!(plan.len(), 2);
        assert_eq!(plan[0].byte_start, 1);
        assert_eq!(plan[1].byte_start, 2);
    }

    #[test]
    fn indent_w_zero_returns_empty() {
        let lw = scan_leading_whitespace("    x", 0);
        assert!(plan_guides(&lw, 0).is_empty());
    }

    // Sanity: ensure guide_cols helper behaves; mostly here so the test
    // module compiles with a non-trivial use of all-the-fields.
    #[test]
    fn guide_cols_helper_is_consistent() {
        let cols = guide_cols("        x", 4);
        assert_eq!(cols.len(), 1);
    }
}
