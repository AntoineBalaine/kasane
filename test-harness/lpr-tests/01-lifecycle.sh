#!/bin/sh
# REQUIRES: command -v git
# REQUIRES: command -v tmux
# REQUIRES: command -v socat
# REQUIRES: command -v jq

. "$KASANE_TEST_HARNESS/lib.sh"

# Hermetic git fixture: two branches diverging by one commit each.
git init -q -b main
git config user.email t@t.com
git config user.name T
git commit --allow-empty -q -m initial
echo alpha > a.txt
git add a.txt
git commit -q -m "add a on main"
git checkout -q -b feature
echo beta >> a.txt
echo gamma > b.txt
git add a.txt b.txt
git commit -q -m "modify a, add b on feature"

# Load the local-pr-review kakrc on top of the default kakrc.
cat >> .config/kak/kakrc << 'EOF'
source "/tank/projects/kasane/plugins/local-pr-review/kakrc/local-pr-review.kak"
set-option global lpr_auto_sidebar false
EOF

test_tmux_kasane_start 'edit a.txt'
test_sleep

# Drive commands by typing them into the focused client so echo
# messages and scratch-buffer switches show up in capture-pane. Using
# `kak -p` from the outside would run commands in daemon scope where
# `echo -markup` has no visible client to render to.

# --- lpr-start ----------------------------------------------------------
test_kak_type 'lpr-start main feature'
test_sleep_until "test_capture | grep -q 'review started'"
test_capture | grep -o 'lpr: review started ([^)]*)'
# CHECK: lpr: review started (main..feature, id={{.*}})

# Daemon-side: registry persisted to disk.
test_sleep_until "[ -f .kasane/local-reviews/registry.json ]"
jq -r '.reviews[0] | "registry-row: \(.sourceBranch)..\(.targetBranch)"' \
    .kasane/local-reviews/registry.json
# CHECK: registry-row: feature..main

# --- lpr-list -----------------------------------------------------------
# The list buffer ends each row with "[active]" for the active session.
# That string never appears in the status bar, so it's a robust signal
# that the buffer rendered.
test_kak_type 'lpr-list'
test_sleep_until "test_capture | grep -q '\[active\]'"
test_capture | grep -o '[a-f0-9]\{8\}  feature\.\.main  [^ ]*  \[active\]'
# CHECK: {{[a-f0-9]+}}  feature..main  {{.*}}  [active]

# Switch back to a.txt for the next checks.
test_kak_type 'buffer a.txt'
test_sleep

# --- lpr-files ----------------------------------------------------------
test_kak_type 'lpr-files'
test_sleep_until "test_capture | grep -q 'b.txt'"
test_capture | grep -oE '^\[ \] [ab]\.txt  \([^)]*\)' | sort
# CHECK: [ ] a.txt  (modified)
# CHECK: [ ] b.txt  (added)

# --- lpr-status ---------------------------------------------------------
test_kak_type 'buffer a.txt'
test_sleep
test_kak_type 'lpr-status'
test_sleep_until "test_capture | grep -q 'reviewed='"
test_capture | grep -oE 'lpr: [a-f0-9]+  [^ ]+\.\.[^ ]+  reviewed=[0-9]+'
# CHECK: lpr: {{[a-f0-9]+}}  feature..main  reviewed=0
