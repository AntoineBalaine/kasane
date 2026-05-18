//! Persisted data model. Schema-compatible with vscode-local-pr-reviewer
//! so on-disk files can in principle be read by either tool.

use chrono::{DateTime, Utc};
use kasane_lpr_protocol::{Side, ThreadState};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalPr {
    pub id: String,
    #[serde(rename = "sourceBranch")]
    pub source_branch: String,
    #[serde(rename = "targetBranch")]
    pub target_branch: String,
    /// When `Some`, the session is a committed-vs-committed review and
    /// diffs are pinned to this commit. When `None`, the session is in
    /// working-tree mode: diffs are computed live against the working
    /// tree on disk, refreshed by the kakrc on BufWritePost. The
    /// `#[serde(default)]` keeps old registry.json files (where this
    /// field was a required string) deserializing — older payloads
    /// land as `None` only if the field is missing, not if it's empty.
    #[serde(rename = "sourceCommit", default)]
    pub source_commit: Option<String>,
    #[serde(rename = "targetCommit")]
    pub target_commit: String,
    #[serde(rename = "createdAt")]
    pub created_at: DateTime<Utc>,
    #[serde(rename = "reviewedFiles", default)]
    pub reviewed_files: Vec<String>,
}

impl LocalPr {
    pub fn new(
        source_branch: String,
        target_branch: String,
        source_commit: Option<String>,
        target_commit: String,
    ) -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            source_branch,
            target_branch,
            source_commit,
            target_commit,
            created_at: Utc::now(),
            reviewed_files: vec![],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalPrRegistry {
    pub version: u32,
    #[serde(default)]
    pub reviews: Vec<LocalPr>,
    #[serde(rename = "activeReviewId", default)]
    pub active_review_id: Option<String>,
}

impl Default for LocalPrRegistry {
    fn default() -> Self {
        Self {
            version: 1,
            reviews: vec![],
            active_review_id: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewComment {
    pub id: String,
    pub body: String,
    pub author: String,
    pub timestamp: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewThread {
    pub id: String,
    #[serde(rename = "filePath")]
    pub file_path: String,
    #[serde(rename = "startLine")]
    pub start_line: u32,
    #[serde(rename = "endLine")]
    pub end_line: u32,
    pub side: Side,
    pub state: ThreadState,
    pub comments: Vec<ReviewComment>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommentsFile {
    pub version: u32,
    #[serde(rename = "sourceBranch")]
    pub source_branch: String,
    #[serde(rename = "targetBranch")]
    pub target_branch: String,
    /// `None` in working-tree mode (no fixed source commit). Optional
    /// for the same backwards-compat reason as `LocalPr.source_commit`.
    #[serde(rename = "sourceCommit", default)]
    pub source_commit: Option<String>,
    #[serde(rename = "targetCommit")]
    pub target_commit: String,
    #[serde(default)]
    pub threads: Vec<ReviewThread>,
}
