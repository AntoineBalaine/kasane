# fold

Indent-based code folding for kasane, computed on demand via a Kakoune
prompt command.

## What this PR adds

A new WASM plugin at `examples/wasm/fold/` plus the kakrc fragment that
drives it.

- **`src/compute.rs`** — pure algorithm. Ports Neovim's `foldlevelIndent`
  (`reference/nvim_fold.c:2846` in this workspace) into a tri-state
  per-line foldlevel with neighbour-min resolution for blank /
  foldignore lines, then collapses the level vector into nested
  `(start, end)` ranges. No host imports.
- **`src/lib.rs`** — plugin glue. `define_plugin!` macro: state binds
  `kasane_fold_request` (the dispatch trigger), `shiftwidth` (from
  settings → kak option → default 8). `on_state_changed_effects`
  dispatches on request transitions: `indent` runs compute and stores
  ranges, `clear` empties them. Buffer-content change auto-clears
  stale ranges. `display()` emits one `FoldDirective` per stored range.
- **`kakrc/fold.kak`** — defines `:fold-indent` and `:fold-clear`,
  each writing `kasane_fold_request=<method>` to window `ui_options`.
- **`kasane-plugin.kdl`** — manifest at abi_version 6.4.0, annotator
  handler flag, view deps on `buffer-content options settings`.
- **`Cargo.toml`** — standard SDK consumer, `cdylib` + `rlib`,
  `test-harness` feature so the algorithm is exerciseable native.

## Design choices and where they come from

- **On-demand compute** (not reactive). User invokes `:fold-indent`;
  the plugin computes once and stores ranges in plugin state until a
  buffer edit invalidates them or `:fold-clear` runs. Discussion and
  rationale in `/tank/projects/kasane/docs/folds.md`.
- **Single-plugin strategy** with a method-name dispatcher rather than
  one plugin per fold method. Same design doc covers the alternative
  (multi-plugin) and the reason we picked single.
- **No Vim-style incremental fold update.** Recompute from scratch on
  the post-edit buffer. Avoids the ~600 lines of
  `foldUpdateIEMSRecurse` bookkeeping in `nvim_fold.c` that exist
  specifically to support reactive updates.

## Test coverage

`cargo test --features test-harness` runs 19 tests, 19 pass:

- 13 algorithm primitives (`leading_indent_cells`, `raw_foldlevel`,
  `resolve_levels`, `ranges_from_levels`, end-to-end
  `compute_indent_folds`, `foldnestmax` clamp, edge cases).
- 6 Neovim spec ports, each named `nvim_<line>_<scenario>` and
  documenting the source line in `reference/nvim_fold_spec.lua`:
  - `nvim_102_basic_indent_levels`
  - `nvim_162_nested_fold_levels_match_indent`
  - `nvim_303_blank_lines_inherit_lower_neighbour`
  - `nvim_345_combine_fold_after_separator_removed`
  - `nvim_486_visual_blockwise_insertion_levels`
  - `nvim_497_pre_insert_levels` / `nvim_497_post_insert_levels`

Seven `:move`-flavoured tests in the Neovim spec were intentionally
skipped — they verify Vim's incremental-update behaviour when `:move`
shuffles lines with existing folds in place. Our on-demand recompute
model produces correct ranges for the post-move buffer but does not
preserve Vim's manual fold state across the move, so those tests would
either fail or be tautological. The decision and the test list are
documented in `compute.rs` and again in the design doc.

Clippy is clean with `-D warnings`.

## Build status

- `cargo build --release --target wasm32-wasip2` succeeds. Artifact
  at `target/wasm32-wasip2/release/kasane_wasm_fold.wasm`, ~250 KB.
- `kasane plugin build .` produces a `.kpk` at
  `target/kasane/kasane-wasm-fold-0.1.0.kpk`.
- `kasane plugin install` activates the plugin alongside the existing
  seven (`indent_guides`, `scrollbar`, `git_diff`, `git_blame`,
  `lpr_diff`, `lpr_render`, `git_tree`). Confirmed via
  `kasane plugin list`.
- `setup.sh` at `/tank/projects/kasane/setup.sh` was modified (outside
  this worktree) to include `fold` in the build / install loops and
  to source `fold.kak` from the generated `~/.config/kak/kasane.kak`.

## What is confirmed to work end-to-end

- Plugin loads, registers as active, and is discovered by the host
  alongside the other seven plugins.
- `:fold-indent` writes `kasane_fold_request=indent` to the window's
  `ui_options` strmap. Kakoune emits `SetUiOptions` to kasane, the
  host sets `DirtyFlags::OPTIONS`, and the plugin's
  `on_state_changed_effects` fires with `request=Some("indent")` and
  takes the indent branch. Verified end-to-end against
  `~/.local/state/kasane/kasane.log.<date>`.
- `:fold-clear` works symmetrically with `request=Some("clear")` and
  empties `fold_ranges`.
- The `last_processed_request` change-detection prevents redundant
  recompute on every tick when the request value hasn't moved.
- Buffer-content dirty bit auto-clears stale ranges and resets
  `last_processed_request` so a follow-up `:fold-indent` after an
  edit triggers a fresh compute.
- The pure compute path returns the right ranges for raw text — every
  unit test passing is the witness for that.

## What is NOT working in a live kasane right now

Visible folds do not appear when `:fold-indent` runs in a session
where the user's kakrc has `add-highlighter global/ number-lines
-relative` active.

Cause: `host_state::get_lines_text(start, end)` returns the
concatenated atoms of each rendered line. When kakoune's
`number-lines` highlighter is active, the line-number gutter and its
separator (` 1│`, ` 2│`, etc.) are part of those atoms. The plugin
parses one leading space, hits the digit, and resolves every line to
foldlevel 0 — so the dispatcher returns zero ranges and `display()`
emits nothing. Confirmed by logging the raw bytes of every line the
host returns (see commit message for the byte dump).

This is not a bug in `compute.rs` — fed the actual file bytes the
algorithm produces the correct levels and ranges. It is also not
unique to this plugin: the indent-guides plugin in the same install
silently degrades on the same setup for the same reason (its guides
do not render on `indented.txt` either).

## Two paths to a working live demo

1. **Switch to kasane's native line-numbers widget.** Enable
   `line-numbers` in `~/.config/kasane/kasane.kdl` and drop the
   `add-highlighter global/ number-lines -relative` line from your
   kakrc. Line numbers then live in kasane's gutter, separate from
   buffer atoms, and `get_lines_text` returns real buffer text. This
   was the original intent — the comment in setup.sh's kasane.kdl
   block ("line-numbers widget intentionally omitted: kakrc enables
   kakoune's native relative-numbers highlighter") documents the
   tradeoff. No plugin changes needed.
2. **Add a raw-text host API.** New `host-state` function (e.g.
   `get-raw-line-text`) that returns kakoune's actual buffer text,
   bypassing the rendered-atom path. Plugin-side change is trivial;
   host-side change is in kasane-port. This fix benefits every plugin
   that needs raw buffer text (indent-guides, fold, future LSP-y
   plugins) and is the correct long-term architecture, but it's
   bigger than a plugins-only PR.

Neither path is in this PR. This PR is the plugin itself — the
upstream choice is left for follow-up.

## Branch / worktree

- Branch: `fold-plugin` (off `upstream_port` at `97e6b43`).
- Worktree: `/tank/projects/kasane/kasane-fold/`.
- Files in this PR: everything under `examples/wasm/fold/`.

## Try it

```
# Install (assuming kasane on PATH and the plugin is at this dir)
kasane plugin build .
kasane plugin install target/kasane/kasane-wasm-fold-0.1.0.kpk

# Source the kakrc from your kak config (or rely on setup.sh)
echo 'source "%val{config}/path/to/fold.kak"' >> ~/.config/kak/kasane.kak

# Add "fold" to your kasane.kdl plugins block
# (and follow one of the two paths above for the data-source bug)

# In kakoune:
:fold-indent
:fold-clear
```
