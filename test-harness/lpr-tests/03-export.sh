#!/bin/sh
# REQUIRES: command -v git
# REQUIRES: command -v tmux
# REQUIRES: command -v socat
# REQUIRES: command -v jq

. "$KASANE_TEST_HARNESS/lib.sh"

# Hermetic fixture.
git init -q -b main
git config user.email t@t.com
git config user.name T
git commit --allow-empty -q -m initial
echo alpha > a.txt
git add a.txt
git commit -q -m "add a on main"
git checkout -q -b feature
printf 'one\ntwo\nthree\n' > a.txt
git add a.txt
git commit -q -m "modify a on feature"

cat >> .config/kak/kakrc << 'EOF'
source "/tank/projects/kasane/plugins/local-pr-review/kakrc/local-pr-review.kak"
set-option global lpr_auto_sidebar false
EOF

test_tmux_kasane_start 'edit a.txt'
test_sleep

# Start a review and add one comment so the export has something to show.
test_kak_type 'lpr-start main feature'
test_sleep_until "test_capture | grep -q 'review started'"
test_kak_type 'execute-keys "2g"'
test_sleep
test_kak_type 'lpr-comment'
test_sleep_until "test_capture | grep -q 'lpr-comment-NEW'"
test_tmux send-keys 'i' 'extract helper' Escape
test_sleep
test_tmux send-keys Enter
test_sleep_until "test_capture | grep -q 'thread saved'"

# --- export to markdown -------------------------------------------------
test_kak_type 'lpr-export-md'
test_sleep_until "test_capture | grep -q 'extract helper'"
# Buffer name should be *lpr-export:md* and contain the comment body.
test_capture | grep -oE 'extract helper'
# CHECK: extract helper

# Pull the buffer name from the pane's status line.
test_capture | grep -oE 'lpr-export:md' | head -1
# CHECK: lpr-export:md

# --- export to JSON -----------------------------------------------------
test_kak_type 'lpr-export-json'
test_sleep_until "test_capture | grep -q 'lpr-export:json'"
# JSON payload should mention the source/target branch + thread body.
test_capture | grep -oE '"sourceBranch": *"feature"' | head -1
# CHECK: "sourceBranch": "feature"
