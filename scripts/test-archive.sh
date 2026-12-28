#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
mkdir -p .work/tmp
fixture=$(mktemp -d .work/tmp/archive.XXXXXXXX)
trap 'rm -rf "$fixture"' EXIT
interrupt() {
    trap - EXIT INT TERM HUP
    echo 'Archive test interrupted. Re-run make test to retry.' >&2
    rm -rf "$fixture"
    kill -s "$1" "$$"
}
trap 'interrupt INT' INT
trap 'interrupt TERM' TERM
trap 'interrupt HUP' HUP
lib=$fixture/.work/engine/fixture/lib
mkdir -p "$lib" "$fixture/scripts"
cp scripts/engine.sh "$fixture/scripts/"
printf 'fixture\n' > "$fixture/engine.lock"
unset ENGINE_TARGET
archive=$lib/libghostty-engine.a
touch "$fixture/ghostty_zcu.o" "$fixture/compiler_rt.o" "$fixture/ext.o"
zig ar rc "$archive" "$fixture/ghostty_zcu.o" "$fixture/compiler_rt.o"
sh "$fixture/scripts/engine.sh"
zig ar r "$archive" "$fixture/ext.o"
expect_rejection() {
    status=0
    sh "$fixture/scripts/engine.sh" 2>"$fixture/error" || status=$?
    if [ "$status" -ne 1 ]; then
        cat "$fixture/error" >&2
        printf 'Expected archive rejection with status 1, got %s\n' "$status" >&2
        exit 1
    fi
}
expect_rejection
zig ar d "$archive" ext.o compiler_rt.o
expect_rejection
