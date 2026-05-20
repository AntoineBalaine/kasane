//! Host-side registry of POC daemons.
//!
//! Each registered daemon is reachable via a unix socket whose path
//! is published by the kakrc that spawned the daemon. The renderer
//! observes ui_options for keys matching `kasane_*_daemon_socket`
//! and, for each one, opens an outbound connection and adds it to
//! this registry.
//!
//! Plugins call `query_daemon(name, request_bytes)` from inside
//! their wasm code. That call is routed through `HostState` into
//! `DaemonRegistry::query`, which sends the request to the
//! corresponding daemon and blocks on the matching response.
//!
//! The registry also reads daemon-pushed events (currently delivered
//! into a per-daemon inbound queue; the on_daemon_event delivery
//! into plugins lands in a later POC step).
//!
//! Singleton: there is one registry per kasane process, accessed via
//! `global()`. Per-plugin HostState instances all share the same
//! registry through Arc-cloning.

use std::collections::HashMap;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, LazyLock, Mutex, RwLock};
use std::thread;
use std::time::Duration;

use crossbeam_channel::{Receiver, Sender, bounded, unbounded};
use kasane_poc_protocol::{DaemonEnvelope, HostEnvelope, read_frame, write_frame};

/// Error variants returned to plugins from `query_daemon`.
///
/// Mirrors the WIT `query-daemon-error` variant so the conversion
/// layer in `host.rs` can map one to the other.
#[derive(Debug)]
pub enum QueryError {
    /// No daemon registered with that name.
    NotFound,
    /// The daemon was registered but the connection is broken.
    Disconnected(String),
    /// The daemon returned an internal error.
    DaemonError(String),
}

struct DaemonConn {
    /// Writer half of the unix stream. The reader half is owned by
    /// the per-daemon reader thread.
    writer: Mutex<UnixStream>,
    /// Monotonic request-id counter for correlating responses.
    next_request_id: AtomicU32,
    /// Outstanding requests waiting for their response.
    pending: Mutex<HashMap<u32, Sender<Result<Vec<u8>, QueryError>>>>,
    /// Daemon-pushed events for any subscribed channel. Each entry
    /// is (channel, opaque payload bytes); the host delivers these to
    /// plugins' on_daemon_event in a later POC step.
    event_inbox: Sender<(String, Vec<u8>)>,
    /// Receiver side of `event_inbox`, exposed so the host can drain
    /// pending events on each tick.
    event_outbox: Receiver<(String, Vec<u8>)>,
}

/// Process-global daemon registry. Cheaply cloned (Arc internally).
pub struct DaemonRegistry {
    inner: RwLock<HashMap<String, Arc<DaemonConn>>>,
}

static REGISTRY: LazyLock<Arc<DaemonRegistry>> = LazyLock::new(|| {
    Arc::new(DaemonRegistry {
        inner: RwLock::new(HashMap::new()),
    })
});

/// Get the process-wide daemon registry handle.
pub fn global() -> Arc<DaemonRegistry> {
    Arc::clone(&REGISTRY)
}

impl DaemonRegistry {
    /// Register a daemon at the given socket path. If a daemon with
    /// the same name is already registered, the old connection is
    /// dropped and replaced. Idempotent for repeated calls with the
    /// same path.
    pub fn register(&self, name: &str, path: &Path) -> Result<(), QueryError> {
        // If we already have a registration for this name, check if
        // it points at the same path. If yes, no-op. If no, replace.
        // For the POC, "same path" means string-equal PathBuf.
        {
            let r = self.inner.read().unwrap();
            if let Some(existing) = r.get(name)
                && existing.writer.lock().unwrap().peer_addr().ok().is_some()
            {
                // Existing connection looks alive; do not reopen.
                return Ok(());
            }
        }

        let stream = UnixStream::connect(path)
            .map_err(|e| QueryError::Disconnected(format!("connect {path:?}: {e}")))?;
        // No read timeout. The reader thread blocks in read_frame
        // forever waiting for events or responses; setting a timeout
        // turns clean idleness into EAGAIN that the reader_loop
        // treats as fatal.
        let writer = stream
            .try_clone()
            .map_err(|e| QueryError::Disconnected(format!("clone {path:?}: {e}")))?;
        let reader = stream;

        let (event_tx, event_rx) = unbounded();
        let conn = Arc::new(DaemonConn {
            writer: Mutex::new(writer),
            next_request_id: AtomicU32::new(1),
            pending: Mutex::new(HashMap::new()),
            event_inbox: event_tx,
            event_outbox: event_rx,
        });

        // Spawn the reader thread. It owns the reader half and routes
        // incoming frames into either pending request slots or the
        // event inbox.
        {
            let conn = Arc::clone(&conn);
            let name = name.to_string();
            thread::spawn(move || reader_loop(name, reader, conn));
        }

        self.inner.write().unwrap().insert(name.to_string(), conn);
        Ok(())
    }

    /// Send a request to the named daemon and block until the
    /// matching response arrives. `request_payload` is the opaque
    /// bytes the plugin produced — the host wraps them in a
    /// HostEnvelope::Request with a fresh request_id and reads back
    /// the matching DaemonEnvelope::Response.
    pub fn query(&self, name: &str, request_payload: Vec<u8>) -> Result<Vec<u8>, QueryError> {
        let conn = {
            let r = self.inner.read().unwrap();
            match r.get(name) {
                Some(c) => Arc::clone(c),
                None => return Err(QueryError::NotFound),
            }
        };

        let request_id = conn.next_request_id.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = bounded::<Result<Vec<u8>, QueryError>>(1);
        conn.pending.lock().unwrap().insert(request_id, tx);

        let envelope = HostEnvelope::Request {
            request_id,
            payload: request_payload,
        };

        {
            let mut w = conn.writer.lock().unwrap();
            write_frame(&mut *w, &envelope)
                .map_err(|e| QueryError::Disconnected(format!("write request: {e}")))?;
        }

        rx.recv_timeout(Duration::from_secs(10))
            .map_err(|_| QueryError::Disconnected("response timeout".to_string()))?
    }

    /// Drain pending events for a daemon. Returns each (channel,
    /// opaque payload bytes) pair the daemon pushed since the last
    /// drain. The host delivers these into plugins' on_daemon_event
    /// in a later POC step.
    pub fn drain_events(&self, name: &str) -> Vec<(String, Vec<u8>)> {
        let r = self.inner.read().unwrap();
        let Some(conn) = r.get(name) else {
            return vec![];
        };
        let mut out = Vec::new();
        while let Ok(event) = conn.event_outbox.try_recv() {
            out.push(event);
        }
        out
    }

    /// Send a Subscribe envelope to the named daemon.
    pub fn subscribe(&self, name: &str, channel: &str) -> Result<(), QueryError> {
        let conn = {
            let r = self.inner.read().unwrap();
            match r.get(name) {
                Some(c) => Arc::clone(c),
                None => return Err(QueryError::NotFound),
            }
        };
        let envelope = HostEnvelope::Subscribe {
            channel: channel.to_string(),
        };
        let mut w = conn.writer.lock().unwrap();
        write_frame(&mut *w, &envelope)
            .map_err(|e| QueryError::Disconnected(format!("write subscribe: {e}")))?;
        Ok(())
    }

    /// Returns the names of all currently registered daemons.
    pub fn registered_names(&self) -> Vec<String> {
        self.inner.read().unwrap().keys().cloned().collect()
    }
}

/// Reader thread. Pulls DaemonEnvelopes off the stream and routes
/// them into either pending request slots or the event inbox.
fn reader_loop(name: String, mut reader: UnixStream, conn: Arc<DaemonConn>) {
    loop {
        match read_frame::<_, DaemonEnvelope>(&mut reader) {
            Ok(Some(envelope)) => match envelope {
                DaemonEnvelope::Response {
                    request_id,
                    payload,
                } => {
                    let pending = conn.pending.lock().unwrap().remove(&request_id);
                    if let Some(tx) = pending {
                        let _ = tx.send(Ok(payload));
                    } else {
                        tracing::warn!(
                            daemon = %name,
                            %request_id,
                            "daemon response with no matching pending request"
                        );
                    }
                }
                DaemonEnvelope::Error {
                    request_id,
                    message,
                } => {
                    let pending = conn.pending.lock().unwrap().remove(&request_id);
                    if let Some(tx) = pending {
                        let _ = tx.send(Err(QueryError::DaemonError(message)));
                    } else {
                        tracing::warn!(
                            daemon = %name,
                            %request_id,
                            "daemon error with no matching pending request: {message}"
                        );
                    }
                }
                DaemonEnvelope::Event { channel, payload } => {
                    let _ = conn.event_inbox.send((channel, payload));
                }
                DaemonEnvelope::Log { message } => {
                    tracing::info!(daemon = %name, "daemon log: {message}");
                }
            },
            Ok(None) => {
                tracing::warn!(daemon = %name, "daemon connection closed");
                let mut pending = conn.pending.lock().unwrap();
                for (_, tx) in pending.drain() {
                    let _ = tx.send(Err(QueryError::Disconnected(
                        "daemon closed connection".to_string(),
                    )));
                }
                return;
            }
            Err(e) => {
                tracing::error!(daemon = %name, "reader_loop error: {e:#}");
                let mut pending = conn.pending.lock().unwrap();
                for (_, tx) in pending.drain() {
                    let _ = tx.send(Err(QueryError::Disconnected(e.to_string())));
                }
                return;
            }
        }
    }
}

/// Scan a ui_options map for keys matching `kasane_*_daemon_socket`
/// and register any newly-seen daemons in the registry. Called from
/// `sync_from_app_state` on every state update where OPTIONS is
/// dirty. Idempotent: already-registered daemons whose connection is
/// still alive are skipped.
///
/// The daemon name is extracted from the key by stripping the
/// `kasane_` prefix and `_daemon_socket` suffix:
/// `kasane_poc_daemon_socket` → `poc`, `kasane_git_daemon_socket` →
/// `git`.
pub fn ensure_registered_from_ui_options(ui_options: &HashMap<String, String>) {
    let registry = global();
    for (key, value) in ui_options {
        let Some(name) = key
            .strip_prefix("kasane_")
            .and_then(|rest| rest.strip_suffix("_daemon_socket"))
        else {
            continue;
        };
        let path = PathBuf::from(value);
        if let Err(e) = registry.register(name, &path) {
            tracing::error!(
                daemon = %name,
                path = ?path,
                "daemon registration failed: {e:?}"
            );
        }
    }
}
