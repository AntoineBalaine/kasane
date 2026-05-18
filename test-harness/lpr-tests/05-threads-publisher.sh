#!/bin/sh
# REQUIRES: command -v git
# REQUIRES: command -v tmux
# REQUIRES: command -v socat
# REQUIRES: command -v jq

# Threads publisher round-trip: after :lpr-start + creating a thread,
# kasane_lpr_threads should contain a URL-safe-base64-encoded JSON
# payload that decodes to the renderer-shaped {threads_by_file: ...}
# dict. Asserts the bridge between daemon state and lpr_render's
# input; the rendering side (gutter glyph + inline body preview) is
# covered by the renderer's insta tests + manual smoke.

. "$KASANE_TEST_HARNESS/lib.sh"

git init -q -b main
git config user.email t@t.com
git config user.name T
printf 'one\ntwo\nthree\n' > a.txt
git add a.txt
git commit -q -m "initial a"
git checkout -q -b feature
printf 'one\nTWO\nthree\nfour\n' > a.txt
git add a.txt
git commit -q -m "feature changes"

cat >> .config/kak/kakrc << 'EOF'
source "/tank/projects/kasane/plugins/local-pr-review/kakrc/local-pr-review.kak"
set-option global lpr_auto_sidebar false
EOF

probe=$HOME/ui-probe

test_tmux_kasane_start 'edit a.txt'
test_sleep

test_kak_type 'lpr-start main feature'
test_sleep_until "test_capture | grep -q 'review started'"
test_sleep

# Create a thread on line 2 (the modified line).
test_kak_type 'execute-keys "2g"'
test_sleep
test_kak_type 'lpr-comment'
test_sleep_until "test_capture | grep -q 'lpr-comment-NEW'"
test_tmux send-keys 'i' 'check this' Escape
test_sleep
test_tmux send-keys Enter
test_sleep_until "test_capture | grep -q 'thread saved'"
test_sleep

# Probe the ui_options strmap. The publisher should have set
# kasane_lpr_threads (URL-safe-base64-encoded).
test_kak_type "nop %sh{ printf '%s' \"\$kak_opt_ui_options\" > $probe }"
test_sleep_until "[ -s $probe ]"

# Extract the encoded value, round-trip through base64 -d, assert
# the decoded JSON has the expected file → thread shape.
encoded=$(grep -oE 'kasane_lpr_threads=[A-Za-z0-9_-]+' "$probe" \
    | head -1 \
    | sed 's/^kasane_lpr_threads=//')
printf '%s' "$encoded" \
    | tr '_-' '/+' \
    | base64 -d 2>/dev/null \
    | jq -c '.threads_by_file | keys' 2>/dev/null
# CHECK: ["a.txt"]

# Inspect the thread entry's shape — renderer expects start_line,
# end_line, side, state, body_preview, comment_count.
printf '%s' "$encoded" \
    | tr '_-' '/+' \
    | base64 -d 2>/dev/null \
    | jq -c '.threads_by_file."a.txt"[0] | {start_line, end_line, side, state, body_preview, comment_count}' 2>/dev/null
# CHECK: {"start_line":2,"end_line":2,"side":"new","state":"unresolved","body_preview":"check this","comment_count":1}

# Now resolve the thread and verify the publisher re-fires with the
# new state.
thread_prefix=$(printf '%s' "$encoded" \
    | tr '_-' '/+' \
    | base64 -d 2>/dev/null \
    | jq -r '.threads_by_file."a.txt"[0] | "ignored"' 2>/dev/null)
# The prefix lookup needs the actual id from disk.
prefix=$(jq -r '.threads[0].id | .[0:8]' .kasane/local-reviews/feature_main/comments.json)
test_kak_type "lpr-resolve $prefix"
test_sleep_until "test_capture | grep -q 'resolved=true'"
test_sleep

# Re-probe — the publisher should have updated kasane_lpr_threads.
test_kak_type "nop %sh{ printf '%s' \"\$kak_opt_ui_options\" > $probe }"
test_sleep
encoded=$(grep -oE 'kasane_lpr_threads=[A-Za-z0-9_-]+' "$probe" \
    | head -1 \
    | sed 's/^kasane_lpr_threads=//')
printf '%s' "$encoded" \
    | tr '_-' '/+' \
    | base64 -d 2>/dev/null \
    | jq -r '.threads_by_file."a.txt"[0].state' 2>/dev/null
# CHECK: resolved
