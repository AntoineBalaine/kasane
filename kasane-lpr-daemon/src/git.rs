//! Shell-out to the `git` binary. No libgit2, no gitoxide — same
//! convention as git-blame and git-diff plugins in the kasane
//! ecosystem.

use std::path::PathBuf;
use std::process::Command;

use anyhow::{Context, Result, anyhow};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileChangeStatus {
    Added,
    Modified,
    Deleted,
    Renamed,
    Copied,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileChange {
    pub status: FileChangeStatus,
    pub path: String,
    pub old_path: Option<String>, // for renames
}

pub struct Git {
    pub repo: PathBuf,
}

impl Git {
    pub fn new(repo: impl Into<PathBuf>) -> Self {
        Self { repo: repo.into() }
    }

    fn run(&self, args: &[&str]) -> Result<String> {
        let out = Command::new("git")
            .args(args)
            .current_dir(&self.repo)
            .output()
            .with_context(|| format!("git {}", args.join(" ")))?;
        if !out.status.success() {
            return Err(anyhow!(
                "git {} failed: {}",
                args.join(" "),
                String::from_utf8_lossy(&out.stderr)
            ));
        }
        String::from_utf8(out.stdout).map_err(Into::into)
    }

    pub fn rev_parse(&self, rev: &str) -> Result<String> {
        Ok(self.run(&["rev-parse", rev])?.trim().to_string())
    }

    pub fn current_branch(&self) -> Result<String> {
        Ok(self
            .run(&["rev-parse", "--abbrev-ref", "HEAD"])?
            .trim()
            .to_string())
    }

    pub fn list_branches(&self) -> Result<Vec<String>> {
        Ok(self
            .run(&["branch", "--format=%(refname:short)"])?
            .lines()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect())
    }

    /// `git diff --name-status -z base..compare`. When `compare` is
    /// `None`, the working tree replaces the right side (`git diff
    /// --name-status -z base`) — file list reflects whatever is
    /// currently checked out, not a fixed commit.
    pub fn diff_name_status(
        &self,
        base: &str,
        compare: Option<&str>,
    ) -> Result<Vec<FileChange>> {
        let range;
        let raw = match compare {
            Some(c) => {
                range = format!("{base}..{c}");
                self.run(&["diff", "--name-status", "-z", &range])?
            }
            None => self.run(&["diff", "--name-status", "-z", base])?,
        };
        Ok(parse_name_status_z(&raw))
    }

    pub fn show_file(&self, commit: &str, path: &str) -> Result<String> {
        self.run(&["show", &format!("{commit}:{path}")])
    }

    /// `git diff -U0 base..compare -- path`. Zero context so the diff
    /// parser sees raw add/remove lines with no context gluing hunks
    /// together. Empty output (unchanged file) is `Ok("")`, not Err.
    ///
    /// When `compare` is `None`, the right side is the working tree
    /// (`git diff -U0 base -- path`). This refreshes live as the user
    /// edits and saves files; the cache must be bypassed by callers
    /// in working-tree mode (changes aren't pinned to a commit).
    pub fn diff_unified_zero(
        &self,
        base: &str,
        compare: Option<&str>,
        path: &str,
    ) -> Result<String> {
        let range;
        match compare {
            Some(c) => {
                range = format!("{base}..{c}");
                self.run(&["diff", "--no-color", "-U0", &range, "--", path])
            }
            None => self.run(&["diff", "--no-color", "-U0", base, "--", path]),
        }
    }
}

fn parse_name_status_z(raw: &str) -> Vec<FileChange> {
    // -z output is NUL-separated. Each entry is `<status>\0<path>` or
    // for renames `R<score>\0<old-path>\0<new-path>`.
    let mut out = vec![];
    let bytes: Vec<&str> = raw.split('\0').filter(|s| !s.is_empty()).collect();
    let mut i = 0;
    while i < bytes.len() {
        let status_field = bytes[i];
        let first = status_field.chars().next().unwrap_or('?');
        match first {
            'R' | 'C' => {
                let status = if first == 'R' {
                    FileChangeStatus::Renamed
                } else {
                    FileChangeStatus::Copied
                };
                if i + 2 < bytes.len() {
                    out.push(FileChange {
                        status,
                        path: bytes[i + 2].to_string(),
                        old_path: Some(bytes[i + 1].to_string()),
                    });
                    i += 3;
                } else {
                    break;
                }
            }
            'A' | 'M' | 'D' => {
                let status = match first {
                    'A' => FileChangeStatus::Added,
                    'M' => FileChangeStatus::Modified,
                    'D' => FileChangeStatus::Deleted,
                    _ => unreachable!(),
                };
                if i + 1 < bytes.len() {
                    out.push(FileChange {
                        status,
                        path: bytes[i + 1].to_string(),
                        old_path: None,
                    });
                    i += 2;
                } else {
                    break;
                }
            }
            _ => {
                i += 1;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_name_status_z_simple() {
        // git diff --name-status -z output for: M file1.txt, A file2.txt
        let raw = "M\0file1.txt\0A\0file2.txt\0";
        let parsed = parse_name_status_z(raw);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].status, FileChangeStatus::Modified);
        assert_eq!(parsed[0].path, "file1.txt");
        assert_eq!(parsed[1].status, FileChangeStatus::Added);
        assert_eq!(parsed[1].path, "file2.txt");
    }

    #[test]
    fn parse_name_status_z_rename() {
        // R100\0old.txt\0new.txt
        let raw = "R100\0old.txt\0new.txt\0";
        let parsed = parse_name_status_z(raw);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].status, FileChangeStatus::Renamed);
        assert_eq!(parsed[0].old_path.as_deref(), Some("old.txt"));
        assert_eq!(parsed[0].path, "new.txt");
    }
}
