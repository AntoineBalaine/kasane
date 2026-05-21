# kasane test-harness — common helpers.
#
# Sourced from each test's preamble. Sets up a hermetic HOME, exports
# fixtures, registers an EXIT-trap cleanup. Helpers below are the
# public API; see docs/plans/kasane-test-harness.md for the contract.

set -e

# Allow override; default to a known kasane install location.
: "${KASANE_BIN:=/tank/projects/kasane/worktrees/kasane/target/release/kasane}"
: "${KAK_BIN:=/tank/projects/kasane/kakoune-master/src/kak}"

command -v tmux >/dev/null || {
    echo "test-harness: tmux is required" >&2
    exit 1
}

# Fresh hermetic HOME.
HOME=$(mktemp -d)
cd "$HOME"
export TMPDIR=$HOME

# Derive XDG paths inside the hermetic HOME so the editor doesn't pick
# up the user's real config.
if env | grep -q ^XDG_CONFIG_HOME=; then
    XDG_CONFIG_HOME=$HOME/.config
fi
if env | grep -q ^XDG_RUNTIME_DIR=; then
    XDG_RUNTIME_DIR=$HOME/xdg_runtime_dir
    mkdir -m 700 "$XDG_RUNTIME_DIR"
fi

# Plugin install path mirrors what the kasane binary uses by default.
mkdir -p .local/share/kasane/plugins
mkdir -p .config/kasane

# Default session names; tests can override before test_tmux_kasane_start.
test_kak_session=${test_kak_session:-session}
test_tmux_session=${test_tmux_session:-kasane-test-$$}

# tmux config — low escape-time so :commands work without lag.
cat > .tmux.conf << 'EOF'
set -sg escape-time 25
EOF

# Ensure a default kakrc exists; tests append/override.
mkdir -p .config/kak
cat > .config/kak/kakrc << 'EOF'
# Test default config.
EOF

# Ensure a default kasane.kdl exists with no plugins enabled.
cat > .config/kasane/kasane.kdl << 'EOF'
plugins {
    enabled
}
EOF

test_tmux() {
    if [ "$PWD" != "$HOME" ]; then
        echo "test-harness: test_tmux must be called from \$HOME" >&2
        return 1
    fi
    tmux -S .tmux-socket -f .tmux.conf "$@"
}

test_capture() {
    test_tmux capture-pane -p
}

test_sleep() {
    if [ -n "${CI:-}" ]; then
        sleep 10
    else
        sleep 1
    fi
}

test_sleep_until() {
    i=0
    while [ $i -lt 100 ] && ! eval "$1" >/dev/null 2>&1; do
        sleep 1
        i=$((i + 1))
    done
    if [ $i -eq 100 ]; then
        echo "test-harness: timeout waiting for: $1" >&2
        return 1
    fi
    # Re-run the predicate without /dev/null so a non-quiet predicate
    # surfaces its output to the caller. Guard the exit code: under
    # `set -e`, a momentary failure here (the predicate matched once in
    # the loop but the underlying state has since changed) would kill
    # the calling script.
    eval "$1" || true
}

test_tmux_kasane_start() {
    test_tmux new-session -d -s "$test_tmux_session" -x 200 -y 50 /bin/sh
    test_tmux resize-window -x 200 -y 50 ||: # Workaround for macOS.
    # Spawn kasane with the hermetic env. Pass init commands via -e.
    test_tmux send-keys "PATH=$(dirname "$KAK_BIN"):$(dirname "$KASANE_BIN"):\$PATH $KASANE_BIN -s $test_kak_session -e '$*'" Enter
    test_sleep_until "test_tmux capture-pane -p | grep -q -v '^[[:space:]]*\$'"
}

test_kak_send() {
    printf '%s\n' "$1" | "$KAK_BIN" -p "$test_kak_session"
}

# Drive a `:`-prompt command through the focused kak client by typing
# into the tmux pane. Use this when the command's effect needs to be
# visible — echo to status bar, buffer switches, prompts. Commands
# delivered via test_kak_send go to the daemon, not a client, so their
# echo output has no surface to render to.
test_kak_type() {
    test_tmux send-keys ":$1" Enter
}

test_set_ui_option() {
    test_kak_send "set-option -add window ui_options \"$1=$2\""
}

test_install_plugin() {
    "$KASANE_BIN" plugin install "$1" >/dev/null
}

test_cleanup() {
    "$KAK_BIN" -p "$test_kak_session" </dev/null >/dev/null 2>&1 << EOF || true
kill!
EOF
    test_sleep_until "! $KAK_BIN -c $test_kak_session -ui dummy -e quit >/dev/null 2>&1" 2>/dev/null || true
    test_tmux kill-server >/dev/null 2>&1 || true
    rm -rf "$HOME"
}
trap test_cleanup EXIT
