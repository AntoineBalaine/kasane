//! Pure parser for `git blame --porcelain` output for a single line.
//!
//! Porcelain format (from git blame docs) for a 1-line query:
//!
//! ```text
//! <40-char-sha> <orig-line> <final-line> 1
//! author <name>
//! author-mail <<email>>
//! author-time <unix-seconds>
//! author-tz <+/-HHMM>
//! committer ...
//! summary <message>
//! previous <sha> <path>
//! filename <path>
//! \t<line-content>
//! ```
//!
//! For an uncommitted line the SHA is all-zeros (`0000000000000000000000000000000000000000`).
//! We surface that explicitly via `BlameInfo::is_uncommitted`.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlameInfo {
    pub sha: String,
    pub author: String,
    pub author_time_secs: i64,
    pub summary: String,
    pub is_uncommitted: bool,
}

pub fn parse_porcelain(text: &str) -> Option<BlameInfo> {
    let mut sha = String::new();
    let mut author = String::new();
    let mut author_time: i64 = 0;
    let mut summary = String::new();

    for line in text.lines() {
        if line.starts_with('\t') {
            // Past the metadata header (the `\t<content>` line).
            break;
        }
        if sha.is_empty() && line.len() >= 40 && line[..40].chars().all(|c| c.is_ascii_hexdigit()) {
            sha = line[..40].to_string();
            continue;
        }
        if let Some(rest) = line.strip_prefix("author ") {
            author = rest.to_string();
        } else if let Some(rest) = line.strip_prefix("author-time ") {
            author_time = rest.parse().unwrap_or(0);
        } else if let Some(rest) = line.strip_prefix("summary ") {
            summary = rest.to_string();
        }
    }

    if sha.is_empty() {
        return None;
    }
    let is_uncommitted = sha.chars().all(|c| c == '0');
    Some(BlameInfo {
        sha,
        author,
        author_time_secs: author_time,
        summary,
        is_uncommitted,
    })
}

/// Format a unix-time delta (`now - author_time_secs`) as a human-friendly
/// short string: "5m ago", "3h ago", "2d ago", "5w ago", "8mo ago", "3y ago".
/// Negative deltas (clock skew, future commits) are rendered as "just now".
pub fn humanize_age(now_secs: i64, author_time_secs: i64) -> String {
    let delta = now_secs.saturating_sub(author_time_secs);
    if delta < 60 {
        return "just now".into();
    }
    let mins = delta / 60;
    if mins < 60 {
        return format!("{}m ago", mins);
    }
    let hours = mins / 60;
    if hours < 24 {
        return format!("{}h ago", hours);
    }
    let days = hours / 24;
    if days < 14 {
        return format!("{}d ago", days);
    }
    let weeks = days / 7;
    if weeks < 8 {
        return format!("{}w ago", weeks);
    }
    let months = days / 30;
    if months < 18 {
        return format!("{}mo ago", months);
    }
    let years = days / 365;
    format!("{}y ago", years.max(1))
}

/// Build the EOL display string from a blame entry. Caller picks the
/// style; this only assembles the text.
pub fn format_blame(info: &BlameInfo, now_secs: i64) -> String {
    if info.is_uncommitted {
        return "  (uncommitted)".to_string();
    }
    let short_sha: String = info.sha.chars().take(7).collect();
    format!(
        "  {} · {} · {} · {}",
        info.author,
        short_sha,
        humanize_age(now_secs, info.author_time_secs),
        info.summary,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_committed_blame() {
        let raw = "\
abcdef0123456789abcdef0123456789abcdef01 5 5 1
author Antoine
author-mail <a@example.com>
author-time 1700000000
author-tz +0000
committer Antoine
committer-mail <a@example.com>
committer-time 1700000000
committer-tz +0000
summary fix the thing
filename src/foo.rs
\tfn foo() { ... }
";
        let info = parse_porcelain(raw).expect("must parse");
        assert_eq!(info.sha, "abcdef0123456789abcdef0123456789abcdef01");
        assert_eq!(info.author, "Antoine");
        assert_eq!(info.author_time_secs, 1700000000);
        assert_eq!(info.summary, "fix the thing");
        assert!(!info.is_uncommitted);
    }

    #[test]
    fn detects_uncommitted_line() {
        let raw = "\
0000000000000000000000000000000000000000 1 1 1
author Not Committed Yet
author-mail <not.committed.yet>
author-time 1700000000
author-tz +0000
committer Not Committed Yet
summary Version of foo
\tWIP
";
        let info = parse_porcelain(raw).unwrap();
        assert!(info.is_uncommitted);
    }

    #[test]
    fn empty_input_returns_none() {
        assert!(parse_porcelain("").is_none());
    }

    #[test]
    fn humanize_age_thresholds() {
        // Just-now under 60s.
        assert_eq!(humanize_age(1000, 999), "just now");
        // Minutes.
        assert_eq!(humanize_age(1000, 1000 - 60 * 5), "5m ago");
        // Hours.
        assert_eq!(humanize_age(0, -60 * 60 * 3), "3h ago");
        // Days.
        assert_eq!(humanize_age(0, -86400 * 4), "4d ago");
        // Weeks.
        assert_eq!(humanize_age(0, -86400 * 21), "3w ago");
        // Months.
        assert_eq!(humanize_age(0, -86400 * 90), "3mo ago");
        // Years.
        assert_eq!(humanize_age(0, -86400 * 730), "2y ago");
    }

    #[test]
    fn humanize_negative_delta_is_just_now() {
        assert_eq!(humanize_age(0, 1000), "just now");
    }

    #[test]
    fn format_blame_uncommitted_short_form() {
        let info = BlameInfo {
            sha: "0".repeat(40),
            author: "n/a".into(),
            author_time_secs: 0,
            summary: String::new(),
            is_uncommitted: true,
        };
        assert_eq!(format_blame(&info, 1700000000), "  (uncommitted)");
    }

    #[test]
    fn format_blame_committed_includes_author_and_short_sha() {
        let info = BlameInfo {
            sha: "abcdef0123456789abcdef0123456789abcdef01".into(),
            author: "Antoine".into(),
            author_time_secs: 1700000000 - 3600,
            summary: "fix the thing".into(),
            is_uncommitted: false,
        };
        let s = format_blame(&info, 1700000000);
        assert!(s.contains("Antoine"));
        assert!(s.contains("abcdef0"));
        assert!(s.contains("1h ago"));
        assert!(s.contains("fix the thing"));
    }
}
