#!/bin/sh
# REQUIRES: command -v git
# REQUIRES: command -v tmux
# REQUIRES: command -v socat
# REQUIRES: command -v jq

. "$KASANE_TEST_HARNESS/lib.sh"

# Hermetic git fixture (same shape as 01-lifecycle).
git init -q -b main
git config user.email t@t.com
git config user.name T
git commit --allow-empty -q -m initial
echo alpha > a.txt
git add a.txt
git commit -q -m "add a on main"
git checkout -q -b feature
printf 'one\ntwo\nthree\nfour\nfive\n' > a.txt
echo gamma > b.txt
git add a.txt b.txt
git commit -q -m "modify a, add b on feature"

cat >> .config/kak/kakrc << 'EOF'
source "/tank/projects/kasane/plugins/local-pr-review/kakrc/local-pr-review.kak"
set-option global lpr_auto_sidebar false
EOF

test_tmux_kasane_start 'edit a.txt'
test_sleep

# Start a review.
test_kak_type 'lpr-start main feature'
test_sleep_until "test_capture | grep -q 'review started'"

# --- compose + save a new thread ----------------------------------------
# Position cursor on line 3, open composer, type body, save.
test_kak_type 'execute-keys "3g"'
test_sleep
test_kak_type 'lpr-comment'
test_sleep_until "test_capture | grep -q 'lpr-comment-NEW'"
# Type the comment body, then enter normal mode and submit with <ret>.
test_tmux send-keys 'i' 'look here mate' Escape
test_sleep
test_tmux send-keys Enter
test_sleep_until "test_capture | grep -q 'thread saved'"
test_capture | grep -o 'lpr: thread saved' | head -1
# CHECK: lpr: thread saved

# Daemon-side: comments.json contains the new thread anchored to line 3.
test_sleep_until "[ -f .kasane/local-reviews/feature_main/comments.json ]"
jq -r '.threads[0] | "thread: \(.filePath):\(.startLine) [\(.state)] body=\(.comments[0].body)"' \
    .kasane/local-reviews/feature_main/comments.json
# CHECK: thread: a.txt:3 [unresolved] body=look here mate

# --- resolve via :lpr-resolve <prefix> ----------------------------------
# Compute the 8-char id prefix from disk, then call :lpr-resolve with it.
prefix=$(jq -r '.threads[0].id | .[0:8]' .kasane/local-reviews/feature_main/comments.json)
test_kak_type "lpr-resolve $prefix"
test_sleep_until "test_capture | grep -q 'resolved=true'"
test_capture | grep -o 'lpr: thread .* resolved=true' | head -1
# CHECK: lpr: thread {{[a-f0-9]+}} resolved=true

# Disk reflects the resolved state.
jq -r '"state: \(.threads[0].state)"' .kasane/local-reviews/feature_main/comments.json
# CHECK: state: resolved

# --- jump-next-comment lands on the threaded line -----------------------
# From line 1, jump-next-comment should put the cursor on line 3.
test_kak_type 'execute-keys "1g"'
test_sleep
test_kak_type 'lpr-jump-next-comment'
test_sleep
# Status bar shows cursor as "a.txt 3:..." when on line 3.
test_capture | grep -o 'a\.txt 3:[0-9]\+' | head -1
# CHECK: a.txt 3:{{[0-9]+}}
