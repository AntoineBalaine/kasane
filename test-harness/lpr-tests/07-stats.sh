#!/bin/sh
# REQUIRES: command -v git
# REQUIRES: command -v tmux
# REQUIRES: command -v socat
# REQUIRES: command -v jq

# :lpr-stats opens a dashboard buffer with per-file +/- counts and an
# actions reference. Asserts on key sections of the rendered output.

. "$KASANE_TEST_HARNESS/lib.sh"

git init -q -b main
git config user.email t@t.com
git config user.name T
printf 'one\ntwo\nthree\n' > a.txt
git add a.txt
git commit -q -m "initial a"
git checkout -q -b feature
printf 'one\nTWO\nthree\nfour\n' > a.txt
echo "TODO" > b.txt
git add a.txt b.txt
git commit -q -m "feature changes"

cat >> .config/kak/kakrc << 'EOF'
source "/tank/projects/kasane/plugins/local-pr-review/kakrc/local-pr-review.kak"
set-option global lpr_auto_sidebar false
EOF

test_tmux_kasane_start 'edit a.txt'
test_sleep
test_kak_type 'lpr-start main feature'
test_sleep_until "test_capture | grep -q 'review started'"
test_sleep

test_kak_type 'lpr-stats'
test_sleep_until "test_capture | grep -q 'Local PR review'"

# --- header line ---
test_capture | grep -oE 'feature ⇡ main' | head -1
# CHECK: feature ⇡ main

# --- totals row (3 files: a.txt modified, b.txt added; +3, -1) ---
test_capture | grep -oE 'Files +2 +Lines +\+[0-9]+ +-[0-9]+' | head -1
# CHECK: Files {{ +}}2{{ +}}Lines{{ +}}+3{{ +}}-1

# --- per-file rows include both paths ---
test_capture | grep -oE '(a\.txt|b\.txt)' | sort -u
# CHECK: a.txt
# CHECK: b.txt

# --- actions section is rendered ---
test_capture | grep -oE 'Add a comment on cursor line[ ]+:lpr-comment'
# CHECK: Add a comment on cursor line{{ +}}:lpr-comment
