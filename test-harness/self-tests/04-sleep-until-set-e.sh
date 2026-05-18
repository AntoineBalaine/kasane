#!/bin/sh
# Regression: test_sleep_until's trailing `eval "$1"` must not leak a
# non-zero exit status to the caller under `set -e`. A predicate that
# matched at least once during the polling loop can transition back to
# false (or merely have a non-quiet exit) before the trailing re-run;
# without the guard, the function returns 1 and the calling script
# dies. Prior to the fix this killed every test built on top of
# test_tmux_kasane_start, which calls test_sleep_until internally.

. "$KASANE_TEST_HARNESS/lib.sh"
set -e

counter=$HOME/counter
echo 0 > "$counter"

# Predicate: returns 0 on the first call (matches), 1 thereafter.
# Mimics a transiently-true condition.
flaky() {
    n=$(cat "$counter")
    echo $((n + 1)) > "$counter"
    [ "$n" = 0 ]
}

test_sleep_until flaky

# If the trailing eval's non-zero exit had leaked, set -e would have
# killed us before this echo. Reaching here proves the guard works.
echo set-e-survived
# CHECK: set-e-survived
