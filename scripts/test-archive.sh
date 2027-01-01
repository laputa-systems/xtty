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
mkdir -p "$lib" "$fixture/scripts" "$lib/../share"
cp scripts/engine.sh "$fixture/scripts/"
cp profile.sha256 "$fixture/"
cp profile.sha256 "$lib/../share/"
printf 'fixture\n' > "$fixture/engine.lock"
unset ENGINE_TARGET
archive=$lib/libghostty-engine.a
touch "$fixture/ghostty_zcu.o" "$fixture/compiler_rt.o" "$fixture/ext.o"
zig ar rc "$archive" "$fixture/ghostty_zcu.o" "$fixture/compiler_rt.o"
host_os=$(uname -s)
if [ "$host_os" = Linux ]; then
    if GHOSTTY_REPO="$PWD/$fixture/missing" sh "$fixture/scripts/engine.sh" >"$fixture/log" 2>&1; then
        echo "native Linux reused an engine built without a baseline CPU" >&2
        exit 1
    fi
    arch=$(uname -m)
    lib=$fixture/.work/engine/fixture-native-linux-$arch-baseline/lib
    mkdir -p "$lib" "$lib/../share"
    cp profile.sha256 "$lib/../share/"
    archive=$lib/libghostty-engine.a
    zig ar rc "$archive" "$fixture/ghostty_zcu.o" "$fixture/compiler_rt.o"
fi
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
zig ar r "$archive" "$fixture/compiler_rt.o"

# A stale manifest must force revalidation before a cache hit. Keep the
# rebuild offline and make a successful fetch impossible.
printf 'stale\n' >"$lib/../share/profile.sha256"
if GHOSTTY_REPO="$PWD/$fixture/missing" sh "$fixture/scripts/engine.sh" >"$fixture/log" 2>&1; then
    echo "archive with stale profile was reused" >&2
    exit 1
fi
test -d "$fixture/.work/ghostty/.git"
