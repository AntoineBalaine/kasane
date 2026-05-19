//! Wire format for the daemon-plugin POC.
//!
//! Two layers:
//!
//! - **Envelope layer** (host-aware). `HostEnvelope` and
//!   `DaemonEnvelope` are the framing envelopes the host reads and
//!   writes when relaying between a plugin and a daemon. Envelopes
//!   carry opaque payload bytes plus correlation metadata
//!   (`request_id`) or routing metadata (`channel`). The host never
//!   looks inside the payload.
//!
//! - **Payload layer** (daemon/plugin-aware). `HostRequest`,
//!   `DaemonResponse`, and `DaemonEvent` are the typed messages a
//!   particular daemon and its consumer plugins agree on. They are
//!   serialised into the envelope's payload bytes by the daemon and
//!   plugin sides; the host only relays the bytes.
//!
//! Encoding: postcard on the wire. Framing: 4-byte little-endian
//! length prefix on each envelope, kept simple for the POC. Real
//! deployments may want COBS framing for self-synchronisation on a
//! noisy stream.

use std::io::{Read, Write};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

// ---------------------------------------------------------------------------
// Envelope layer — host-aware
// ---------------------------------------------------------------------------

/// host → daemon envelope. The host writes these on behalf of
/// plugins. Payload bytes are opaque to the host; the daemon decodes
/// them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum HostEnvelope {
    /// A request the daemon should respond to. `request_id` is the
    /// host's correlation key for matching the response.
    Request {
        request_id: u32,
        /// Opaque request payload. The daemon decodes it as its own
        /// HostRequest type.
        payload: Vec<u8>,
    },
    /// Subscribe to a daemon-pushed event channel.
    Subscribe { channel: String },
    /// Unsubscribe from a previously-subscribed channel.
    Unsubscribe { channel: String },
}

/// daemon → host envelope. The daemon writes these. Payload bytes
/// are opaque to the host; the consumer plugin decodes them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DaemonEnvelope {
    /// Response to a prior `HostEnvelope::Request`, correlated by
    /// `request_id`. Payload bytes are the daemon's encoded
    /// DaemonResponse.
    Response {
        request_id: u32,
        /// Opaque response payload.
        payload: Vec<u8>,
    },
    /// Daemon-pushed event for a subscribed channel. Payload bytes
    /// are the daemon's encoded DaemonEvent.
    Event {
        channel: String,
        /// Opaque event payload.
        payload: Vec<u8>,
    },
    /// Daemon → host log line, surfaced via tracing.
    Log { message: String },
    /// Daemon → host error correlated to a request. Used when the
    /// daemon cannot even produce a typed response payload.
    Error {
        request_id: u32,
        message: String,
    },
}

// ---------------------------------------------------------------------------
// Payload layer — daemon/plugin-aware (POC specific)
// ---------------------------------------------------------------------------

/// A single item returned by the daemon's `ItemsList` query.
///
/// Multi-field record on purpose: the POC's job is to stress-test the
/// wire format, not to serve a single string per item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    pub id: u32,
    pub kind: String,
    pub message: String,
    /// 1-indexed buffer line the item refers to. `0` means
    /// "not line-bound".
    pub line: u32,
    pub payload: Vec<u8>,
}

/// host → daemon payload. Encoded into `HostEnvelope::Request.payload`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum HostRequest {
    /// Ask the daemon for `count` synthetic items. Channel name:
    /// `items.list`.
    ItemsList { count: u32 },
}

/// daemon → host payload, in response to a `HostRequest`. Encoded
/// into `DaemonEnvelope::Response.payload`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DaemonResponse {
    Items(Vec<Item>),
    Error { message: String },
}

/// daemon → host payload pushed without a request. Encoded into
/// `DaemonEnvelope::Event.payload`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DaemonEvent {
    /// Channel name: `items.events`.
    Tick { ts: u64, counter: u32 },
}

// ---------------------------------------------------------------------------
// Framing helpers
// ---------------------------------------------------------------------------

/// Read one length-prefixed postcard envelope from `stream`.
/// Returns `Ok(None)` on clean EOF.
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

/// Write one length-prefixed postcard envelope to `stream`.
pub fn write_frame<W: Write, T: serde::Serialize>(stream: &mut W, value: &T) -> Result<()> {
    let payload: Vec<u8> = postcard::to_allocvec(value).context("encode postcard")?;
    let len = u32::try_from(payload.len()).context("payload too large")?;
    stream.write_all(&len.to_le_bytes())?;
    stream.write_all(&payload)?;
    stream.flush()?;
    Ok(())
}

/// Encode a payload type to opaque bytes for embedding in an envelope.
pub fn encode_payload<T: serde::Serialize>(value: &T) -> Result<Vec<u8>> {
    postcard::to_allocvec(value).context("encode payload")
}

/// Decode opaque payload bytes into a typed value.
pub fn decode_payload<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Result<T> {
    postcard::from_bytes(bytes).context("decode payload")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_host_envelope_request() {
        let inner = HostRequest::ItemsList { count: 10 };
        let inner_bytes = encode_payload(&inner).unwrap();
        let envelope = HostEnvelope::Request {
            request_id: 42,
            payload: inner_bytes.clone(),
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
    fn round_trip_daemon_envelope_response() {
        let inner = DaemonResponse::Items(vec![Item {
            id: 1,
            kind: "info".into(),
            message: "hello".into(),
            line: 7,
            payload: vec![0xde, 0xad, 0xbe, 0xef],
        }]);
        let inner_bytes = encode_payload(&inner).unwrap();
        let envelope = DaemonEnvelope::Response {
            request_id: 42,
            payload: inner_bytes,
        };
        let bytes = postcard::to_allocvec(&envelope).unwrap();
        let decoded: DaemonEnvelope = postcard::from_bytes(&bytes).unwrap();
        assert_eq!(envelope, decoded);
    }

    #[test]
    fn round_trip_daemon_envelope_event() {
        let inner = DaemonEvent::Tick {
            ts: 1_700_000_000,
            counter: 3,
        };
        let inner_bytes = encode_payload(&inner).unwrap();
        let envelope = DaemonEnvelope::Event {
            channel: "items.events".into(),
            payload: inner_bytes,
        };
        let bytes = postcard::to_allocvec(&envelope).unwrap();
        let decoded: DaemonEnvelope = postcard::from_bytes(&bytes).unwrap();
        assert_eq!(envelope, decoded);
    }

    #[test]
    fn round_trip_subscribe() {
        let envelope = HostEnvelope::Subscribe {
            channel: "items.events".into(),
        };
        let bytes = postcard::to_allocvec(&envelope).unwrap();
        let decoded: HostEnvelope = postcard::from_bytes(&bytes).unwrap();
        assert_eq!(envelope, decoded);
    }
}
