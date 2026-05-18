#!/bin/sh
# REQUIRES: command -v git
# REQUIRES: command -v tmux
# REQUIRES: command -v socat
# REQUIRES: command -v jq

# Verifies the kakrc publisher feeds kasane_lpr_diff_hunks /
# kasane_lpr_repo_root into ui_options after :lpr-start. The rendering
# side (glyphs/virtual rows) requires the lpr_diff plugin installed +
# enabled in kasane.kdl, which this test doesn't cover — that's a
# manual smoke. This test asserts only the bridge between daemon
# state and the renderer's input.

. "$KASANE_TEST_HARNESS/lib.sh"

# Hermetic git fixture with a modified line + an added line on `feature`.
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
rm -f "$probe"

test_tmux_kasane_start 'edit a.txt'
test_sleep

# Start a review. This sets lpr_repo_root, which fires the publisher
# via the GlobalSetOption hook → kasane_lpr_diff_hunks should populate.
test_kak_type 'lpr-start main feature'
test_sleep_until "test_capture | grep -q 'review started'"
# Give the publisher's hooks a moment to fire.
test_sleep

# Snapshot the ui_options strmap to disk via %sh{} — printing the
# strmap to the status bar gets truncated, but a shell echo to a file
# captures everything.
test_kak_type "nop %sh{ printf '%s\n' \"\$kak_opt_ui_options\" > $probe }"
test_sleep_until "[ -s $probe ]"

# The publisher URL-safe-base64-encodes the JSON before stuffing it
# into ui_options (the strmap is space-delimited AND drops values
# containing '='; raw JSON loses both). The right end-to-end check
# is "decoded payload contains the expected JSON shape", not the
# literal stored string.
encoded=$(grep -oE 'kasane_lpr_diff_hunks=[A-Za-z0-9_-]+' "$probe" \
    | head -1 \
    | sed 's/^kasane_lpr_diff_hunks=//')
# Round-trip through base64 -d after restoring URL-safe substitutions.
# coreutils `base64 -d` is forgiving about missing padding.
printf '%s' "$encoded" \
    | tr '_-' '/+' \
    | base64 -d 2>/dev/null \
    | jq -c '. | keys' 2>/dev/null
# CHECK: ["a.txt"]

# Verify the hunks under "a.txt" carry the expected modified hunk.
printf '%s' "$encoded" \
    | tr '_-' '/+' \
    | base64 -d 2>/dev/null \
    | jq -c '."a.txt"[0] | {new_start, new_count, added, removed}' 2>/dev/null
# CHECK: {"new_start":2,"new_count":1,"added":["TWO"],"removed":["two"]}

grep -oE 'kasane_lpr_repo_root=[^=]*' "$probe" \
    | head -1 \
    | sed 's/[[:space:]]*$//'
# CHECK: kasane_lpr_repo_root={{/.*}}
