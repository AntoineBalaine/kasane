//! Wire format for the kasane git daemon.
//!
//! Same two-layer shape as kasane-poc-protocol: envelope layer
//! (HostEnvelope and DaemonEnvelope) for routing and correlation,
//! payload layer (HostRequest and DaemonResponse) for typed git
//! domain messages. The envelope layer is intentionally identical
//! to kasane-poc-protocol so the host's DaemonRegistry can relay
//! either daemon without case-by-case knowledge.
//!
//! Pull-only on the daemon-plugin axis (decided 2026-05-20). The
//! daemon never pushes events directly to plugins; it signals state
//! changes via `kak -p $kak_session` and kak's hook fan-out reaches
//! the plugin via on_state_changed.
//!
//! Encoding: postcard on the wire. Framing: 4-byte little-endian
//! length prefix per envelope.

use std::io::{Read, Write};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

// ---------------------------------------------------------------------------
// Envelope layer — host-aware (identical to kasane-poc-protocol)
// ---------------------------------------------------------------------------

/// host → daemon envelope.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum HostEnvelope {
    Request { request_id: u32, payload: Vec<u8> },
}

/// daemon → host envelope.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DaemonEnvelope {
    Response { request_id: u32, payload: Vec<u8> },
    Log { message: String },
    Error { request_id: u32, message: String },
}

// ---------------------------------------------------------------------------
// Payload layer — git-domain types
// ---------------------------------------------------------------------------

/// One file entry returned by an LsTree query.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LsTreeEntry {
    /// Object mode, as printed by `git ls-tree` (e.g. "100644").
    pub mode: String,
    /// Object kind: "blob", "tree", "commit" (submodule).
    pub kind: String,
    /// 40-character object SHA.
    pub sha: String,
    /// Repo-relative path.
    pub path: String,
}

/// One hunk returned by a Diff query.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffHunk {
    /// 1-indexed old-side starting line in the base revision.
    pub old_start: u32,
    /// Number of lines in the old-side range.
    pub old_len: u32,
    /// 1-indexed new-side starting line in the compare revision.
    pub new_start: u32,
    /// Number of lines in the new-side range.
    pub new_len: u32,
    /// Lines of the hunk body, each prefixed with `+`, `-`, or ` `.
    pub lines: Vec<String>,
}

/// One blame line returned by a Blame query.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlameLine {
    /// 1-indexed file line number.
    pub line: u32,
    /// 40-character commit SHA that introduced the line.
    pub sha: String,
    /// Author name as recorded in the commit.
    pub author: String,
    /// Unix timestamp of the commit.
    pub author_time: i64,
    /// Commit summary (first line of the message).
    pub summary: String,
}

/// host → daemon payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum HostRequest {
    /// `git ls-tree <revision> -- [<path>]`. Returns flat entries for
    /// the named revision. If `path` is empty, lists the repo root
    /// non-recursively.
    LsTree { revision: String, path: String },
    /// `git diff -U<context> <base>..<compare> -- <path>`. Returns
    /// hunks. If `compare` is empty, diffs working tree against base.
    Diff {
        base: String,
        compare: String,
        path: String,
        context: u32,
    },
    /// `git blame --porcelain <revision> -- <path>`. Returns one
    /// BlameLine per file line.
    Blame { revision: String, path: String },
}

/// daemon → host payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DaemonResponse {
    LsTree(Vec<LsTreeEntry>),
    Diff(Vec<DiffHunk>),
    Blame(Vec<BlameLine>),
    Error { message: String },
}

// ---------------------------------------------------------------------------
// Framing helpers
// ---------------------------------------------------------------------------

pub fn read_frame<R: Read, T: serde::de::DeserializeOwned>(stream: &mut R) -> Result<Option<T>> {
    let mut len_buf = [0u8; 4];
    match stream.read_exact(&mut len_buf) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e).context("read length prefix"),
    }
    let len = u32::from_le_bytes(len_buf) as usize;
    if len > 8 * 1024 * 1024 {
        bail!("frame length {len} exceeds 8 MiB sanity cap");
    }
    let mut payload = vec![0u8; len];
    stream.read_exact(&mut payload).context("read payload")?;
    let value = postcard::from_bytes(&payload).context("decode postcard")?;
    Ok(Some(value))
}

pub fn write_frame<W: Write, T: serde::Serialize>(stream: &mut W, value: &T) -> Result<()> {
    let payload: Vec<u8> = postcard::to_allocvec(value).context("encode postcard")?;
    let len = u32::try_from(payload.len()).context("payload too large")?;
    stream.write_all(&len.to_le_bytes())?;
    stream.write_all(&payload)?;
    stream.flush()?;
    Ok(())
}

pub fn encode_payload<T: serde::Serialize>(value: &T) -> Result<Vec<u8>> {
    postcard::to_allocvec(value).context("encode payload")
}

pub fn decode_payload<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Result<T> {
    postcard::from_bytes(bytes).context("decode payload")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_ls_tree() {
        let inner = HostRequest::LsTree {
            revision: "HEAD".into(),
            path: "src".into(),
        };
        let envelope = HostEnvelope::Request {
            request_id: 1,
            payload: encode_payload(&inner).unwrap(),
        };
        let bytes = postcard::to_allocvec(&envelope).unwrap();
        let decoded: HostEnvelope = postcard::from_bytes(&bytes).unwrap();
        assert_eq!(envelope, decoded);
        if let HostEnvelope::Request { payload, .. } = decoded {
            let recovered: HostRequest = decode_payload(&payload).unwrap();
            assert_eq!(recovered, inner);
        }
    }

    #[test]
    fn round_trip_diff_response() {
        let inner = DaemonResponse::Diff(vec![DiffHunk {
            old_start: 10,
            old_len: 1,
            new_start: 10,
            new_len: 2,
            lines: vec![" same".into(), "-old".into(), "+new1".into(), "+new2".into()],
        }]);
        let envelope = DaemonEnvelope::Response {
            request_id: 2,
            payload: encode_payload(&inner).unwrap(),
        };
        let bytes = postcard::to_allocvec(&envelope).unwrap();
        let decoded: DaemonEnvelope = postcard::from_bytes(&bytes).unwrap();
        assert_eq!(envelope, decoded);
    }

    #[test]
    fn round_trip_blame_response() {
        let inner = DaemonResponse::Blame(vec![BlameLine {
            line: 1,
            sha: "abc123def456".into(),
            author: "Alice".into(),
            author_time: 1_700_000_000,
            summary: "initial".into(),
        }]);
        let envelope = DaemonEnvelope::Response {
            request_id: 3,
            payload: encode_payload(&inner).unwrap(),
        };
        let bytes = postcard::to_allocvec(&envelope).unwrap();
        let decoded: DaemonEnvelope = postcard::from_bytes(&bytes).unwrap();
        assert_eq!(envelope, decoded);
    }
}
