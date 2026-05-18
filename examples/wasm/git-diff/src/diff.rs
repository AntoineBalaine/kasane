//! Pure unified-diff parser for `git diff -U0` output.
//!
//! We emit a flat hunk list per file. Each hunk carries:
//! - the NEW-side line range (1-indexed),
//! - the lines deleted from OLD, and
//! - the lines inserted in NEW.
//!
//! Then a higher-level pass classifies each NEW line as `Added`,
//! `Modified`, or `DeletionMarker` (rendered on the line above a
//! pure-deletion block).

use std::collections::HashMap;

/// One hunk of a unified diff (post-parse, indexed for rendering).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hunk {
    /// 1-indexed first line in NEW (post-diff) the hunk affects. For a
    /// pure-deletion hunk where NEW count == 0, this is the line *after*
    /// which the deletion appears (kept as the raw `-N,0 +M,0` value).
    pub new_start: u32,
    /// Number of NEW lines covered by the hunk (may be 0 for pure deletion).
    pub new_count: u32,
    /// Lines removed from OLD, in order.
    pub removed: Vec<String>,
    /// Lines inserted in NEW, in order.
    pub added: Vec<String>,
}

/// Per-line classification used by the gutter renderer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    Added,
    Modified,
    /// A pure-deletion block was removed from this line position. With
    /// `git diff -U0`, deletions are anchored to a NEW line — render as
    /// a marker on the line *above* (or the same line) so the user can
    /// see something happened.
    DeletionMarker,
}

/// Parse `git diff -U0` (or any unified-diff) output into hunks.
///
/// Returns hunks in the order they appear. Lines that are not part of a
/// hunk header / `+` / `-` / context line are ignored — diff metadata
/// (`diff --git`, `index`, `+++`, `---`, `\ No newline at EOF`) does not
/// produce hunks.
pub fn parse_unified_diff(diff: &str) -> Vec<Hunk> {
    let mut hunks: Vec<Hunk> = Vec::new();
    let mut current: Option<Hunk> = None;

    for line in diff.lines() {
        if let Some(rest) = line.strip_prefix("@@ ") {
            // Push the previous hunk before starting a new one.
            if let Some(h) = current.take() {
                hunks.push(h);
            }
            // `@@ -OLD_START[,OLD_COUNT] +NEW_START[,NEW_COUNT] @@ ...`
            if let Some(header) = parse_hunk_header(rest) {
                current = Some(Hunk {
                    new_start: header.new_start,
                    new_count: header.new_count,
                    removed: Vec::new(),
                    added: Vec::new(),
                });
            }
            continue;
        }

        if let Some(h) = current.as_mut() {
            // Skip diff metadata that can occasionally appear inside a
            // hunk (`\ No newline at end of file`).
            if line.starts_with('\\') {
                continue;
            }
            if let Some(rest) = line.strip_prefix('-') {
                if !line.starts_with("---") {
                    h.removed.push(rest.to_string());
                }
            } else if let Some(rest) = line.strip_prefix('+') {
                if !line.starts_with("+++") {
                    h.added.push(rest.to_string());
                }
            }
            // Context lines (' ' prefix) only appear with -U>0 and we
            // ignore them; hunk extents come from the header.
        }
    }

    if let Some(h) = current.take() {
        hunks.push(h);
    }
    hunks
}

#[derive(Debug, Clone, Copy)]
struct HunkHeader {
    new_start: u32,
    new_count: u32,
}

fn parse_hunk_header(s: &str) -> Option<HunkHeader> {
    // `s` looks like "-OLD,N +NEW,M @@ ..."
    let plus = s.find('+')?;
    let after_plus = &s[plus + 1..];
    let end = after_plus.find(' ').unwrap_or(after_plus.len());
    let new_part = &after_plus[..end];
    let (start_str, count_str) = match new_part.split_once(',') {
        Some((a, b)) => (a, b),
        None => (new_part, "1"),
    };
    let new_start = start_str.parse::<u32>().ok()?;
    let new_count = count_str.parse::<u32>().ok()?;
    Some(HunkHeader { new_start, new_count })
}

/// Build a per-line gutter mark map keyed by NEW 1-indexed line number.
///
/// Classification rules (matching gitsigns / vim-gitgutter):
/// - hunk has both removals and additions → each NEW line is `Modified`
/// - hunk has only additions → each NEW line is `Added`
/// - hunk has only removals → place one `DeletionMarker` on `new_start`
///   (which with `-U0` is the NEW line *after* which deletion happened;
///   if `new_start == 0` the deletion is at the very top, render on
///   line 1 instead).
pub fn marks_for_hunks(hunks: &[Hunk]) -> HashMap<u32, Mark> {
    let mut out = HashMap::new();
    for h in hunks {
        let n_added = h.added.len() as u32;
        let n_removed = h.removed.len() as u32;
        if n_added == 0 && n_removed > 0 {
            let line = if h.new_start == 0 { 1 } else { h.new_start };
            out.insert(line, Mark::DeletionMarker);
        } else if n_added > 0 {
            // In a mixed hunk, the first min(removed, added) new lines
            // replace old lines (Modified); any further new lines beyond
            // that are pure insertions (Added). Pure-add hunks have
            // n_removed == 0 so every new line falls into the Added arm.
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

/// For inline-view rendering: for each hunk that removed lines, return
/// the NEW line number to anchor the removed content under, plus the
/// removed lines themselves (in original order). This drives the
/// virtual-text annotation below the affected NEW line.
pub fn inline_removals(hunks: &[Hunk]) -> Vec<(u32, Vec<String>)> {
    let mut out = Vec::new();
    for h in hunks {
        if h.removed.is_empty() {
            continue;
        }
        // Anchor under the FIRST new line of the hunk so the removed text
        // sits next to its modified counterpart. Anchoring at the LAST
        // new line caused two issues: (1) the removed text appeared after
        // unrelated trailing pure-additions in mixed hunks; (2) when that
        // last new line was at EOF (e.g. `@@ -137 +137,4 @@` in a
        // 140-line file), `InsertAfter` past EOF was silently dropped by
        // the renderer.
        // For pure deletions (`new_count == 0`) the anchor is the NEW
        // line *after* which the deletion appears, except for `+0` which
        // means "before line 1" — keep that branch as-is.
        let anchor = if h.new_count == 0 {
            if h.new_start == 0 { 1 } else { h.new_start }
        } else {
            h.new_start
        };
        out.push((anchor, h.removed.clone()));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_pure_addition() {
        let d = "\
@@ -0,0 +1,2 @@
+new line A
+new line B
";
        let h = parse_unified_diff(d);
        assert_eq!(h.len(), 1);
        assert_eq!(h[0].new_start, 1);
        assert_eq!(h[0].new_count, 2);
        assert_eq!(h[0].added, vec!["new line A", "new line B"]);
        assert!(h[0].removed.is_empty());
    }

    #[test]
    fn parses_pure_deletion() {
        let d = "\
@@ -3,2 +2,0 @@
-deleted A
-deleted B
";
        let h = parse_unified_diff(d);
        assert_eq!(h.len(), 1);
        assert_eq!(h[0].new_start, 2);
        assert_eq!(h[0].new_count, 0);
        assert_eq!(h[0].removed, vec!["deleted A", "deleted B"]);
        assert!(h[0].added.is_empty());
    }

    #[test]
    fn parses_modification_block() {
        let d = "\
@@ -5,1 +5,1 @@
-old text
+new text
";
        let h = parse_unified_diff(d);
        assert_eq!(h.len(), 1);
        assert_eq!(h[0].removed, vec!["old text"]);
        assert_eq!(h[0].added, vec!["new text"]);
    }

    #[test]
    fn parses_multiple_hunks_with_metadata() {
        let d = "\
diff --git a/x.txt b/x.txt
index 1234567..89abcde 100644
--- a/x.txt
+++ b/x.txt
@@ -1,1 +1,1 @@
-foo
+FOO
@@ -10,0 +11,1 @@
+brand new
";
        let h = parse_unified_diff(d);
        assert_eq!(h.len(), 2);
        assert_eq!(h[0].added, vec!["FOO"]);
        assert_eq!(h[0].removed, vec!["foo"]);
        assert_eq!(h[1].added, vec!["brand new"]);
        assert_eq!(h[1].new_start, 11);
    }

    #[test]
    fn ignores_no_newline_marker() {
        let d = "\
@@ -1,1 +1,1 @@
-old
\\ No newline at end of file
+new
\\ No newline at end of file
";
        let h = parse_unified_diff(d);
        assert_eq!(h.len(), 1);
        assert_eq!(h[0].removed, vec!["old"]);
        assert_eq!(h[0].added, vec!["new"]);
    }

    #[test]
    fn marks_classify_correctly() {
        let hunks = vec![
            Hunk {
                new_start: 1,
                new_count: 1,
                removed: vec!["a".into()],
                added: vec!["A".into()],
            },
            Hunk {
                new_start: 5,
                new_count: 2,
                removed: vec![],
                added: vec!["x".into(), "y".into()],
            },
            Hunk {
                new_start: 10,
                new_count: 0,
                removed: vec!["d".into(), "e".into()],
                added: vec![],
            },
        ];
        let m = marks_for_hunks(&hunks);
        assert_eq!(m.get(&1), Some(&Mark::Modified));
        assert_eq!(m.get(&5), Some(&Mark::Added));
        assert_eq!(m.get(&6), Some(&Mark::Added));
        assert_eq!(m.get(&10), Some(&Mark::DeletionMarker));
    }

    #[test]
    fn mixed_hunk_asymmetric_split_modified_and_added() {
        // `-A / +B / +C / +D / +E` — one line replaced, three appended.
        // First new line is Modified (replaces the removed one); the rest
        // are pure additions.
        let hunks = vec![Hunk {
            new_start: 10,
            new_count: 4,
            removed: vec!["A".into()],
            added: vec!["B".into(), "C".into(), "D".into(), "E".into()],
        }];
        let m = marks_for_hunks(&hunks);
        assert_eq!(m.get(&10), Some(&Mark::Modified));
        assert_eq!(m.get(&11), Some(&Mark::Added));
        assert_eq!(m.get(&12), Some(&Mark::Added));
        assert_eq!(m.get(&13), Some(&Mark::Added));
    }

    #[test]
    fn deletion_at_top_anchors_line_1() {
        let hunks = vec![Hunk {
            new_start: 0,
            new_count: 0,
            removed: vec!["d".into()],
            added: vec![],
        }];
        let m = marks_for_hunks(&hunks);
        assert_eq!(m.get(&1), Some(&Mark::DeletionMarker));
    }

    #[test]
    fn inline_removals_anchors_under_first_new_line() {
        let hunks = vec![Hunk {
            new_start: 5,
            new_count: 2,
            removed: vec!["x".into(), "y".into()],
            added: vec!["X".into(), "Y".into()],
        }];
        let r = inline_removals(&hunks);
        assert_eq!(r.len(), 1);
        assert_eq!(
            r[0].0, 5,
            "anchor = new_start (the modified line); trailing pure additions don't push the anchor down"
        );
        assert_eq!(r[0].1, vec!["x", "y"]);
    }

    #[test]
    fn inline_removals_at_eof_still_anchors_inside_buffer() {
        // Regression: hunk `@@ -137 +137,4 @@` in a 140-line file. The
        // old logic anchored at `new_start + new_count - 1 = 140`, which
        // is the very last line — `InsertAfter` past EOF was dropped by
        // the renderer. Anchoring at `new_start` keeps the insertion
        // strictly inside the buffer.
        let hunks = vec![Hunk {
            new_start: 137,
            new_count: 4,
            removed: vec!["MIT OR Apache-2.0".into()],
            added: vec![
                "".into(),
                "---".into(),
                "".into(),
                " some note".into(),
            ],
        }];
        let r = inline_removals(&hunks);
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].0, 137, "anchor under the modified line, not EOF");
    }

    #[test]
    fn inline_removals_skips_pure_addition_hunks() {
        let hunks = vec![Hunk {
            new_start: 5,
            new_count: 1,
            removed: vec![],
            added: vec!["X".into()],
        }];
        assert!(inline_removals(&hunks).is_empty());
    }
}
