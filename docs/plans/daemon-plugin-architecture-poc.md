# POC: three-piece daemon ↔ host ↔ wasm-plugin architecture

Date drafted: 2026-05-19. Status: scoping; no code yet.

## Why this exists

We have been building plugin features (lpr, the git-diff plugin, the
scrollbar diff overview ruler) as a mix of three patterns that
overlap: kakrc shell scripts shelling out to git, wasm plugins
shelling out to git via Command::SpawnProcess, and a kakrc shelling
out to a long-lived Rust daemon over a unix socket. The three
patterns step on each other (git_diff and lpr_diff both compute diff
data, the lpr daemon already has hunk information that the kakrc
publishes through ui_options for plugins to read). The conversation
on 2026-05-19 concluded that the right shape is a single architecture
where:

- The kak server owns buffers and user-facing commands (unchanged).
- A long-running daemon owns external-tool state and answers
  structured queries (git invocations, language-server connections,
  lpr-review state, etc.).
- A wasm plugin owns rendering and queries the daemon directly via a
  new host-mediated channel, bypassing the kakrc-relays-JSON-via-
  ui_options path that today's lpr_diff uses.

Before committing to this for the git integration (the next real
feature), we want a small proof-of-concept that exercises every
boundary with dummy data and forces us to make the unresolved design
decisions concrete.

## Goal

Build the smallest possible feature that exercises all three pieces
end-to-end:

- A dummy daemon that serves a configurable list of structured records
  on demand, and pushes events to subscribers on a timer.
- A wasm renderer plugin that queries the daemon, subscribes to a
  pushed event topic, and renders the responses as a column of styled
  lines in a kak buffer.
- A kakrc command that starts the daemon and triggers initial query.

The POC's primary purpose is to validate the architecture and force
decisions on the WIT shape; the secondary purpose is to leave a
working harness on disk that the git integration can be built on top
of by swapping the dummy data source for git invocations.

## Settled design decisions (from 2026-05-19 conversation)

1. **Subscription model**: manifest-declared topics, same pattern as
   existing pub/sub. The wasm plugin's kasane-plugin.kdl lists which
   daemon topics it subscribes to; the host wires them.
2. **Authority granularity**: coarse for the POC. Per-plugin grant of
   "can talk to daemon X" via a host authority enum entry. Per-channel
   gating is future work.
3. **Daemon discovery and lifecycle**: server-daemon-host order.
   - User runs a kakrc command (server-side).
   - The kakrc shells out to start the daemon process.
   - The daemon, on startup, connects to a kasane-host-managed
     registration socket and announces itself: name, channels,
     query-socket path.
   - The host marks the daemon as available; plugins can now use
     query_daemon against it.
4. **Wire format stress**: dummy data is a record with multiple fields
   (id, kind, message, line_number, optional payload bytes) rather
   than a flat list of strings. Forces the framing and serde to handle
   non-trivial records.
5. **Primitive name**: `query_daemon` for the request/response RPC,
   paired with `on_daemon_event` for daemon-pushed events delivered to
   subscribers.

## Architecture map

```
┌────────────┐        ┌─────────────┐        ┌──────────────────┐
│ kak server │──CMD──▶│ kakrc       │──spawn▶│ POC daemon       │
│ (buffers)  │        │ (thin shell)│        │ (Rust binary)    │
└────────────┘        └─────────────┘        └──────────────────┘
      ▲                                              │
      │                                              │ registers via
      │                                              │ host socket
      │                                              ▼
      │                                       ┌──────────────────┐
      │                                       │ kasane host      │
      │                                       │ (daemon registry)│
      │                                       └──────────────────┘
      │                                              │
      │                                              │ query_daemon
      │                                              │ on_daemon_event
      │                                              ▼
      │                                       ┌──────────────────┐
      │                                       │ POC wasm plugin  │
      │                                       │ (renderer)       │
      │                                       └──────────────────┘
      │                                              │
      └──────renders buffer content──────────────────┘
```

## Concrete components

### 1. POC daemon (`kasane-poc-daemon/`)

A new workspace crate. Single Rust binary.

- Takes one argument: `--host-socket <path>` (the host's registration
  socket the daemon connects to on startup).
- On startup: opens its own query socket at `$XDG_RUNTIME_DIR/
  kasane-poc-<kak_session>.sock`, then connects to the host
  registration socket and sends a `RegisterDaemon` message
  announcing its name (`poc`), its channels (`items.list`,
  `items.events`), and its query socket path.
- Serves two channels:
  - `items.list` — request: `{ count: u32 }`. Response: vector of
    `Item { id: u32, kind: String, message: String, line: u32,
    payload: Vec<u8> }`.
  - `items.events` — push channel. Every 2 seconds, broadcasts a
    `TickEvent { ts: u64, counter: u32 }` to all subscribed hosts.
- Wire format: postcard with COBS framing, same as
  kasane-bridge-protocol uses today.
- Estimated size: 200-300 lines.

### 2. POC wasm plugin (`examples/wasm/poc-renderer/`)

A renderer plugin using `define_plugin!`. Builds to a kpk.

- Manifest declares `authorities { host "query-daemon" }` and a new
  `daemon_subscriptions { "poc.items.events" }` block analogous to
  existing `subscribe_topics`.
- On `:poc-refresh` (or on a ui_option bump), calls
  `host_state::query_daemon("poc", request_bytes)` with a request for
  `items.list { count: 10 }` and stores the response in plugin state.
- Receives push events via the new
  `on_daemon_event(channel, payload_bytes)` WIT export when the
  daemon broadcasts a `TickEvent`.
- Renders state as a column of lines in a registered surface OR as
  decorations on a dedicated `*poc-items*` scratch buffer (decide
  during implementation; sidebar surface is more ambitious, buffer
  is faster to get working).
- Estimated size: 200-300 lines.

### 3. POC kakrc (`examples/wasm/poc-renderer/kakrc/poc.kak`)

- Defines `:poc-start` which:
  - Detects whether the host registration socket is published via a
    well-known env var or option (host writes the socket path into
    `$XDG_RUNTIME_DIR/kasane-host-<kak_session>.sock` on startup).
  - Shells out to spawn the daemon binary with `--host-socket <path>`.
  - Waits briefly for the daemon to register.
- Defines `:poc-refresh` which bumps a ui_option that the plugin
  observes and uses as a trigger to re-issue the query.
- Defines `:poc-stop` which terminates the daemon and tears down
  state (mirrors `:lpr-stop`).
- Estimated size: 50-80 lines.

### 4. Host changes (`kasane-core/`, `kasane-wit/`, `kasane-wasm/`)

The bulk of the host work.

- **WIT additions** in `kasane-wit/wit/plugin.wit`:
  - `query-daemon: func(daemon-name: string, request: list<u8>)
    -> result<list<u8>, query-daemon-error>` — synchronous RPC.
  - Two new Guest exports:
    - `on-daemon-event: func(daemon-name: string, channel: string,
      payload: list<u8>) -> kakoune-side-effects` for receiving
      pushed events.
    - Existing manifest schema gets a `daemon-subscriptions` block.
- **PluginAuthority::QueryDaemon** new variant.
- **Host registry**:
  - On kasane startup, open `$XDG_RUNTIME_DIR/kasane-host-<session>.
    sock` and listen for daemon registrations.
  - Maintain a `DaemonRegistry` mapping daemon-name to query socket
    and subscribed channels.
  - When a plugin calls `query_daemon`, look up the daemon in the
    registry, forward the request bytes to its query socket, return
    the response.
  - When a daemon pushes an event, route it to every plugin whose
    manifest declared the matching subscription.
- **SDK macro extension**: same shape as the publish_value /
  on_subscription routing we already have. `query_daemon` becomes a
  host_state helper auto-imported; `on_daemon_event` becomes a
  member of GUEST_EXPORT_METHODS that gets routed into the Guest
  trait impl.
- Estimated size: 300-500 lines across host + SDK.

## Boundaries and their tests

Every boundary gets a test, no boundary needs tmux.

| Boundary | Harness | Asserts |
|----------|---------|---------|
| Daemon ↔ kak (none in POC) | n/a | n/a; the kakrc just spawns the daemon, no kak protocol |
| Daemon ↔ host registration | kasane-bridge-style headless test | "given the daemon connects and sends RegisterDaemon, the host's DaemonRegistry contains it" |
| Daemon ↔ wasm plugin (query) | renderer-test-utils + mock daemon responses | "given mocked response R, plugin emits directive set D" |
| Daemon ↔ wasm plugin (push) | renderer-test-utils + injected event | "given on_daemon_event called with payload P, plugin state updates and emits redraw" |
| Plugin ↔ Element tree | renderer-test-utils | "given state S, annotate/display returns these directives" |
| Element tree ↔ CellGrid | one extension of the replay-bench setup | "one smoke case: full pipeline with POC plugin produces these cells" |

The bulk of the LOC sits in the daemon-side and plugin-side
boundaries. The CellGrid case is one happy-path assertion.

## Open questions for design discussion

These need to be decided before or during implementation.

1. **Surface or scratch buffer for the POC?** Sidebar surface
   exercises more new infrastructure (and would benefit from the
   wasm-surface bugs we already started investigating); scratch buffer
   is faster to get working. The POC's primary goal is the daemon
   channel, not the surface mechanic, so I lean scratch buffer for
   now, sidebar surface as a follow-up POC.

2. **Authority enum entry**. The new
   `PluginAuthority::QueryDaemon { daemon_name }` carries the
   daemon-name as data, or is a flat variant and the manifest
   declares which daemons it wants? Flat variant + manifest is
   simpler; data-carrying variant is more precise.

3. **Subscribe vs poll for events**. Per the conversation we want
   both. The subscribe path is on_daemon_event triggered by daemon
   pushes; the poll path is just calling query_daemon repeatedly.
   The POC implements both and the dummy daemon exercises both.

4. **Error handling on disconnect**. If the daemon dies, what does
   query_daemon return? An error variant the plugin handles, or does
   the host swallow and return empty? Probably an error variant; the
   POC's job is to design it.

5. **Registration socket path**. Hard-coded
   `$XDG_RUNTIME_DIR/kasane-host-<kak_session>.sock`, configurable
   via env var, or published via ui_option? Probably hard-coded for
   the POC.

## Out of scope for the POC

- Hot-reload of plugins when daemons come and go.
- Multiple daemons per kasane session.
- Authority gating beyond a coarse "can this plugin reach any
  daemon".
- Cross-session daemons (one daemon serving multiple kak sessions).
- The wasm-surface rendering path. The POC uses a scratch buffer.
- The full git integration. The POC's dummy data does not pretend
  to be git.

## Estimated effort

Two to three days of work assuming the WIT primitive design lands
cleanly on first iteration. Add one day if the host registration
socket plumbing surfaces a problem with how kasane's event loop
handles its own listening sockets (we have not done this before).

## Success criteria

- A user runs `:poc-start`, sees ten lines appear in a `*poc-items*`
  buffer.
- A user waits five seconds, sees the buffer update from on-daemon-
  event pushes.
- All four boundary tests above pass under `cargo test`.
- No tmux required at any point in the test suite.

## Next step

Confirm the scoping document with the user, then begin implementation
on a new worktree branch `daemon-poc` off upstream_port HEAD.
