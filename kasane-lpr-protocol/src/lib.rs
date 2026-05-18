//! Wire protocol for the local-pr-review daemon.
//!
//! JSON over Unix socket, request/response one-shot per RPC. Both
//! ends use serde for (de)serialization.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Old,
    New,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThreadState {
    Resolved,
    Unresolved,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ExportScope {
    Session,
    File { path: String },
    Thread { thread_id: String },
}

/// One hunk of a unified diff, post-parse. Shared by the daemon
/// (parses `git diff -U0` output) and the lpr_diff renderer (consumes
/// the JSON shape over the ui_option). Fields are 1-indexed where
/// they refer to NEW-side line numbers, matching the rest of the
/// protocol's line conventions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hunk {
    pub new_start: u32,
    pub new_count: u32,
    pub removed: Vec<String>,
    pub added: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Request {
    SessionStart {
        base: String,
        /// When `Some`, compare the committed tip of `compare` against
        /// `base`'s tip. When `None`, compare the current working tree
        /// against `base`'s tip — diffs update live as the user edits
        /// and saves files.
        compare: Option<String>,
    },
    SessionList,
    SessionActivate { id: String },
    SessionDelete { id: String },
    SessionInfo,

    FileList,
    FileMarkReviewed { path: String, reviewed: bool },

    BaseFileContent { path: String },

    /// Return parsed `git diff -U0 target..source -- path` for the
    /// active session. Tier 1.5 — drives the inline diff overlay.
    DiffForFile { path: String },

    /// Aggregate per-file +/- counts and thread totals for the
    /// active session. Drives the :lpr-stats dashboard.
    SessionStats,

    ThreadCreate {
        file: String,
        start_line: u32,
        end_line: u32,
        side: Side,
        body: String,
    },
    ThreadEdit {
        thread_id: String,
        body: String,
    },
    ThreadResolve {
        thread_id: String,
        resolved: bool,
    },
    ThreadDelete {
        thread_id: String,
    },
    ThreadList {
        file: Option<String>,
        state: Option<ThreadState>,
    },

    ExportMarkdown { scope: ExportScope },
    ExportJson { scope: ExportScope },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Response {
    Ok,
    KakScript { commands: String },
    Data { json: serde_json::Value },
    Error { message: String },
}

pub fn encode_request(r: &Request) -> Result<String, serde_json::Error> {
    serde_json::to_string(r)
}

pub fn decode_request(s: &str) -> Result<Request, serde_json::Error> {
    serde_json::from_str(s)
}

pub fn encode_response(r: &Response) -> Result<String, serde_json::Error> {
    serde_json::to_string(r)
}

pub fn decode_response(s: &str) -> Result<Response, serde_json::Error> {
    serde_json::from_str(s)
}
