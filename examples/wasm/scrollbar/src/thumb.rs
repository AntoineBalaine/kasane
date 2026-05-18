//! Pure scrollbar geometry — splitting the visible-region calculation out
//! from the host glue keeps the math testable.
//!
//! Given the buffer line count, the visible line range, and the height
//! of the scrollbar column, return the inclusive range of rows that
//! should render as "thumb".

/// Inclusive thumb-row range. `start_row` and `end_row` are 0-indexed
/// row positions in the rendered scrollbar column. `start_row > end_row`
/// is impossible by construction; both equal means a 1-row thumb.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ThumbRange {
    pub start_row: u16,
    pub end_row: u16,
}

/// Compute the thumb row range.
///
/// - `total_lines`: total lines in the buffer (>= 0).
/// - `visible_start`: first visible buffer line (0-indexed, < total_lines).
/// - `visible_end`: one past the last visible line (`visible_start..visible_end`).
/// - `bar_height`: scrollbar column height in cells (>= 1).
///
/// Returns `None` when the bar would degenerate (height 0, or no
/// content). When the entire buffer fits on screen the thumb spans the
/// full bar.
pub fn thumb_range(
    total_lines: u32,
    visible_start: u32,
    visible_end: u32,
    bar_height: u16,
) -> Option<ThumbRange> {
    if bar_height == 0 || total_lines == 0 {
        return None;
    }
    if visible_end <= visible_start {
        return None;
    }

    // Whole buffer fits.
    if visible_end >= total_lines && visible_start == 0 {
        return Some(ThumbRange {
            start_row: 0,
            end_row: bar_height - 1,
        });
    }

    let bar = bar_height as u64;
    let total = total_lines as u64;

    // Map [visible_start, visible_end) to [start_row, end_row].
    // Clamp visible_end to total so the thumb never overflows.
    let v_end_clamped = (visible_end as u64).min(total);

    // Use rounded integer math: row = start * bar / total.
    let raw_start = (visible_start as u64 * bar) / total;
    // For end_row, use ceiling to ensure the thumb covers at least one row
    // and reaches the bottom when v_end_clamped == total.
    let raw_end_excl = (v_end_clamped * bar + total - 1) / total; // ceil
    let raw_end = raw_end_excl.saturating_sub(1);

    let start_row = raw_start.min(bar - 1) as u16;
    let mut end_row = raw_end.min(bar - 1) as u16;
    if end_row < start_row {
        end_row = start_row;
    }
    Some(ThumbRange { start_row, end_row })
}

/// `true` if `row` is inside the thumb range.
pub fn is_thumb_row(thumb: Option<ThumbRange>, row: u16) -> bool {
    match thumb {
        Some(t) => row >= t.start_row && row <= t.end_row,
        None => false,
    }
}

/// Map a clicked scrollbar row back to a buffer line. Used by
/// drag-to-scroll: given the row the user clicked (0-indexed within
/// the bar) and the bar geometry, return the 1-indexed line number to
/// jump to. The line is the *first* line that would correspond to the
/// thumb starting at this row.
pub fn row_to_buffer_line(row: u16, bar_height: u16, total_lines: u32) -> u32 {
    if bar_height == 0 || total_lines == 0 {
        return 1;
    }
    let row = row.min(bar_height - 1);
    // Map row position to buffer line: row=0 → 1, row=last → total_lines.
    let line = ((row as u64) * (total_lines as u64) / (bar_height as u64)) as u32;
    line.saturating_add(1).min(total_lines)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_buffer_returns_none() {
        assert!(thumb_range(0, 0, 0, 24).is_none());
    }

    #[test]
    fn zero_bar_height_returns_none() {
        assert!(thumb_range(100, 0, 24, 0).is_none());
    }

    #[test]
    fn whole_buffer_visible_thumb_fills_bar() {
        let t = thumb_range(20, 0, 20, 10).unwrap();
        assert_eq!(t.start_row, 0);
        assert_eq!(t.end_row, 9);
    }

    #[test]
    fn top_of_buffer_thumb_at_top() {
        // 100 lines total, visible 0..24, bar height 24.
        let t = thumb_range(100, 0, 24, 24).unwrap();
        assert_eq!(t.start_row, 0);
        // Visible window covers ~24% of the buffer → thumb ~6 rows tall.
        assert!(t.end_row >= 5 && t.end_row <= 6, "end_row={}", t.end_row);
    }

    #[test]
    fn bottom_of_buffer_thumb_at_bottom() {
        // 100 lines, visible 76..100, bar 24.
        let t = thumb_range(100, 76, 100, 24).unwrap();
        assert_eq!(t.end_row, 23, "thumb reaches bottom row");
        assert!(t.start_row >= 17 && t.start_row <= 19, "start={}", t.start_row);
    }

    #[test]
    fn middle_of_buffer_thumb_in_middle() {
        // 100 lines, visible 38..62, bar 24.
        let t = thumb_range(100, 38, 62, 24).unwrap();
        // Thumb should be around the middle of the bar.
        let mid = (t.start_row + t.end_row) / 2;
        assert!(mid >= 10 && mid <= 13, "mid_row={}", mid);
    }

    #[test]
    fn thumb_at_least_one_row_for_tiny_visible() {
        // Massive buffer, tiny visible window: thumb must still exist.
        let t = thumb_range(100_000, 0, 24, 24).unwrap();
        assert!(t.end_row >= t.start_row);
    }

    #[test]
    fn thumb_clamps_to_bar_bounds() {
        // Edge: visible_end exceeds total (shouldn't happen in practice
        // but the function must not panic or overflow).
        let t = thumb_range(50, 30, 100, 10).unwrap();
        assert!(t.end_row < 10);
        assert!(t.start_row < 10);
        assert!(t.start_row <= t.end_row);
    }

    #[test]
    fn empty_visible_returns_none() {
        // visible_end == visible_start: no visible region.
        assert!(thumb_range(100, 5, 5, 24).is_none());
    }

    #[test]
    fn row_to_buffer_line_endpoints() {
        // bar_height=10, 100 lines: row 0 → line 1, row 9 → line 91 (≈end).
        assert_eq!(row_to_buffer_line(0, 10, 100), 1);
        assert_eq!(row_to_buffer_line(9, 10, 100), 91);
        // Clamped past the end.
        assert_eq!(row_to_buffer_line(20, 10, 100), 91);
    }

    #[test]
    fn row_to_buffer_line_safe_when_empty() {
        assert_eq!(row_to_buffer_line(5, 10, 0), 1);
        assert_eq!(row_to_buffer_line(5, 0, 100), 1);
    }

    #[test]
    fn row_to_buffer_line_caps_at_total() {
        // row clamps to bar_height-1=9 → 9*50/10 + 1 = 46. Past-end click
        // can't exceed `total_lines`.
        assert_eq!(row_to_buffer_line(99, 10, 50), 46);
    }

    #[test]
    fn is_thumb_row_basic() {
        let t = Some(ThumbRange { start_row: 5, end_row: 9 });
        assert!(!is_thumb_row(t, 4));
        assert!(is_thumb_row(t, 5));
        assert!(is_thumb_row(t, 7));
        assert!(is_thumb_row(t, 9));
        assert!(!is_thumb_row(t, 10));
        assert!(!is_thumb_row(None, 0));
    }
}
