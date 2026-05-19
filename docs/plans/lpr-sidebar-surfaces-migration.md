# LPR sidebar migration onto the surfaces mechanic

Snapshot date: 2026-05-19. Status: research complete, implementation
deferred. Companion to `status.md` task #6 and `status2_upstreamupdates.md`
stage five.

## Why this exists

The local-pr-review file-list sidebar today is rendered by a
`tmux split-window` issued from the lpr kakrc, which spawns a second
`kasane` client attached to the same kak server and renamed `sidebar`.
The two clients share a kak server, the sidebar client runs `:lpr-files`
on startup, and `<ret>` is rebound inside the sidebar's `*lpr-files*`
buffer to route `:edit` calls back to the main client via
`evaluate-commands -client <main>`.

This works, but it borrows the windowing model from the terminal
multiplexer rather than owning it inside the renderer. That is in
tension with the project's broader direction: kasane has its own
renderer, the plugin host exposes a first-class surface API, and the
canonical pattern is for plugins that want a pane to register a
surface, not to shell out to tmux. The user reiterated this position
on 2026-05-19: tmux is for manual plugin testing, not for primary
windowing.

The decision to migrate is recorded in `status2_upstreamupdates.md`
section "LPR sidebar surface mechanic: open question to investigate",
which framed it as a research question to be answered before the
sidebar work was touched during the rebase. This document is the
answer to that research question.

## The research question

Status2 stated the question as:

> Given a buffer the user is editing, can a plugin register a surface
> that places a second renderable area alongside the editing buffer,
> that the plugin populates with its own content, that responds to its
> own key events, that can launch an `:edit` against the main editing
> area, and that survives the lifetime of an LPR session?

The answer is yes. The upstream surfaces mechanic at
`kasane-wit/wit/plugin.wit` lines 890 through 968 and 2011 through
2024 provides every primitive we need.

## What the WIT primitives give us

Surface declaration and lifecycle:

- `surfaces() -> list<surface-descriptor>` returns the plugin's static
  surfaces, called once at bootstrap preflight before `on-init`. Not
  the right fit for the lpr sidebar, because the sidebar only exists
  while a review is active.
- `Command::register-surface(dynamic-surface-config)` and
  `Command::unregister-surface(surface-key)` create and destroy
  surfaces at runtime. This is the right primitive for the lpr
  sidebar: `:lpr-start` registers the surface, `:lpr-stop`
  unregisters it.

Surface placement (line 917):

- `surface-placement::dock(dock-position::left)` places the surface
  flush against the left edge of the main editing area, exactly
  matching the current visual position of the tmux-split sidebar.
- Other variants exist (`split-focused`, `split-from`, `tab`,
  `tab-in`, `float`) for plugins that want other layouts; we do not
  need them for the lpr sidebar.

Surface rendering and input (lines 2015 through 2024):

- `render-surface(surface-key, surface-view-context) -> option<element-handle>`
  returns the surface's content as an abstract element tree, which
  the host then paints. The element tree can include all the same
  building blocks the lpr-render plugin already uses elsewhere
  (`flex_column`, `text`, styled atoms, interactive hit regions).
- `handle-surface-event(surface-key, surface-event, surface-event-context) -> list<command>`
  receives key, mouse, drop, focus-gained, focus-lost, and resize
  events scoped to the surface. The plugin returns a list of commands
  the host then dispatches.
- `handle-surface-state-changed(surface-key, dirty-flags) -> list<command>`
  notifies the surface that app state has changed (any standard
  dirty-flags from kasane-core), letting the plugin re-render in
  response to buffer switches, option changes, etc.

Routing `:edit` back to the main editing area:

- `Command::eval-command(string)` evaluates a Kakoune command string
  in the calling client's context. This is the same primitive the
  rest of the lpr kakrc already uses for daemon I/O. Emitting
  `eval-command("edit /absolute/path/to/file")` from
  `handle-surface-event` when the user presses `<ret>` over a file
  row routes the edit back to the main editing area.

## What the migration looks like

The implementation has three pieces.

### Piece one: the lpr_render plugin owns the sidebar surface

Today the file list is rendered into a Kakoune scratch buffer named
`*lpr-files*` by the `lpr-files` kakrc command, which shells out to
the lpr daemon socket and writes the response into the buffer. The
file list is rendered as plain text lines that the user navigates with
normal Kakoune motions, and `<ret>` is rebound in that buffer to
trigger `lpr-sidebar-jump`.

In the migrated model, the lpr_render plugin gains state for the file
list (already partly there for thread-related queries) and a
sidebar-surface registration. The state shape is roughly:

```
struct SidebarState {
    files: Vec<FileEntry>,   // { rel_path, reviewed, hunk_count }
    focused_row: usize,
    visible: bool,
}
```

The plugin's surface implementation:

- `surfaces()` returns an empty list — we do not want the sidebar at
  bootstrap. Dynamic registration only.
- On `:lpr-start`, the kakrc emits a `Command::register-surface`
  effect with a dynamic-surface-config whose key is e.g.
  `lpr.sidebar`, size-hint is a vertical band roughly 40 cells wide,
  and placement is `dock(left)`. (Mechanism for the kakrc to emit a
  Command varies; the existing path uses `set-option ui_options` and
  a plugin observer. The cleanest route is to add a tiny
  plugin-message that the lpr_render plugin listens for and responds
  to by emitting register-surface from its own update handler.)
- `render-surface("lpr.sidebar", ctx)` returns an element tree
  representing the file list. Use `flex_column` of `text` rows with
  one row per file, styled to indicate reviewed vs unreviewed.
- `handle-surface-event("lpr.sidebar", event)` handles key events:
  `<up>` and `<down>` move `focused_row`, `<ret>` emits
  `eval-command("edit " + absolute_path_of(files[focused_row]))`.
- `handle-surface-state-changed("lpr.sidebar", dirty)` re-renders on
  active-session changes (so adding files to the review or switching
  reviews updates the list).

The daemon protocol does not need to change. The plugin keeps the
same socket query (`{"kind":"file_list"}`) that the kakrc currently
issues, but issues it from plugin code instead of from
`evaluate-commands %sh{}`. The lpr_render plugin already shells out
to the daemon for thread queries; this is a parallel call.

### Piece two: the kakrc shrinks

The following commands and the surrounding plumbing in the lpr kakrc
go away or become much simpler:

- `lpr-sidebar-open` — replaced by the plugin's own
  `register-surface` emission, triggered by the existing
  `:lpr-start` ui_option bump.
- `lpr-sidebar-close` — replaced by `unregister-surface` emitted by
  the plugin on `:lpr-stop`.
- `lpr-sidebar-toggle` — unchanged in user-visible behaviour, but
  internally toggles a plugin state flag rather than spawning or
  killing a tmux pane.
- `lpr-sidebar-jump` — removed entirely; navigation lives in the
  plugin's `handle-surface-event` keyed off `<ret>`.
- `lpr-files` as a kakrc command — kept for users who want to open
  the file list as a regular Kakoune buffer (no sidebar), but the
  sidebar pathway no longer routes through it.
- The `lpr_sidebar_open` / `lpr_main_client` /
  `lpr_kasane_bin` / `lpr_auto_sidebar` options become unnecessary
  for the sidebar itself. They may still serve the "open as a regular
  buffer" pathway.

### Piece three: `:lpr-stop` becomes a clean teardown

The current `:lpr-stop` command (added 2026-05-19, commit 5eed88f)
calls `lpr-sidebar-close` to drop the second kasane client and let
tmux reap the pane. After the migration, `:lpr-stop` simply emits a
plugin-message that triggers `unregister-surface` from inside the
plugin. The tmux dependency in `:lpr-stop` disappears.

## Why this is not on the immediate work list

The migration is straightforward in shape but non-trivial in scope.
It touches three layers (the plugin's state machine, the kakrc, and
the daemon-query plumbing inside the plugin), and the wasm plugin
host's surface routing has not been exercised by any of the existing
bundled plugins, so there is a small but real risk of hitting host
bugs analogous to the pub/sub silent-no-op bug we fixed in commit
0520b71. Those would need to be addressed before the migration can
ship.

The right next step before implementation is a small probe: register
a minimal "hello world" surface from the existing lpr_render plugin
(no state, fixed content, dock left), confirm it shows up in the
renderer with the correct placement, and confirm a `<ret>` key event
reaches `handle-surface-event`. If the probe works the full migration
is a straightforward translation of the file-list logic from kakrc to
plugin code. If the probe surfaces host bugs, those become a
prerequisite work item.

That probe is the next concrete task whenever this item is picked up.

## Risks and unknowns

The two areas where I am not yet certain are the following.

First, the mechanism for issuing a plugin Command from the kakrc.
The existing path uses ui_option bumps that the plugin observes via
its declared deps, which is fine for triggering re-renders but not
obviously the right shape for "emit register-surface from this
plugin's next tick". The likely route is `Command::plugin-message`,
which `lpr_render` would need to declare it handles, but I have not
traced the full handler chain to confirm. This is the first thing to
verify when the probe begins.

Second, the layout interaction between a dock-left surface and the
main editing buffer. The current tmux-split setup means the main
client is rendered into a tmux pane of reduced width and the inner
kasane renders to that pane's full width. With a native dock-left
surface, kasane renders both panes itself and is responsible for
making the main editing area's reported width reflect the smaller
post-dock dimension. Whether this happens automatically (the surface
mechanic transparently shrinks the main area) or requires plumbing
work in kasane-core is unknown. If it requires plumbing, that becomes
prerequisite work.
