#!/bin/sh
# REQUIRES: command -v git
# REQUIRES: command -v tmux
# REQUIRES: command -v socat
# REQUIRES: command -v jq

# End-to-end regression catcher for the full PR-review UX. Asserts on
# rendered pane content rather than option strings — the four prior
# tmux tests would have stayed green through this session's worst
# bugs (base64 strmap drop, missing publisher) because they check
# status-bar text or ui_option values, not whether anything actually
# paints. This test fails when nothing renders.

# Capture the real user's $HOME before the harness rewrites it — we
# borrow the globally-installed plugin store rather than installing
# inside the hermetic tempdir (which would add ~30s of cargo build).
REAL_HOME=$HOME

. "$KASANE_TEST_HARNESS/lib.sh"

# Wire the hermetic env to share the global plugin store + lock so
# kasane sees lpr_diff / lpr_render / git_diff / etc. as installed.
# The default kasane.kdl from lib.sh has an empty `enabled` list —
# overwrite with the rendering plugins we need for this test.
rm -rf .local/share/kasane/plugins
ln -sf "$REAL_HOME/.local/share/kasane/plugins" .local/share/kasane/plugins
cp "$REAL_HOME/.config/kasane/plugins.lock" .config/kasane/plugins.lock
cat > .config/kasane/kasane.kdl << 'KDL'
widgets {
    line-numbers kind="gutter" side="left" text="{line_number:>4} " face="rgb:888888"
}
plugins {
    enabled "lpr_diff" "lpr_render"
}
KDL

# Fixture: two branches diverging.
git init -q -b main
git config user.email t@t.com
git config user.name T
printf 'fn main() {\n    println!("v1");\n}\n' > main.rs
git add main.rs
git commit -q -m "initial main"
git checkout -q -b feature
printf 'fn main() {\n    let n = 42;\n    let s = "hello";\n    println!("v2: {n} {s}");\n}\n' > main.rs
echo "TODO" > NOTES.md
git add main.rs NOTES.md
git commit -q -m "feature changes"

cat >> .config/kak/kakrc << 'EOF'
source "/tank/projects/kasane/plugins/local-pr-review/kakrc/local-pr-review.kak"
EOF

test_tmux_kasane_start 'edit main.rs'
test_sleep

test_kak_type 'lpr-start main feature'
# Sidebar auto-opens. Wait until tmux reports 2 panes.
test_sleep_until "test_tmux list-panes | wc -l | tr -d ' ' | grep -q '^2$'"

# --- pane shape ---------------------------------------------------------
# Pane %1 is the sidebar (40 cols, left). %0 is the main (right).
test_tmux list-panes -F '#{pane_id} #{pane_width}' | sort
# CHECK: %0 {{[0-9]+}}
# CHECK: %1 40

# --- left pane: file list ----------------------------------------------
test_sleep_until "test_tmux capture-pane -t %1 -p | grep -q '\\[ \\]'"
test_tmux capture-pane -t %1 -p | grep -oE '\[ \] [a-zA-Z._]+' | sort -u
# CHECK: [ ] NOTES.md
# CHECK: [ ] main.rs

# --- right pane: diff overlay paints +/~ glyphs ------------------------
# Anchor the check to "v1" — that string lives only on the base branch
# (the working tree has "v2"). It can only appear in the pane if
# lpr_diff's display() emitted the inline removed-line virtual row.
# No-render fails the check; this exact bug bit us twice this session.
test_sleep_until "test_tmux capture-pane -t %0 -p | grep -q v1"
test_tmux capture-pane -t %0 -p | grep -q v1 && echo lpr-diff-rendered
# CHECK: lpr-diff-rendered

# --- drop a comment on a modified line, expect 💬 ---------------------
# Sidebar auto-grabbed focus on its split — re-focus main.
test_tmux select-pane -t %0
test_sleep
test_kak_type 'execute-keys "2g"'
test_sleep
test_kak_type 'lpr-comment'
test_sleep_until "test_tmux capture-pane -t %0 -p | grep -q 'lpr-comment-NEW'"
test_tmux send-keys 'i' 'review me' Escape
test_sleep
test_tmux send-keys Enter
test_sleep_until "test_tmux capture-pane -t %0 -p | grep -q 'thread saved'"
test_sleep

# After save, the right pane should show the 💬 glyph (lpr_render)
# somewhere. Don't pin to a specific column — glyph composition with
# the diff renderer shifts the gutter layout.
test_sleep_until "test_tmux capture-pane -t %0 -p | grep -q '💬'"
test_tmux capture-pane -t %0 -p | grep -o '💬' | head -1
# CHECK: 💬
