//! Integration test for the host-side daemon registry.
//!
//! Spawns the real kasane-poc-daemon in a background thread,
//! exercises the registry's register / query / subscribe / drain_events
//! API, and asserts on the bytes that flow through. No kak, no tmux,
//! no wasm — pure registry library test.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use kasane_poc_daemon::{serve, socket_path, synthetic_items};
use kasane_poc_protocol::{
    DaemonEvent, DaemonResponse, HostRequest, decode_payload, encode_payload,
};
use kasane_wasm::daemon_registry::{QueryError, ensure_registered_from_ui_options, global};

static COUNTER: AtomicU64 = AtomicU64::new(0);

/// Start a daemon in-process and return (session_name, socket_path
/// as String for ui_options).
fn start_daemon() -> (String, String) {
    let pid = std::process::id();
    let n = COUNTER.fetch_add(1, Ordering::SeqCst);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let session = format!("reg-test-{pid}-{n}-{nanos:x}");
    let session_for_thread = session.clone();
    thread::spawn(move || {
        let _ = serve(&session_for_thread);
    });
    let path = socket_path(&session);
    let deadline = Instant::now() + Duration::from_secs(2);
    while !path.exists() {
        if Instant::now() >= deadline {
            panic!("daemon socket {path:?} never appeared");
        }
        thread::sleep(Duration::from_millis(10));
    }
    // Brief settle so the listener is past bind into accept.
    thread::sleep(Duration::from_millis(50));
    let path_str = path.to_string_lossy().to_string();
    (session, path_str)
}

/// Distinct daemon name per test so the singleton registry doesn't
/// collide between cases.
fn unique_daemon_name() -> String {
    let pid = std::process::id();
    let n = COUNTER.fetch_add(1, Ordering::SeqCst);
    format!("regtest_{pid}_{n}")
}

#[test]
fn register_then_query_returns_payload_bytes() {
    let (_session, sock) = start_daemon();
    let name = unique_daemon_name();
    let mut opts = HashMap::new();
    opts.insert(format!("kasane_{name}_daemon_socket"), sock);
    ensure_registered_from_ui_options(&opts);

    let registry = global();
    assert!(registry.registered_names().iter().any(|n| n == &name));

    let request = HostRequest::ItemsList { count: 4 };
    let payload = encode_payload(&request).unwrap();
    let response_bytes = registry.query(&name, payload).unwrap();
    let response: DaemonResponse = decode_payload(&response_bytes).unwrap();
    match response {
        DaemonResponse::Items(items) => assert_eq!(items, synthetic_items(4)),
        other => panic!("unexpected response: {other:?}"),
    }
}

#[test]
fn query_unknown_daemon_returns_not_found() {
    let result = global().query("definitely_not_registered_xyz", vec![]);
    match result {
        Err(QueryError::NotFound) => {}
        other => panic!("expected NotFound, got {other:?}"),
    }
}

#[test]
fn subscribe_then_drain_yields_tick_payload() {
    let (_session, sock) = start_daemon();
    let name = unique_daemon_name();
    let mut opts = HashMap::new();
    opts.insert(format!("kasane_{name}_daemon_socket"), sock);
    ensure_registered_from_ui_options(&opts);

    let registry = global();
    registry.subscribe(&name, "items.events").unwrap();

    // The broadcaster ticks every two seconds. Wait up to five.
    let deadline = Instant::now() + Duration::from_secs(5);
    let events = loop {
        let drained = registry.drain_events(&name);
        if !drained.is_empty() {
            break drained;
        }
        if Instant::now() >= deadline {
            panic!("no tick received within 5s");
        }
        thread::sleep(Duration::from_millis(100));
    };
    assert!(events.iter().any(|(c, _)| c == "items.events"));
    let (_, payload) = events.into_iter().next().unwrap();
    let event: DaemonEvent = decode_payload(&payload).unwrap();
    match event {
        DaemonEvent::Tick { counter, .. } => {
            assert!(counter < 10);
        }
    }
}

#[test]
fn second_register_call_is_idempotent_when_path_unchanged() {
    let (_session, sock) = start_daemon();
    let name = unique_daemon_name();
    let mut opts = HashMap::new();
    opts.insert(format!("kasane_{name}_daemon_socket"), sock);
    ensure_registered_from_ui_options(&opts);
    let count_before = global().registered_names().len();
    ensure_registered_from_ui_options(&opts);
    let count_after = global().registered_names().len();
    assert_eq!(count_before, count_after);
}
