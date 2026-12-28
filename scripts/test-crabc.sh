#!/bin/sh
set -eu
if [ "${1:-}" = child ]; then
    test -t 0 && test -t 1 && test -t 2 || exit 1
    trap 'echo received >"$2"' USR1
    kill -USR1 "-$$"
    printf '\033[34mCrabc PTY\033[0m\r\n'
    exit 0
fi

target=$(cd "${CARGO_TARGET_DIR:-target}" && pwd)
work=$(mktemp -d "$target/crabc-test.XXXXXXXX")
trap 'rm -rf "$work"' EXIT
interrupt() {
    trap - EXIT INT TERM HUP
    rm -rf "$work"
    kill -s "$1" "$$"
}
trap 'interrupt INT' INT
trap 'interrupt TERM' TERM
trap 'interrupt HUP' HUP

for build in release crabc/release; do
    timeout -k 2 30 "$target/$build/xtty" --headless "$work/frame.ppm" /bin/sh "$PWD/scripts/test-crabc.sh" child "$work/signal"
    test -s "$work/signal"
    rm "$work/signal"
    test -s "$work/frame.ppm"
    if [ "$build" = release ]; then
        mv "$work/frame.ppm" "$work/reference.ppm"
    else
        cmp "$work/reference.ppm" "$work/frame.ppm"
    fi
done

# Cargo would rebuild the executable with the default libc for integration tests.
export CARGO_BIN_EXE_xtty="$target/crabc/release/xtty"
for suite in headless sway; do
    rustc --edition=2024 --test "crates/xtty/tests/$suite.rs" -o "$work/$suite"
    timeout -k 5 120 "$work/$suite" --include-ignored
done
