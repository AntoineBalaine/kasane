# Upstream Port Features

This document summarizes the features implemented in the `upstream_port` branch compared to the upstream master branch.

**Branch**: `upstream_port` (worktree: `kasane-port`)  
**Commits Ahead**: 66 commits  
**Changes**: 193 files changed, 19,970 insertions(+), 360 deletions(-)

## Major Feature Categories

### 1. Git Integration Daemon (NEW)

A complete daemon-based git integration system providing structured access to git operations:

- **`kasane-git-daemon` binary**: Standalone daemon serving git operations
  - `ls-tree`: File listing and directory traversal
  - `diff`: File diff operations
  - `blame`: File blame/attribution information
  
- **Git protocol wire format** (`kasane-git-protocol`): Defines communication protocol between daemon and plugins

- **Git-tree WASM plugin**: Consumes the git daemon for file listing operations in the UI

- **Git-diff & git-blame plugins**: Tier-1 to tier-2 spawner rewrite for efficient async operations

**Key Commits**:
- `c7f8392` feat(git-daemon): kasane-git-daemon binary serving ls-tree, diff, blame
- `d735230` feat(git-protocol): wire format for the kasane git daemon
- `ae52622` feat(git-tree): wasm plugin + kakrc consuming the git daemon for ls-tree

---

### 2. Daemon-Plugin Architecture POC

A proof-of-concept implementation of a three-piece daemon-plugin architecture, designed to support long-running background services coordinating with plugins:

#### Core Components

- **Protocol** (`kasane-poc-protocol`): Wire format for daemon ↔ plugin communication
  - Structured query/response messages
  - Event subscription mechanism
  - Tick broadcasts for periodic updates

- **Host Support** (`feat(poc-host)`):
  - Daemon registry for managing daemon processes
  - UI option-driven daemon registration
  - Lifecycle management and error handling

- **Plugin WIT Extensions** (`feat(poc-wit)`):
  - `query_daemon` import: Plugins can query daemon state
  - `on_daemon_event` Guest export: Framework routes daemon events to plugins
  - Bidirectional event flow

- **POC Daemon** (`kasane-poc-daemon`):
  - Dummy daemon implementation serving `ItemsList` queries
  - `Tick` broadcast events for periodic updates
  - Demonstrates daemon-plugin communication patterns

#### Plugin Integration

- **POC WASM Plugin**: 
  - Queries the daemon
  - Renders results to Kakoune scratch buffer
  - Consumes daemon events via `on_daemon_event`

- **Kakrc Commands**:
  - `:poc-start`: Initialize daemon and connect plugin
  - `:poc-refresh`: Trigger daemon query
  - `:poc-set-count`: Configure daemon behavior (example parameter)
  - `:poc-stop`: Cleanup and shutdown

- **Kakrc Renderer**: Populates `*poc-items*` scratch buffer via printf-multi-arg eval + kakrc render helper

#### Architecture Notes

- **Pull-only model**: Plugins pull data from daemons; daemons push events to plugins. Push-side machinery dropped for simplicity.
- **Error resilience**: Removed fatal read timeout in registry; simplified error handling
- **End-to-end smoke test**: Passes basic integration smoke test

**Key Commits**:
- `7dc92d9` feat(poc-protocol): wire format for the daemon-plugin POC
- `a575318` feat(poc-host): daemon registry + ui_option-driven registration
- `2ed232d` feat(poc-wit): add query_daemon import and on_daemon_event Guest export
- `eb101ce` feat(poc-daemon): dummy daemon serving ItemsList queries and Tick broadcasts
- `f634b74` feat(poc-renderer): wasm plugin that queries the POC daemon and renders to a scratch buffer
- `de3de25` feat(poc-kakrc): :poc-start, :poc-refresh, :poc-set-count, :poc-stop
- `08faa4f` feat(poc-renderer): populate *poc-items* scratch buffer via printf-multi-arg eval + kakrc render helper
- `fe5c344` refactor(poc): drop push-side machinery; daemon-plugin axis is pull-only

---

### 3. Plugin SDK Improvements

Significant enhancements to the plugin development experience and infrastructure:

- **Pub/Sub System**:
  - `publish_value` routing from user impl block to Guest export
  - `on_subscription` framework-side routing
  - Plugins can broadcast state changes to each other
  - SDK macro routes messages automatically
  - Documented in plugin cookbook

- **ABI Version 6.4.0**:
  - Updated all plugin manifests to ABI 6.4.0
  - Compatibility layer for host-side handler dispatch
  - Support for both new unified and legacy interline-only annotate paths

- **Manifest Tooling** (NEW):
  - KDL (KDL Document Language) manifest format support
  - JSON schema generation for manifest validation
  - KDL-LSP integration for editor support during plugin development
  - Replaces previous manifest formats with unified KDL approach

- **Plugin Testing Framework**:
  - `kasane-plugin-test-utils` crate imported into core
  - Native unit test harness for WASM plugins
  - Mock host support for offline testing

**Key Commits**:
- `0520b71` feat(plugin-sdk): route publish_value / on_subscription from user impl block to Guest export
- `6b9004c` chore(plugins): bump abi_version to 6.4.0 in plugin manifests + gitignore plugin Cargo.locks
- `e2e389d` feat: manifest tooling (KDL format + JSON schema + kdl-lsp)
- `66e2e48` feat: import kasane-plugin-test-utils crate (rework deferred)

---

### 4. Test Infrastructure (NEW)

Comprehensive test harness and integration testing framework for Kasane:

#### Shell-Based Test Framework

- **littlecheck**: Python implementation of LLVM's testing framework
  - RUN commands with stdout/stderr assertions
  - CHECK / CHECK-NEXT / CHECK-NOT / CHECK-REGEX patterns
  - Line-based diff assertions
  - Integrated fixture setup

- **Test Driver**: `kasane-test` shell script for running test suites
  - Fixture management (temporary directories, test data)
  - tmux integration for interactive editor tests
  - Deterministic output capture
  - Sleep-until polling for asynchronous operations

#### LPR Test Suite

Comprehensive Local PR Review backend testing with 8 test categories:

1. **Lifecycle Tests** (`01-lifecycle.sh`):
   - LPR daemon startup/shutdown
   - Plugin initialization
   - Buffer lifecycle

2. **Comments Tests** (`02-comments.sh`):
   - Comment creation, editing, deletion
   - Threading and nested comments
   - Comment metadata preservation

3. **Export Tests** (`03-export.sh`):
   - Export to various formats
   - Metadata serialization
   - Round-trip consistency

4. **Diff Publisher Tests** (`04-diff-publisher.sh`):
   - Diff generation and caching
   - Incremental updates
   - Multi-file handling

5. **Threads Publisher Tests** (`05-threads-publisher.sh`):
   - Parallel comment thread handling
   - Thread synchronization
   - Concurrent access patterns

6. **PR Review Flow Tests** (`06-pr-review-flow.sh`):
   - End-to-end PR review workflow
   - State machine transitions
   - Integration with Kakoune

7. **Statistics Tests** (`07-stats.sh`):
   - Comment count tracking
   - Review progress metrics
   - Performance statistics

8. **Working-Tree Mode Tests** (`08-working-tree-mode.sh`):
   - Working tree detection
   - Dirty state handling
   - Local file diff presentation

#### Self-Tests

Validation tests for the test infrastructure itself:
- Fixture setup (`01-fixture-setup.sh`)
- Sleep-until polling (`02-test-sleep-until.sh`)
- tmux capture (`03-tmux-capture.sh`)
- Set -e integration (`04-sleep-until-set-e.sh`)

**Key Commits**:
- `0df7972` feat: import test-harness shell driver into kasane core
- Test harness directory: `test-harness/` with full infrastructure

---

### 5. LPR Backend Integration

Import and integration of the Local PR Review backend into kasane core:

- **LPR Daemon** (`kasane-lpr-daemon`):
  - Manages PR review state
  - Serves comment operations
  - Provides diff generation
  - Handles working-tree mode

- **LPR Protocol** (`kasane-lpr-protocol`):
  - Structured messages for comment operations
  - Diff publishing protocol
  - Working-tree vs. committed diff modes

- **LPR Kakrc Integration**:
  - `:lpr-stop` command for graceful shutdown
  - PR review buffer lifecycle management
  - Comment UI integration

- **LPR Plugins**:
  - `lpr-diff`: Renders diffs in the editor
  - `lpr-render`: Renders comments and threads
  - Both upgraded to tier-2 spawner model

- **Working-Tree Mode**:
  - Support for reviewing uncommitted changes
  - Local file diff presentation
  - Dirty state tracking

**Key Commits**:
- `a0b1a1d` feat: import LPR backend (daemon + protocol) into kasane core
- `5eed88f` feat(lpr-kakrc): add :lpr-stop teardown command
- `6078214` feat(plugins): ABI 6.4 rebuild — indent-guides, scrollbar, lpr-diff, lpr-render

---

### 6. Plugin Ecosystem

Expansion and consolidation of WASM plugins into examples:

- **Six Renderer Plugins** imported under `examples/wasm/`:
  - `cursor-line`: Highlights active cursor line
  - `indent-guides`: Displays indentation visual guides
  - `scrollbar`: Shows scrollbar in gutter
  - `git-diff`: Marks changed lines from git diff
  - `git-blame`: Shows blame information inline
  - `git-tree`: File tree from git daemon

- **Renderer Test Utils** (`kasane-renderer-test-utils`):
  - Refactored and re-included in workspace
  - Migrated off deleted upstream symbols
  - Support for both TUI and GPU backends

- **Fixes**:
  - Indent-guides: Fixed to emit Insert before HideRange (satisfies INV-INLINE-1 invariant)
  - Scrollbar: Removed lpr-threads workaround, now consumes only git.diff.marks
  - All plugins updated to ABI 6.4.0

**Key Commits**:
- `dafedfe` feat: import six renderer plugins under examples/wasm
- `cbbb14e` refactor(renderer-test-utils): rename, re-include in workspace, migrate off deleted upstream symbols
- `750cf57` feat(plugins): git-diff + git-blame tier-1 to tier-2 spawner rewrite
- `e5f1360` fix(indent-guides): emit Insert before HideRange to satisfy INV-INLINE-1

---

### 7. Color Schemes

New color scheme support for visual customization:

- **Tokyo Night (Night)**: Pure black background variant
  - Optimized for terminal emulators with true-black support
  - High contrast colors for readability
  - Full semantic token support

- **Tokyo Night (Storm)**: Alternative variant with slightly lighter background
  - Balanced contrast for various terminals
  - Popular color palette with wide adoption

Both schemes include:
- Full syntax highlighting token support
- UI element theming
- Cursor and selection colors
- Search and diagnostic highlighting

**Key Commits**:
- `d683efb` feat(colors): add Tokyo Night (Storm) colorscheme
- `97e6b43` fix(colors/tokyo-night): switch from Storm to Night palette with pure-black background

---

### 8. Editor Integrations

Integration with complementary Kasane ecosystem tools:

- **Scooter** (Interactive Find-and-Replace TUI):
  - Kakrc wrappers for launching scooter in tmux popup
  - Integration with cursor positioning
  - Result handling for Kakoune

- **Tuicr** (Terminal UI Code Review):
  - Kakrc wrappers for editor-integrated code review
  - Jump-to-line integration
  - External editor opening from review context

Both under `integrations/` directory with documented launch patterns.

**Key Commits**:
- `5afc463` feat(integrations): import scooter + tuicr kakrc wrappers under integrations/

---

### 9. Host & Rendering Improvements

Core infrastructure fixes and enhancements:

- **Absolute File Lines**:
  - Annotators can now reference absolute file positions
  - Better support for cross-file references

- **Cross-Feature Fixups**:
  - Rendering improvements for plugin interactions
  - WIT primitive additions for new plugin capabilities

- **Render Pipeline Fixes**:
  - SegmentMap construction reinstatement in Salsa view path
  - Proper handling of overlapping annotations

- **Handler Dispatch Improvements**:
  - Legacy annotate path preservation for plugins with unified interline-only output
  - Backward compatibility for ABI 6.3 plugins

- **Indent Guide Fixes**:
  - Proper DisplayDirective ordering (Insert before HideRange)
  - Satisfies rendering invariant INV-INLINE-1

**Key Commits**:
- `8d06270` feat(host): absolute file lines for annotators + cross-feature fixups
- `665f671` feat: host renderer fixes and WIT primitives
- `5b8b638` fix(render): reinstate SegmentMap construction in the Salsa view path
- `a991c65` fix(host): keep legacy annotate path for plugins whose unified output is interline-only

---

## Documentation Additions

- **Plugin Cookbook** (`plugin-cookbook.md`): Explains SDK macro routing requirement for pub/sub
- **Plans** (`docs/plans/`):
  - Design doc for daemon-plugin three-piece architecture POC
  - Design doc for migrating LPR sidebar onto surfaces mechanic
  - Final POC design decisions recorded (2026-05-19)

---

## Summary Statistics

- **Total Commits**: 66 ahead of upstream master
- **Files Changed**: 193
- **Insertions**: 19,970
- **Deletions**: 360
- **Net Lines Added**: 19,610

### Breakdown by Category

| Category | Feature Area | Status |
|----------|--------------|--------|
| Infrastructure | Git daemon + protocol | Complete |
| Architecture | Daemon-plugin POC | Complete |
| SDK | Pub/sub system, manifest tooling | Complete |
| Testing | Shell harness, LPR tests | Complete |
| Backends | LPR integration | Complete |
| Plugins | 6 example plugins + ecosystem | Complete |
| UX | Color schemes, integrations | Complete |
| Quality | Host fixes, rendering improvements | Complete |

---

## Notable Design Decisions

1. **Pull-Only Daemon Model**: Daemons push events to plugins; plugins pull data from daemons
2. **KDL Manifest Format**: Unified manifest specification with LSP tooling
3. **ABI 6.4.0**: Backward-compatible handler dispatch with legacy path support
4. **Tier-2 Spawner Model**: Async plugin operations via structured task spawning
5. **Test Framework Choice**: Shell-based with littlecheck for deterministic testing

---

## Next Steps

- Merge `upstream_port` into main development branches
- Complete LPR surface migration from sidebar pattern
- Expand daemon ecosystem with additional services
- Performance profiling of daemon-plugin communication
- User documentation for new features
