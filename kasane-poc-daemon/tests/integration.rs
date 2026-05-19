//! Integration tests against the real kasane-poc-daemon binary.
//!
//! Each test spawns its own daemon in a thread (no subprocess
//! needed, since the daemon's lib half exposes `serve()` directly),
//! connects to its unix socket, exercises request/response and the
//! subscribe/push path, and tears down. No tmux, no kak.

use std::io::ErrorKind;
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use kasane_poc_daemon::{
    decode_payload, encode_payload, read_frame, serve, socket_path, synthetic_items, write_frame,
};
use kasane_poc_protocol::{DaemonEnvelope, DaemonResponse, HostEnvelope, HostRequest};

static COUNTER: AtomicU64 = AtomicU64::new(0);

/// Spawn the daemon in a background thread on a unique session id
/// and wait until its socket is reachable. Returns the session name.
fn start_daemon() -> String {
    let pid = std::process::id();
    let n = COUNTER.fetch_add(1, Ordering::SeqCst);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let session = format!("poc-test-{pid}-{n}-{nanos:x}");
    let session_for_thread = session.clone();
    thread::spawn(move || {
        let _ = serve(&session_for_thread);
    });
    // Poll for socket appearance up to two seconds.
    let path = socket_path(&session);
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        if path.exists() {
            // Path exists, but the listener may not have called
            // accept() yet. Try a connect; if it fails with refused,
            // retry briefly.
            match UnixStream::connect(&path) {
                Ok(_) => return session,
                Err(e) if e.kind() == ErrorKind::ConnectionRefused => {}
                Err(e) => panic!("connect failed: {e}"),
            }
        }
        if Instant::now() >= deadline {
            panic!("daemon socket {path:?} never appeared");
        }
        thread::sleep(Duration::from_millis(10));
    }
}

fn connect(session: &str) -> UnixStream {
    let path = socket_path(session);
    let stream = UnixStream::connect(&path).expect("connect");
    stream.set_read_timeout(Some(Duration::from_secs(5))).ok();
    stream
}

/// Helper: send a typed `HostRequest` wrapped in an envelope with a
/// fresh request id, then read the response envelope and decode the
/// inner payload.
fn send_request(stream: &mut UnixStream, request_id: u32, request: HostRequest) -> DaemonEnvelope {
    let payload = encode_payload(&request).unwrap();
    write_frame(
        stream,
        &HostEnvelope::Request {
            request_id,
            payload,
        },
    )
    .unwrap();
    read_frame(stream).unwrap().unwrap()
}

#[test]
fn items_list_returns_synthetic_items() {
    let session = start_daemon();
    let mut stream = connect(&session);
    let envelope = send_request(&mut stream, 1, HostRequest::ItemsList { count: 5 });
    match envelope {
        DaemonEnvelope::Response {
            request_id,
            payload,
        } => {
            assert_eq!(request_id, 1);
            let response: DaemonResponse = decode_payload(&payload).unwrap();
            match response {
                DaemonResponse::Items(items) => assert_eq!(items, synthetic_items(5)),
                other => panic!("unexpected response: {other:?}"),
            }
        }
        other => panic!("unexpected envelope: {other:?}"),
    }
}

#[test]
fn items_list_count_zero_yields_empty_vec() {
    let session = start_daemon();
    let mut stream = connect(&session);
    let envelope = send_request(&mut stream, 7, HostRequest::ItemsList { count: 0 });
    match envelope {
        DaemonEnvelope::Response { payload, .. } => {
            let response: DaemonResponse = decode_payload(&payload).unwrap();
            match response {
                DaemonResponse::Items(items) => assert!(items.is_empty()),
                other => panic!("unexpected response: {other:?}"),
            }
        }
        other => panic!("unexpected envelope: {other:?}"),
    }
}

#[test]
fn items_list_above_cap_returns_error() {
    let session = start_daemon();
    let mut stream = connect(&session);
    let envelope = send_request(&mut stream, 2, HostRequest::ItemsList { count: 20_000 });
    match envelope {
        DaemonEnvelope::Response { payload, .. } => {
            let response: DaemonResponse = decode_payload(&payload).unwrap();
            match response {
                DaemonResponse::Error { message } => {
                    assert!(message.contains("20000"), "got: {message}");
                }
                other => panic!("expected error response, got: {other:?}"),
            }
        }
        other => panic!("unexpected envelope: {other:?}"),
    }
}

#[test]
fn subscribe_then_receive_tick() {
    let session = start_daemon();
    let mut stream = connect(&session);
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    write_frame(
        &mut stream,
        &HostEnvelope::Subscribe {
            channel: "items.events".to_string(),
        },
    )
    .unwrap();
    let envelope: DaemonEnvelope = read_frame(&mut stream).unwrap().unwrap();
    match envelope {
        DaemonEnvelope::Event { channel, payload } => {
            assert_eq!(channel, "items.events");
            let event: kasane_poc_protocol::DaemonEvent = decode_payload(&payload).unwrap();
            match event {
                kasane_poc_protocol::DaemonEvent::Tick { counter, .. } => {
                    assert!(counter < 10, "counter should be small early on");
                }
            }
        }
        other => panic!("expected event, got {other:?}"),
    }
}

#[test]
fn subscribe_to_unknown_channel_logs_error() {
    let session = start_daemon();
    let mut stream = connect(&session);
    write_frame(
        &mut stream,
        &HostEnvelope::Subscribe {
            channel: "nonexistent".to_string(),
        },
    )
    .unwrap();
    let envelope: DaemonEnvelope = read_frame(&mut stream).unwrap().unwrap();
    match envelope {
        DaemonEnvelope::Log { message } => {
            assert!(message.contains("nonexistent"), "got: {message}");
        }
        other => panic!("expected log envelope, got: {other:?}"),
    }
}
