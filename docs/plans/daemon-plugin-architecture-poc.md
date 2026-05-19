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
2. **Authority granularity**: no plugin authority gating in the POC.
   The daemon initiates the handshake, the host accepts whatever
   daemon registers, plugins query whichever daemons are available.
   We can add per-plugin or per-channel gating later if we ever need
   to defend against hostile plugins.
3. **Daemon discovery and lifecycle**: Way A. The daemon listens,
   the renderer connects outbound to it.
   - User runs a kakrc command (server-side).
   - The kakrc shells out to start the daemon process. The daemon
     opens its own socket and listens.
   - The kakrc sets a ui_option like
     `kasane_poc_daemon_socket=/run/foo.sock`.
   - The renderer observes the ui_option and connects outbound to
     that socket. Bidirectional traffic flows over that connection
     from then on.
   - Kasane never accepts inbound connections. The daemon owns its
     own listening surface, same as the lpr daemon today.
4. **Wire format stress**: dummy data is a record with multiple fields
   (id, kind, message, line_number, optional payload bytes) rather
   than a flat list of strings. Forces the framing and serde to handle
   non-trivial records.
5. **Primitive names**: `query_daemon` for the request/response RPC,
   paired with `on_daemon_event` for daemon-pushed events delivered to
   subscribers.
6. **Rendering target**: a kak scratch buffer (`*poc-items*`), not a
   wasm-surface sidebar. The POC's primary goal is the daemon channel,
   not the surface mechanic. The wasm-surface investigation stays out
   of scope for this POC.
7. **Error handling**: when a plugin calls query_daemon and the
   target daemon has died, the host returns an explicit error variant.
   The plugin pattern-matches and decides how to surface it.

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

## Implementation-time questions (not user-blocking)

All five user-blocking design questions were settled in the
2026-05-19 conversation and are recorded in the "Settled design
decisions" section above. The following are smaller questions that
the implementation needs to resolve along the way; they do not
require user confirmation before starting work.

1. **Subscribe vs poll for events**. Per the conversation we want
   both. The subscribe path is on_daemon_event triggered by daemon
   pushes; the poll path is just calling query_daemon repeatedly.
   The POC implements both and the dummy daemon exercises both.
2. **How the renderer-side observer of the ui_option triggers an
   outbound connect**. Probably a builtin host module that watches
   for any ui_option matching `kasane_*_daemon_socket` and opens
   the connection. Could also be plugin-specific via subscription.
3. **Where the kakrc puts the daemon's PID** so :poc-stop can kill
   it. Probably a sibling ui_option `kasane_poc_daemon_pid`. Same
   pattern lpr uses today.

## Out of scope for the POC

- Hot-reload of plugins when daemons come and go.
- Multiple daemons of the same name per kasane session.
- Plugin authority gating. The POC has none.
- Cross-session daemons (one daemon serving multiple kak sessions).
- The wasm-surface rendering path. The POC uses a scratch buffer.
- The full git integration. The POC's dummy data does not pretend
  to be git.

## Estimated effort

Two to three days of work assuming the WIT primitive design lands
cleanly on first iteration. Add one day if the renderer-side
observer of the daemon ui_option turns out to need plumbing we have
not done before.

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
