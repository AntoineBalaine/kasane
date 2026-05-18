#!/bin/sh
# REQUIRES: command -v tmux

. "$KASANE_TEST_HARNESS/lib.sh"

# Hermetic HOME exists.
[ -d "$HOME" ] || { echo "no HOME"; exit 1; }
[ -d "$HOME/.config/kak" ] || { echo "no kakrc dir"; exit 1; }
[ -f "$HOME/.tmux.conf" ] || { echo "no tmux conf"; exit 1; }

echo "fixture-setup ok"
# CHECK: fixture-setup ok
