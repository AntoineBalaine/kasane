#!/usr/bin/env bash
# kasane container-reset recovery script.
#
# This container periodically wipes /home/claude and cargo-installed
# binaries (everything outside /tank and ~/.claude). Run this script
# after a reset to restore:
#   - ~/.config/kak/kakrc                (flash + cmd history + kaktree + gitdiff + local-pr-review + git-tree)
#   - ~/.config/kasane/kasane.kdl        (enabled plugin list + widgets)
#   - ~/.config/kasane/plugins.lock      (reinstall all 7 kasane plugins)
#   - ~/.cache/kakoune/                  (history file location)
#   - kasane-lpr-daemon                  (release; rebuilt if missing)
#   - kasane-git-daemon                  (debug; rebuilt if missing)
#   - /tmp/kasane-fixture/               (test repo with known diff + nested file)
#
# /tank survives resets, so the kasane binary, the bundled kakoune,
# the plugin sources, the flash.ts.kak repo, the external/kaktree
# checkout, and the local-pr-review repo are all already there —
# no need to redownload them.
#
# As of 2026-05-20 the kasane upstream rebase landed on the
# `port` worktree at /tank/projects/kasane/worktrees/port/.
# Plugin sources moved into `examples/wasm/<plugin>/` inside that
# worktree, and the lpr daemon now lives in the kasane workspace as
# `kasane-lpr-daemon`.
#
# KASANE_BIN points at the debug build, not release. Manual testing
# happens against the debug build by policy (2026-05-19) so
# debug_assert invariants surface latent bugs at the moment they
# trigger rather than masking them under -C debug-assertions=off.

set -euo pipefail

KASANE_ROOT=/tank/projects/kasane/worktrees/port
KASANE_BIN=/tank/projects/kasane/worktrees/port/target/debug/kasane
PLUGINS_DIR=$KASANE_ROOT/examples/wasm
FLASH_DIR=/tank/projects/kasane/external/flash.ts.kak
KAKTREE_DIR=/tank/projects/kasane/external/kaktree
LPR_DAEMON_BIN=/tank/projects/kasane/worktrees/port/target/release/kasane-lpr-daemon
GIT_DAEMON_BIN=/tank/projects/kasane/worktrees/port/target/debug/kasane-git-daemon

# Build kasane if the binary doesn't exist
if [ ! -x "$KASANE_BIN" ]; then
    echo "==> Building kasane (debug)"
    (cd "$KASANE_ROOT" && cargo build >/dev/null)
else
    echo "==> kasane already built at $KASANE_BIN"
fi

# Fail early if the /tank assets we depend on aren't there.
for required in "$KASANE_BIN" "$FLASH_DIR/flash.kak" \
                "$PLUGINS_DIR/git-diff/kasane-plugin.kdl" \
                "$PLUGINS_DIR/git-blame/kasane-plugin.kdl" \
                "$PLUGINS_DIR/indent-guides/kasane-plugin.kdl" \
                "$PLUGINS_DIR/scrollbar/kasane-plugin.kdl" \
                "$PLUGINS_DIR/lpr-diff/kasane-plugin.kdl" \
                "$PLUGINS_DIR/lpr-render/kasane-plugin.kdl" \
                "$PLUGINS_DIR/lpr-render/kakrc/local-pr-review.kak" \
                "$PLUGINS_DIR/git-diff/kakrc/gitdiff-show-ref.kak" \
                "$PLUGINS_DIR/git-tree/kasane-plugin.kdl" \
                "$PLUGINS_DIR/git-tree/kakrc/git-tree.kak"; do
    if [ ! -e "$required" ]; then
        echo "ERROR: missing $required — /tank state corrupted?" >&2
        exit 1
    fi
done

# ============================================================================
# Runtime dependencies for the local-pr-review kakrc. The kakrc shells
# out to socat (Unix-socket client to the lpr daemon) and jq (JSON
# parser for the daemon's responses). git is needed for git-diff,
# git-blame, and lpr-* git operations. If any are missing the lpr
# commands return "unexpected response kind" or fail outright.
# ============================================================================

missing=""
for dep in socat jq git; do
    command -v "$dep" >/dev/null 2>&1 || missing="$missing $dep"
done
if [ -n "$missing" ]; then
    echo "==> Installing missing runtime deps:$missing"
    if command -v apt >/dev/null 2>&1; then
        sudo apt install -y $missing
    elif command -v dnf >/dev/null 2>&1; then
        sudo dnf install -y $missing
    elif command -v pacman >/dev/null 2>&1; then
        sudo pacman -S --noconfirm $missing
    elif command -v brew >/dev/null 2>&1; then
        brew install $missing
    else
        echo "ERROR: no supported package manager found. Install$missing manually." >&2
        exit 1
    fi
fi

echo "==> Creating config directories"
mkdir -p ~/.config/kak ~/.config/kasane ~/.cache/kakoune

echo "==> Writing ~/.config/kak/kasane.kak"
# setup.sh fully owns kasane.kak: it is regenerated from scratch on every
# run and must not be hand-edited (changes here would be lost). The user's
# personal kakrc is left alone after the one-time bootstrap below.
cat > ~/.config/kak/kasane.kak <<KAKRC
source "/tank/projects/kasane/external/flash.ts.kak/flash.kak"

map global normal <a-s> ': flash<ret>'

# ============================================================================
# Persistent \`:\` prompt history
# ============================================================================
hook global KakBegin .* %{
    evaluate-commands %sh{
        f="\$HOME/.cache/kakoune/cmd_history"
        [ -r "\$f" ] || exit 0
        printf 'set-register : %s\n' "\$(cat "\$f")"
    }
}

hook global KakEnd .* %{
    nop %sh{
        mkdir -p "\$HOME/.cache/kakoune"
        printf '%s' "\$kak_quoted_reg_colon" > "\$HOME/.cache/kakoune/cmd_history"
    }
}

# ============================================================================
# kaktree (file tree) — skipped when kaktree.kak is not present
# ============================================================================
evaluate-commands %sh{
    f="/tank/projects/kasane/external/kaktree/rc/kaktree.kak"
    [ -r "\$f" ] || exit 0
    printf 'source "%s"\n' "\$f"
    cat <<'KAKTREE'
hook global WinSetOption filetype=kaktree %{
    remove-highlighter buffer/numbers
    remove-highlighter buffer/matching
    remove-highlighter buffer/wrap
    remove-highlighter buffer/show-whitespaces
}
kaktree-enable
KAKTREE
}

# ============================================================================
# git-diff plugin: kakrc command for past-diff browsing
# ============================================================================
source "$PLUGINS_DIR/git-diff/kakrc/gitdiff-show-ref.kak"

define-command -override gitdiff-toggle-gutter %{
    set-option -add window ui_options %sh{
        cur=""
        for kv in \$kak_opt_ui_options; do
            case "\$kv" in
                kasane_git_diff_show_gutter=*) cur="\${kv#*=}" ;;
            esac
        done
        case "\$cur" in
            true) echo "kasane_git_diff_show_gutter=false" ;;
            *)    echo "kasane_git_diff_show_gutter=true"  ;;
        esac
    }
}

define-command -override gitdiff-toggle-inline %{
    set-option -add window ui_options %sh{
        cur=""
        for kv in \$kak_opt_ui_options; do
            case "\$kv" in
                kasane_git_diff_show_inline=*) cur="\${kv#*=}" ;;
            esac
        done
        case "\$cur" in
            true) echo "kasane_git_diff_show_inline=false" ;;
            *)    echo "kasane_git_diff_show_inline=true"  ;;
        esac
    }
}

# Re-run \`git diff\` after the buffer is written to disk. The git-diff plugin
# observes \`kasane_git_diff_refresh\` (a strmap key inside ui_options) and
# re-spawns the diff job whenever the token bumps.
hook global BufWritePost .* %{
    set-option -add window ui_options %sh{
        echo "kasane_git_diff_refresh=\$(date +%s%N)"
    }
}

# Manual trigger if you want to re-poll without saving (e.g. you edited the
# working-tree file outside of kak).
define-command -override gitdiff-refresh %{
    set-option -add window ui_options %sh{
        echo "kasane_git_diff_refresh=\$(date +%s%N)"
    }
}

# ============================================================================
# local-pr-review (tier 1.5)
# ============================================================================
source "$PLUGINS_DIR/lpr-render/kakrc/local-pr-review.kak"
set-option global lpr_daemon_bin '$LPR_DAEMON_BIN'
set-option global lpr_kasane_bin '$KASANE_BIN'

# ============================================================================
# git-tree (three-piece daemon-plugin architecture)
# ============================================================================
source "$PLUGINS_DIR/git-tree/kakrc/git-tree.kak"
set-option global git_tree_daemon_bin '$GIT_DAEMON_BIN'

# ============================================================================
# tuicr integration — PR-review TUI in a tmux popup. Press 'e' inside
# tuicr to send the focused file + line back to this kak session via a
# per-invocation wrapper. With an LPR session active, :tuicr defaults to
# the LPR base..compare range; otherwise pass an explicit revset.
# ============================================================================
source "$KASANE_ROOT/integrations/tuicr/tuicr.kak"
KAKRC

# Ensure the user's personal kakrc sources kasane.kak. setup.sh never
# rewrites kakrc after the first bootstrap: if the file does not exist
# it is created with just the source line; if it exists but the line is
# absent the line is appended; if the line is already present nothing
# happens. Hand-edits in kakrc survive across setup.sh runs.
kakrc_path="$HOME/.config/kak/kakrc"
kasane_source_line='source "%val{config}/kasane.kak"'
if [ ! -e "$kakrc_path" ]; then
    echo "==> Creating fresh ~/.config/kak/kakrc with kasane source line"
    printf '%s\n' "$kasane_source_line" > "$kakrc_path"
elif ! grep -Fxq "$kasane_source_line" "$kakrc_path"; then
    echo "==> Appending kasane source line to existing ~/.config/kak/kakrc"
    printf '\n%s\n' "$kasane_source_line" >> "$kakrc_path"
else
    echo "==> ~/.config/kak/kakrc already sources kasane.kak (leaving it alone)"
fi

echo "==> Writing ~/.config/kasane/kasane.kdl"
cat > ~/.config/kasane/kasane.kdl <<'KASANE_KDL'
widgets {
    mode slot="status-left" text=" {editor_mode} " face="white,blue+b"
    position slot="status-right" text=" {cursor_line}:{cursor_col} "
    // line-numbers widget intentionally omitted: kakrc enables kakoune's
    // native relative-numbers highlighter (`add-highlighter global/
    // number-lines -relative`), and rendering kasane's gutter on top of
    // it produces a duplicate column. Re-enable here if you ever drop
    // the kakoune highlighter and want kasane to draw line numbers.
    cursorline kind="background" line="cursor" face="default,rgb:303030"
}

plugins {
    enabled "indent_guides" "scrollbar" "git_diff" "git_blame" "lpr_diff" "lpr_render" "git_tree"
}
KASANE_KDL

echo "==> Building plugin packages (kpks)"
for p in indent-guides scrollbar git-diff git-blame lpr-diff lpr-render git-tree; do
    echo "    $p"
    (cd "$PLUGINS_DIR/$p" && "$KASANE_BIN" plugin build . >/dev/null 2>&1)
done

echo "==> Installing plugin packages"
for p in indent-guides scrollbar git-diff git-blame lpr-diff lpr-render git-tree; do
    kpk=$(ls "$PLUGINS_DIR/$p"/target/kasane/*.kpk 2>/dev/null | head -1)
    if [ -z "$kpk" ]; then
        echo "ERROR: no .kpk produced for $p" >&2
        exit 1
    fi
    "$KASANE_BIN" plugin install "$kpk" >/dev/null
    echo "    $p"
done

echo "==> Resolving plugins.lock"
"$KASANE_BIN" plugin resolve >/dev/null

# kasane-lpr-daemon: target/ lives under /tank so the release binary
# normally survives resets, but the kakrc fails closed if it's missing.
# A defensive `cargo build` is cheap when nothing changed (cargo's
# fingerprint check short-circuits) and rebuilds from source if the
# binary was wiped.
if [ ! -x "$LPR_DAEMON_BIN" ]; then
    echo "==> Building kasane-lpr-daemon (release)"
    (cd "$KASANE_ROOT" && cargo build --release -p kasane-lpr-daemon >/dev/null)
else
    echo "==> kasane-lpr-daemon already built at $LPR_DAEMON_BIN"
fi

# kasane-git-daemon: built in debug like the kasane binary so debug_assert
# invariants fire under manual testing (per the 2026-05-19 policy).
if [ ! -x "$GIT_DAEMON_BIN" ]; then
    echo "==> Building kasane-git-daemon (debug)"
    (cd "$KASANE_ROOT" && cargo build -p kasane-git-daemon >/dev/null)
else
    echo "==> kasane-git-daemon already built at $GIT_DAEMON_BIN"
fi

# ============================================================================
# Symlink kasane and the bundled (newer) kakoune binary onto a writable
# directory that is (or can be) on PATH. Try the canonical cargo location
# first, then ~/.local/bin, then /opt/rust/cargo/bin (docker default).
# ============================================================================

BIN_DIR=""
for candidate in "$HOME/.cargo/bin" "$HOME/.local/bin" /opt/rust/cargo/bin; do
    if [ -d "$candidate" ] && [ -w "$candidate" ]; then
        BIN_DIR=$candidate
        break
    fi
done
if [ -z "$BIN_DIR" ]; then
    # None of the candidates exist. Create ~/.local/bin and use that.
    mkdir -p "$HOME/.local/bin"
    BIN_DIR="$HOME/.local/bin"
fi

echo "==> Symlinking kasane and kak onto PATH ($BIN_DIR)"
ln -sf "$KASANE_BIN" "$BIN_DIR/kasane"
ln -sf /tank/projects/kasane/external/kakoune-master/src/kak "$BIN_DIR/kak"
case ":$PATH:" in
    *":$BIN_DIR:"*) ;;
    *) echo "    note: $BIN_DIR is not on PATH; add it to your shell rc" ;;
esac

# ============================================================================
# Test fixture in /tmp/kasane-fixture/ — a git repo with known committed
# history plus one uncommitted change, plus an indented source file for
# the indent-guides plugin. /tmp is wiped on container reset, so this
# block recreates the fixture every time setup.sh runs.
# ============================================================================

FIXTURE=/tmp/kasane-fixture
echo "==> Building test fixture at $FIXTURE"
rm -rf "$FIXTURE"
mkdir -p "$FIXTURE"

cd "$FIXTURE"
git init -q
git config user.email t@t
git config user.name t

cat > sample.txt <<'SAMPLE'
line 1
line 2
line 3
line 4
line 5
line 6
line 7
line 8
line 9
line 10
SAMPLE
git add sample.txt
git commit -q -m "initial"

# Working-tree changes only — NOT committed — so git_diff has every kind
# of hunk to render against HEAD: one modification, two additions, one
# deletion.
sed -i '3s/.*/line 3 MODIFIED/' sample.txt
sed -i '5a\new line A\nnew line B' sample.txt
sed -i '/^line 8$/d' sample.txt

cat > indented.txt <<'INDENTED'
fn main() {
    if let Some(x) = get() {
        for item in x {
            do_something(
                with_indented(
                    nested,
                    args,
                ),
            );
        }
    }
}
INDENTED
git add indented.txt
git commit -q -m "indented"

cd /

echo
echo "================================================================"
echo "Setup complete."
echo "================================================================"
echo
echo "Kasane binary:    $KASANE_BIN (also on PATH as \`kasane\`)"
echo "Test repo:        $FIXTURE/"
echo "Test files:       $FIXTURE/sample.txt, $FIXTURE/indented.txt"
echo
echo "Launch:"
echo "    cd $FIXTURE && kasane sample.txt"
echo
echo "----------------------------------------------------------------"
echo "Plugin test commands (run at the kak \`:\` prompt inside kasane)"
echo "----------------------------------------------------------------"
echo
echo "indent_guides — open indented.txt and look for │ guides at every"
echo "  indent level (always on, no toggle):"
echo "      cd $FIXTURE && kasane indented.txt"
echo
echo "scrollbar — full-height ┃/│ column on the right edge of every line"
echo "  (always on, no toggle). When git_diff is enabled and the buffer"
echo "  has diff marks, the column also renders a VSCode-style overview"
echo "  ruler: each bar row maps proportionally to a span of buffer lines"
echo "  and is tinted yellow / green / red when a modified / added /"
echo "  deletion mark falls in that span. On sample.txt with the diff"
echo "  enabled you should see four coloured bands distributed along the"
echo "  full height of the bar at the rows corresponding to lines 3, 6,"
echo "  7, and 9."
echo
echo "git_diff — enable the gutter:"
echo "      :set-option -add window ui_options \"kasane_git_diff_show_gutter=true\""
echo "  Expected on sample.txt:"
echo "    line 3  → ~ (modified: \"line 3 MODIFIED\")"
echo "    line 6  → + (added: \"new line A\")"
echo "    line 7  → + (added: \"new line B\")"
echo "    line 9  → _ (deletion marker for original line 8)"
echo "  Edit any line and :write to verify auto-refresh fires."
echo "  Inline removed-line view:"
echo "      :set-option -add window ui_options \"kasane_git_diff_show_inline=true\""
echo
echo "git_blame — enable inline blame at cursor line:"
echo "      :set-option -add window ui_options \"kasane_git_blame_enabled=true\""
echo "  Move the cursor with j/k; the end of the current line shows"
echo "  \"author · short-sha · age · summary\" for the committed line."
echo
echo "lpr_diff and lpr_render — start a review against HEAD:"
echo "      :lpr-start HEAD"
echo "  The lpr daemon spawns and a sidebar pane opens with the file list."
echo "  The same +/~/_ gutter glyphs render on the modified lines via lpr_diff."
echo "  Add a comment:"
echo "      :lpr-comment"
echo "  Type a body in insert mode, hit Esc, hit Enter to save. lpr_render"
echo "  shows the 💬 emoji in the gutter on the threaded line plus an"
echo "  inline preview row with the body text below."
echo "  End the review session:"
echo "      :lpr-stop"
echo "  This kills the daemon, removes the socket, drops the sidebar pane,"
echo "  and clears the diff and thread overlays in the current window."
echo "  Verify with \`pgrep -f kasane-lpr-daemon\` (should be empty) and"
echo "  \`ls \$XDG_RUNTIME_DIR/kasane-lpr-*.sock\` (the socket file should"
echo "  be gone)."
echo
echo "git_tree — three-piece daemon-plugin architecture demo."
echo "  Open the *git-tree* view of the current buffer's repo:"
echo "      :git-tree-start"
echo "  This spawns kasane-git-daemon for the repo, publishes its socket"
echo "  via the kasane_git_daemon_socket ui_option (the host's"
echo "  DaemonRegistry observes the option and connects outbound), creates"
echo "  the *git-tree* scratch buffer, and triggers the first refresh."
echo "  The buffer fills with one line per ls-tree entry of HEAD."
echo "  Change the revision shown by the next refresh:"
echo "      :git-tree-set-revision <ref>"
echo "      :git-tree-refresh"
echo "  End the session:"
echo "      :git-tree-stop"
echo "  Verify with \`pgrep -f kasane-git-daemon\` (should be empty) and"
echo "  \`ls \$XDG_RUNTIME_DIR/kasane-git-*.sock\` (the socket file should"
echo "  be gone)."
echo "  Architecture notes: the plugin pulls structured records from the"
echo "  daemon via query_daemon over a unix socket; the host relays the"
echo "  bytes without inspecting the payload; the daemon runs real git"
echo "  invocations (git ls-tree, git diff -U<n>, git blame --porcelain)"
echo "  and parses the output into typed records. This is the architecture"
echo "  template for future plugin features (status sidebar, hunk staging,"
echo "  LSP adapter, and so on)."
echo
echo "Quit kasane with :q (or :q! to discard unsaved changes)."
echo "================================================================"
