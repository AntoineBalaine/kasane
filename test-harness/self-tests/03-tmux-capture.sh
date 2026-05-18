#!/bin/sh
# REQUIRES: command -v tmux

. "$KASANE_TEST_HARNESS/lib.sh"

test_tmux new-session -d -s "$test_tmux_session" -x 80 -y 24 \
    'echo hello-from-pane; sleep 30'
test_sleep_until "test_capture | grep -q hello-from-pane"
test_capture | head -3
# CHECK: hello-from-pane
