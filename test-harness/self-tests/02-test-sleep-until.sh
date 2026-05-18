#!/bin/sh

. "$KASANE_TEST_HARNESS/lib.sh"

# Should return immediately when predicate is true.
start=$(date +%s)
test_sleep_until "true"
end=$(date +%s)
elapsed=$((end - start))

if [ $elapsed -gt 2 ]; then
    echo "test_sleep_until took too long: ${elapsed}s"
    exit 1
fi
echo "sleep_until-immediate ok"
# CHECK: sleep_until-immediate ok
