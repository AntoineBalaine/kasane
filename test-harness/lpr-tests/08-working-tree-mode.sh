#!/bin/sh
# REQUIRES: command -v git
# REQUIRES: command -v tmux
# REQUIRES: command -v socat
# REQUIRES: command -v jq

# Working-tree mode: :lpr-start <base> (no compare arg) compares the
# working tree against base. Diffs update live on :write via the
# BufWritePost hook.

. "$KASANE_TEST_HARNESS/lib.sh"

# Fixture: stay on main, but dirty the working tree.
git init -q -b main
git config user.email t@t.com
git config user.name T
printf 'one\ntwo\nthree\n' > a.txt
git add a.txt
git commit -q -m "initial"
# Uncommitted change.
printf 'one\nTWO\nthree\n' > a.txt

cat >> .config/kak/kakrc << 'EOF'
source "/tank/projects/kasane/plugins/local-pr-review/kakrc/local-pr-review.kak"
set-option global lpr_auto_sidebar false
EOF

probe=$HOME/ui-probe

test_tmux_kasane_start 'edit a.txt'
test_sleep

# Single-arg :lpr-start → working-tree mode.
test_kak_type 'lpr-start main'
test_sleep_until "test_capture | grep -q 'review started'"

# Status line should say "main..working-tree".
test_capture | grep -oE 'main\.\.working-tree' | head -1
# CHECK: main..working-tree

# Publisher should have set kasane_lpr_diff_hunks with the working-tree
# diff for a.txt. Round-trip via base64 decode and look for the
# uncommitted "TWO" (replaces "two" from main).
test_sleep_until "test_capture | grep -q 'review started'"
test_kak_type "nop %sh{ printf '%s' \"\$kak_opt_ui_options\" > $probe }"
test_sleep_until "[ -s $probe ]"
encoded=$(grep -oE 'kasane_lpr_diff_hunks=[A-Za-z0-9_-]+' "$probe" \
    | head -1 \
    | sed 's/^kasane_lpr_diff_hunks=//')
printf '%s' "$encoded" \
    | tr '_-' '/+' \
    | base64 -d 2>/dev/null \
    | jq -c '."a.txt"[0] | {added, removed}' 2>/dev/null
# CHECK: {"added":["TWO"],"removed":["two"]}

# Now edit the file inside kak: append a line, save. Working-tree diff
# should pick up the new line on BufWritePost.
test_kak_type 'execute-keys "ge" "oFROM_KAK" <esc>'
test_sleep
test_kak_type 'write'
test_sleep
test_kak_type "nop %sh{ printf '%s' \"\$kak_opt_ui_options\" > $probe }"
test_sleep_until "[ -s $probe ]"
encoded=$(grep -oE 'kasane_lpr_diff_hunks=[A-Za-z0-9_-]+' "$probe" \
    | head -1 \
    | sed 's/^kasane_lpr_diff_hunks=//')
printf '%s' "$encoded" \
    | tr '_-' '/+' \
    | base64 -d 2>/dev/null \
    | jq -c '."a.txt" | map(.added) | flatten' 2>/dev/null
# CHECK: {{.*FROM_KAK.*}}
