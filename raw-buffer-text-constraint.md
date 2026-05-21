# Raw Buffer Text Constraint

## The problem in one sentence

The Kakoune `kak -ui json` wire protocol does not carry raw buffer text to
the client. It carries styled atoms that are the output of Kakoune-server's
highlighting pipeline, so any frontend plugin that needs raw buffer text
(for fold computation, indent analysis, LSP-shaped features, etc.) has no
in-protocol channel to read from.

## Why this matters

Kakoune positions itself as a server holding the buffer and clients
rendering it, but in practice highlighters run server-side and bake their
output into the atom stream before the client ever sees it. When a user
has `add-highlighter global/ number-lines -relative` enabled in their
kakrc, the line-number characters arrive at the client as atoms with the
`LineNumbers` face, and the client cannot distinguish them from buffer
content except through brittle face-name heuristics.

The fold plugin uncovered this concretely. Its indent algorithm reads
the leading whitespace of each line to derive fold levels. When fed
rendered atoms with `number-lines` active, every line's leading
character is a digit from the gutter, so every line resolves to fold
level 0 and no ranges are produced. The plugin works correctly on raw
text; it cannot work correctly on rendered text contaminated by a
text-modifying highlighter, and the protocol provides no way to receive
the former.

## What does not solve it

- **Filtering atoms by face.** Highlighter faces are user-configurable
  and there is no canonical "skip these faces" list. Fragile, doesn't
  generalize across user themes or third-party highlighters.
- **Moving Kakoune's gutters into Kasane widgets.** Works only for the
  gutters Kasane chooses to reimplement. Any other text-modifying
  highlighter — git-blame inline, indent guides on the Kakoune side,
  custom regex highlighters — reproduces the problem. The user retains
  the right to configure their kakrc; Kasane cannot enumerate every
  highlighter that might inject characters.
- **Requesting raw text on demand.** Synchronous round-trip on every
  plugin query is unacceptable for plugins that compute on every render
  tick. Memoization brings duplication back.

## The real options

The protocol design forces a trilemma. Pick one:

1. **Accept duplicate state explicitly.** Hold both rendered atoms (from
   `draw`) and raw text (from a side channel, e.g. `%val{buf_content}`
   piped through a Unix socket on `NormalIdle`/`InsertIdle` hooks),
   tag both with `BufferVersion`, write the cross-channel query rules,
   and pay the memory + reconciliation cost.

2. **Pick one channel.** Either keep only rendered atoms and accept that
   fold / LSP-shape / structural-edit plugins are out of scope forever,
   or keep only raw text and drop Kakoune-server highlighters in favor
   of Kasane-side rendering. Both are coherent products. Neither matches
   the current Kasane scope.

3. **Change the protocol.** Patch Kakoune upstream to expose structural
   data (raw text + range-based decorations) rather than pre-rendered
   atoms, or maintain a Kasane-specific Kakoune fork that does. Real
   work, uncertain upstream cooperation, ongoing fork maintenance cost.

## Where this leaves the fold plugin today

The fold plugin works end-to-end when the user does not run text-modifying
Kakoune highlighters (e.g. `number-lines`). The PR landing this work
fixes a separate manifest-flag bug that was preventing the plugin's
`FoldDirective`s from reaching the renderer at all; with that fix in
place, `:fold-indent` and `:fold-clear` produce visible folds on
appropriately-configured sessions. The `get-raw-lines-text` WIT addition
is scaffolding for option (1): it provides the plugin API surface that
would be backed by a real raw-text source if and when that source is
implemented. Today it falls through to `get_lines_text` because the
history backend it consults is never populated.

## Decision deferred

This document records the constraint and the option set. It does not
make the decision among options (1), (2), and (3). That decision is
upstream of Kasane's plugin roadmap and should be made before further
investment in fold-shaped, indent-guides-shaped, or LSP-shaped plugins.
