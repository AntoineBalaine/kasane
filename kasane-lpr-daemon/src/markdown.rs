//! Markdown formatter for review export.
//!
//! Adapted from tuicr's `src/output/markdown.rs`
//! (https://github.com/agavra/tuicr, MIT licensed, Copyright (c) 2025
//! tuicr contributors). Stripped of tuicr-specific concerns (comment
//! taxonomy, remote PR threads, clipboard pipelines, DiffSource
//! variants) and retargeted to our `CommentsFile` / `ReviewThread`
//! shape. The location-format conventions (backticked path with
//! `~line` prefix for OLD-side anchors) are kept verbatim.
//!
//! Tier 1 omits the comment-type legend (we don't have a taxonomy
//! yet) and the remote-PR section (no GitHub integration yet).

use std::fmt::Write;

use kasane_lpr_protocol::{ExportScope, Side, ThreadState};

use crate::model::{CommentsFile, ReviewThread};

/// Generate markdown for the given scope. Errors out (returns None)
/// when the scope is `Thread { thread_id }` and no matching thread
/// exists. Empty scopes return an empty markdown body — caller
/// decides whether that counts as an error.
pub fn format_session(comments: &CommentsFile, scope: &ExportScope) -> Option<String> {
    let threads: Vec<&ReviewThread> = match scope {
        ExportScope::Session => comments.threads.iter().collect(),
        ExportScope::File { path } => comments
            .threads
            .iter()
            .filter(|t| &t.file_path == path)
            .collect(),
        ExportScope::Thread { thread_id } => {
            let t = comments.threads.iter().find(|t| &t.id == thread_id)?;
            vec![t]
        }
    };
    Some(render(comments, &threads))
}

fn render(comments: &CommentsFile, threads: &[&ReviewThread]) -> String {
    let mut md = String::new();

    // Lifted intent from tuicr — phrasing aims the export at an agent
    // workflow (Claude / Codex / etc. consuming the review as feedback).
    let _ = writeln!(
        md,
        "I reviewed your code and have the following comments. Please address them."
    );
    let _ = writeln!(md);
    let _ = writeln!(
        md,
        "Reviewing branch `{}` against base `{}`.",
        comments.source_branch, comments.target_branch
    );
    let _ = writeln!(md);

    // Group by file path so the agent can navigate one file at a time.
    let mut files: Vec<&str> = threads
        .iter()
        .map(|t| t.file_path.as_str())
        .collect();
    files.sort();
    files.dedup();

    let mut n = 1;
    for file in files {
        let mut per_file: Vec<&&ReviewThread> = threads
            .iter()
            .filter(|t| t.file_path == file)
            .collect();
        per_file.sort_by_key(|t| t.start_line);

        for t in per_file {
            let location = format_location(t);
            let state_marker = match t.state {
                ThreadState::Resolved => " (resolved)",
                ThreadState::Unresolved => "",
            };
            // Body: prefer the first comment's body; if the thread has
            // multiple, append the rest as nested bullets so we don't
            // lose context.
            let Some(root) = t.comments.first() else { continue };
            let _ = writeln!(md, "{n}. {location}{state_marker} — {body}", body = root.body);
            for reply in t.comments.iter().skip(1) {
                let _ = writeln!(md, "   - {body}", body = reply.body);
            }
            n += 1;
        }
    }

    md
}

fn format_location(t: &ReviewThread) -> String {
    let prefix = match t.side {
        Side::Old => "~",
        Side::New => "",
    };
    if t.start_line == t.end_line {
        format!("`{}:{}{}`", t.file_path, prefix, t.start_line)
    } else {
        format!(
            "`{}:{}{}-{}{}`",
            t.file_path, prefix, t.start_line, prefix, t.end_line
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ReviewComment;
    use chrono::TimeZone;

    fn fixture_comments() -> CommentsFile {
        let ts = chrono::Utc.with_ymd_and_hms(2026, 5, 15, 14, 0, 0).unwrap();
        CommentsFile {
            version: 1,
            source_branch: "feature".into(),
            target_branch: "main".into(),
            source_commit: Some("abc1234".into()),
            target_commit: "def5678".into(),
            threads: vec![
                ReviewThread {
                    id: "t1".into(),
                    file_path: "src/foo.rs".into(),
                    start_line: 42,
                    end_line: 42,
                    side: Side::New,
                    state: ThreadState::Unresolved,
                    comments: vec![ReviewComment {
                        id: "c1".into(),
                        body: "Consider extracting this".into(),
                        author: "antoine".into(),
                        timestamp: ts,
                    }],
                },
                ReviewThread {
                    id: "t2".into(),
                    file_path: "src/bar.rs".into(),
                    start_line: 10,
                    end_line: 15,
                    side: Side::New,
                    state: ThreadState::Resolved,
                    comments: vec![ReviewComment {
                        id: "c2".into(),
                        body: "block-level concern".into(),
                        author: "antoine".into(),
                        timestamp: ts,
                    }],
                },
                ReviewThread {
                    id: "t3".into(),
                    file_path: "src/foo.rs".into(),
                    start_line: 20,
                    end_line: 20,
                    side: Side::Old,
                    state: ThreadState::Unresolved,
                    comments: vec![ReviewComment {
                        id: "c3".into(),
                        body: "deleted-line note".into(),
                        author: "antoine".into(),
                        timestamp: ts,
                    }],
                },
            ],
        }
    }

    #[test]
    fn session_scope_snapshot() {
        let comments = fixture_comments();
        let md = format_session(&comments, &ExportScope::Session).unwrap();
        insta::assert_snapshot!(md);
    }

    #[test]
    fn file_scope_filters_threads_to_one_file() {
        let comments = fixture_comments();
        let md = format_session(
            &comments,
            &ExportScope::File {
                path: "src/foo.rs".into(),
            },
        )
        .unwrap();
        assert!(md.contains("src/foo.rs"));
        assert!(!md.contains("src/bar.rs"));
    }

    #[test]
    fn thread_scope_returns_single_thread() {
        let comments = fixture_comments();
        let md = format_session(
            &comments,
            &ExportScope::Thread {
                thread_id: "t2".into(),
            },
        )
        .unwrap();
        assert!(md.contains("block-level concern"));
        assert!(!md.contains("Consider extracting"));
    }

    #[test]
    fn thread_scope_unknown_id_returns_none() {
        let comments = fixture_comments();
        assert!(
            format_session(
                &comments,
                &ExportScope::Thread {
                    thread_id: "nope".into()
                }
            )
            .is_none()
        );
    }

    #[test]
    fn old_side_uses_tilde_prefix() {
        let comments = fixture_comments();
        let md = format_session(&comments, &ExportScope::Session).unwrap();
        assert!(md.contains("`src/foo.rs:~20`"), "got: {md}");
    }

    #[test]
    fn resolved_threads_marked_inline() {
        let comments = fixture_comments();
        let md = format_session(&comments, &ExportScope::Session).unwrap();
        assert!(md.contains("(resolved)"));
    }
}
