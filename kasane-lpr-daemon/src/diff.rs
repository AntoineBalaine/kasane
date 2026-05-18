//! Unified-diff parser. Lifted from the git-diff plugin's `src/diff.rs`
//! at /tank/projects/kasane/plugins/git-diff/src/diff.rs — the parsing
//! logic is identical, only the `Hunk` type moved to the protocol crate
//! so the daemon can return it over the wire and the renderer can
//! consume the same shape.
//!
//! We emit a flat hunk list per file. Each hunk carries:
//! - the NEW-side line range (1-indexed),
//! - the lines deleted from OLD, and
//! - the lines inserted in NEW.

use kasane_lpr_protocol::Hunk;

/// Parse `git diff -U0` (or any unified-diff) output into hunks.
pub fn parse_unified_diff(diff: &str) -> Vec<Hunk> {
    let mut hunks: Vec<Hunk> = Vec::new();
    let mut current: Option<Hunk> = None;

    for line in diff.lines() {
        if let Some(rest) = line.strip_prefix("@@ ") {
            if let Some(h) = current.take() {
                hunks.push(h);
            }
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
}
