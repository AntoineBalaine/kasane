//! Wire format for the daemon-plugin POC.
//!
//! Encoding: postcard with COBS framing. Each message is encoded by
//! postcard then run through COBS so a stream of frames is
//! self-synchronising at every 0x00 byte boundary.
//!
//! Two directions, distinguished at the type level:
//!
//! - `DaemonEvent` — daemon → host. Push events delivered to
//!   subscribers, including the periodic `Tick`.
//! - `HostRequest` — host → daemon. Query requests delivered to the
//!   daemon for synchronous response. The matching `DaemonResponse`
//!   is what the daemon returns.

use serde::{Deserialize, Serialize};

/// A single item returned by the daemon's `ItemsList` query.
///
/// Multi-field record on purpose: the POC's job is to stress-test the
/// wire format, not to serve a single string per item. Real daemons
/// will produce richer records than this.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    /// Stable identifier within the daemon's current item set.
    pub id: u32,
    /// Free-form category tag. Plugins may switch on this to render
    /// different kinds differently.
    pub kind: String,
    /// Display text for the item.
    pub message: String,
    /// Optional buffer line the item refers to. Encoded as 1-indexed
    /// to match Kakoune's convention. `0` means "not line-bound".
    pub line: u32,
    /// Optional payload bytes that the daemon attaches for richer
    /// receivers. Plugins are free to ignore.
    pub payload: Vec<u8>,
}

/// host → daemon. Request the daemon responds to synchronously.
///
/// One variant per channel. The daemon picks the matching arm and
/// returns the parallel `DaemonResponse` variant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum HostRequest {
    /// Ask the daemon for `count` synthetic items. The daemon
    /// produces them deterministically so tests can assert on
    /// content. Channel name: `items.list`.
    ItemsList { count: u32 },
}

/// daemon → host. Synchronous response to a `HostRequest`.
///
/// Variants correspond one-to-one with `HostRequest` arms.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DaemonResponse {
    /// Response to `HostRequest::ItemsList`.
    Items(Vec<Item>),
    /// Returned for any request the daemon could not service.
    Error { message: String },
}

/// daemon → host. Push event delivered to subscribers without a
/// prior request.
///
/// One variant per channel. Plugins subscribe to channels by name in
/// their manifest; the host routes matching events into the plugin's
/// `on_daemon_event` Guest export.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DaemonEvent {
    /// Periodic broadcast for liveness verification and to exercise
    /// the push path. Channel name: `items.events`.
    Tick { ts: u64, counter: u32 },
}

/// One frame on the wire from host → daemon. Wraps either a request
/// (which expects a response) or a control message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum HostFrame {
    /// Identifier so the daemon's response can be correlated with the
    /// request. The host assigns a unique `request_id` per outgoing
    /// `Request`; the daemon echoes it in `DaemonFrame::Response`.
    Request {
        request_id: u32,
        request: HostRequest,
    },
    /// Subscribe to a push channel by name. The daemon starts pushing
    /// matching `DaemonEvent` frames on `DaemonFrame::Event` after
    /// this is received.
    Subscribe { channel: String },
    /// Stop receiving pushes for the named channel.
    Unsubscribe { channel: String },
}

/// One frame on the wire from daemon → host. Wraps either a response
/// to a prior request, a pushed event, or an error message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DaemonFrame {
    /// Synchronous reply correlated by `request_id` to the matching
    /// `HostFrame::Request`.
    Response {
        request_id: u32,
        response: DaemonResponse,
    },
    /// Pushed event for a subscribed channel.
    Event {
        channel: String,
        event: DaemonEvent,
    },
    /// Daemon → host log line. Optional. The host may surface these
    /// as diagnostics.
    Log { message: String },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_host_request() {
        let frame = HostFrame::Request {
            request_id: 42,
            request: HostRequest::ItemsList { count: 10 },
        };
        let bytes: Vec<u8> = postcard::to_allocvec(&frame).unwrap();
        let decoded: HostFrame = postcard::from_bytes(&bytes).unwrap();
        assert_eq!(frame, decoded);
    }

    #[test]
    fn round_trip_daemon_response() {
        let frame = DaemonFrame::Response {
            request_id: 42,
            response: DaemonResponse::Items(vec![Item {
                id: 1,
                kind: "info".into(),
                message: "hello".into(),
                line: 7,
                payload: vec![0xde, 0xad, 0xbe, 0xef],
            }]),
        };
        let bytes: Vec<u8> = postcard::to_allocvec(&frame).unwrap();
        let decoded: DaemonFrame = postcard::from_bytes(&bytes).unwrap();
        assert_eq!(frame, decoded);
    }

    #[test]
    fn round_trip_tick_event() {
        let frame = DaemonFrame::Event {
            channel: "items.events".into(),
            event: DaemonEvent::Tick {
                ts: 1_700_000_000,
                counter: 3,
            },
        };
        let bytes: Vec<u8> = postcard::to_allocvec(&frame).unwrap();
        let decoded: DaemonFrame = postcard::from_bytes(&bytes).unwrap();
        assert_eq!(frame, decoded);
    }

    #[test]
    fn round_trip_subscribe() {
        let frame = HostFrame::Subscribe {
            channel: "items.events".into(),
        };
        let bytes: Vec<u8> = postcard::to_allocvec(&frame).unwrap();
        let decoded: HostFrame = postcard::from_bytes(&bytes).unwrap();
        assert_eq!(frame, decoded);
    }
}
