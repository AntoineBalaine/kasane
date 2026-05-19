//! Dummy daemon for the daemon-plugin POC.
//!
//! Library half. The binary in `main.rs` is a thin wrapper that
//! parses CLI flags and runs `serve()`.
//!
//! Wire format: postcard payloads with a 4-byte little-endian length
//! prefix. Simpler than COBS for the POC; framing recovery is not a
//! concern at this layer.

use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
pub use kasane_poc_protocol::{decode_payload, encode_payload, read_frame, write_frame};
use kasane_poc_protocol::{
    DaemonEnvelope, DaemonEvent, DaemonResponse, HostEnvelope, HostRequest, Item,
};

/// Compute the deterministic socket path for the daemon given a kak
/// session name. Both the daemon and any client (host, test, kakrc)
/// construct the same path from the same session name.
pub fn socket_path(kak_session: &str) -> PathBuf {
    let runtime = std::env::var("XDG_RUNTIME_DIR")
        .unwrap_or_else(|_| std::env::temp_dir().to_string_lossy().to_string());
    Path::new(&runtime).join(format!("kasane-poc-{kak_session}.sock"))
}

/// Produce a deterministic list of synthetic items. Same input gives
/// same output, so tests can assert on content.
pub fn synthetic_items(count: u32) -> Vec<Item> {
    (0..count)
        .map(|i| {
            let kind = match i % 3 {
                0 => "info",
                1 => "warn",
                _ => "error",
            };
            Item {
                id: i,
                kind: kind.to_string(),
                message: format!("item #{i} ({kind})"),
                line: (i + 1) * 7,
                payload: vec![(i & 0xff) as u8; 4],
            }
        })
        .collect()
}

/// Shared state across the listener loop, the per-connection threads,
/// and the broadcaster thread.
struct Shared {
    counter: AtomicU32,
    subscribers: Mutex<Vec<Arc<Mutex<UnixStream>>>>,
    shutdown: AtomicBool,
}

/// Run the daemon. Blocks until shutdown.
///
/// `kak_session` determines the socket path. If the socket file
/// already exists, it is removed (the previous instance is assumed
/// dead).
pub fn serve(kak_session: &str) -> Result<()> {
    let path = socket_path(kak_session);
    // Best-effort remove of a stale socket.
    let _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(&path).with_context(|| format!("bind {path:?}"))?;

    let shared = Arc::new(Shared {
        counter: AtomicU32::new(0),
        subscribers: Mutex::new(Vec::new()),
        shutdown: AtomicBool::new(false),
    });

    // Broadcaster thread: every 2 seconds, push a Tick event to every
    // subscribed connection.
    {
        let shared = Arc::clone(&shared);
        thread::spawn(move || broadcaster_loop(shared));
    }

    eprintln!("kasane-poc-daemon listening on {path:?}");

    for incoming in listener.incoming() {
        if shared.shutdown.load(Ordering::Relaxed) {
            break;
        }
        let stream = match incoming {
            Ok(s) => s,
            Err(e) => {
                eprintln!("accept failed: {e}");
                continue;
            }
        };
        let shared = Arc::clone(&shared);
        thread::spawn(move || {
            if let Err(e) = handle_connection(stream, shared) {
                eprintln!("connection error: {e}");
            }
        });
    }

    // Clean up the socket file on exit.
    let _ = std::fs::remove_file(&path);
    Ok(())
}

fn handle_connection(stream: UnixStream, shared: Arc<Shared>) -> Result<()> {
    // Split the stream into a reader half (owned by this thread, no
    // mutex needed) and a writer half (shared with the broadcaster
    // via Arc<Mutex<>>). UnixStream::try_clone gives a second handle
    // on the same file descriptor; reads through one and writes
    // through the other are independent at the kernel level.
    let reader = stream;
    let writer = Arc::new(Mutex::new(reader.try_clone().context("clone stream")?));
    loop {
        if shared.shutdown.load(Ordering::Relaxed) {
            return Ok(());
        }
        let envelope: Option<HostEnvelope> = read_frame(&mut &reader)?;
        let Some(envelope) = envelope else {
            // Clean EOF. Drop subscription, return.
            let mut subs = shared.subscribers.lock().unwrap();
            subs.retain(|s| !Arc::ptr_eq(s, &writer));
            return Ok(());
        };
        match envelope {
            HostEnvelope::Request {
                request_id,
                payload,
            } => {
                let reply = match decode_payload::<HostRequest>(&payload) {
                    Ok(request) => {
                        let response = handle_request(request);
                        match encode_payload(&response) {
                            Ok(payload) => DaemonEnvelope::Response {
                                request_id,
                                payload,
                            },
                            Err(e) => DaemonEnvelope::Error {
                                request_id,
                                message: format!("encode response: {e}"),
                            },
                        }
                    }
                    Err(e) => DaemonEnvelope::Error {
                        request_id,
                        message: format!("decode request: {e}"),
                    },
                };
                let mut w = writer.lock().unwrap();
                write_frame(&mut *w, &reply)?;
            }
            HostEnvelope::Subscribe { channel } => {
                if channel == "items.events" {
                    let mut subs = shared.subscribers.lock().unwrap();
                    if !subs.iter().any(|s| Arc::ptr_eq(s, &writer)) {
                        subs.push(Arc::clone(&writer));
                    }
                } else {
                    let mut w = writer.lock().unwrap();
                    write_frame(
                        &mut *w,
                        &DaemonEnvelope::Log {
                            message: format!("unknown channel: {channel}"),
                        },
                    )?;
                }
            }
            HostEnvelope::Unsubscribe { channel: _ } => {
                let mut subs = shared.subscribers.lock().unwrap();
                subs.retain(|s| !Arc::ptr_eq(s, &writer));
            }
        }
    }
}

fn handle_request(request: HostRequest) -> DaemonResponse {
    match request {
        HostRequest::ItemsList { count } => {
            if count > 10_000 {
                DaemonResponse::Error {
                    message: format!("count {count} exceeds 10000"),
                }
            } else {
                DaemonResponse::Items(synthetic_items(count))
            }
        }
    }
}

fn broadcaster_loop(shared: Arc<Shared>) {
    loop {
        if shared.shutdown.load(Ordering::Relaxed) {
            return;
        }
        thread::sleep(Duration::from_secs(2));
        let counter = shared.counter.fetch_add(1, Ordering::Relaxed);
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let event = DaemonEvent::Tick { ts, counter };
        let payload = match encode_payload(&event) {
            Ok(p) => p,
            Err(e) => {
                tracing_eprintln(&format!("encode tick event failed: {e}"));
                continue;
            }
        };
        let envelope = DaemonEnvelope::Event {
            channel: "items.events".to_string(),
            payload,
        };
        let subs = shared.subscribers.lock().unwrap().clone();
        for sub in subs {
            let mut stream = sub.lock().unwrap();
            // Ignore write errors; the connection will be cleaned up
            // when its handler thread next reads EOF.
            let _ = write_frame(&mut *stream, &envelope);
        }
    }
}

fn tracing_eprintln(msg: &str) {
    eprintln!("[kasane-poc-daemon] {msg}");
}
