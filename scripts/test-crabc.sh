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

arch=$(uname -m)
owned=0
trace=/dev/null
diagnostic=0
if [ "${1:-}" = --forge-unwind ]; then diagnostic=1; fi
if [ "${1:-}" = --forge ] || [ "$diagnostic" = 1 ]; then
    owned=1
    out=${2:-$target/forge}
    trace=$out/xtty.trace
    {
        IFS= read -r root
        IFS= read -r sys
        IFS= read -r lib
    } <"$out/xtty.roots"
else
    out=$target/crabc/release
    root=$out
    lib=$(rustc --print target-libdir)
    sys=$out/crabc-static-$arch-unknown-linux-musl/sysroot/usr/lib
fi
(cd "$out" && sha256sum -c xtty.sha256)
sh scripts/check-pie.sh "$out/xtty"
if [ "$diagnostic" = 1 ]; then
    status=0
    RUST_BACKTRACE=1 "$out/xtty" --version >/dev/full 2>"$work/panic" || status=$?
    if [ "$status" != 101 ] || ! grep -q 'failed printing to stdout' "$work/panic" ||
        ! grep -q 'stack backtrace:' "$work/panic"; then
        cat "$work/panic" >&2
        echo "expected panic diagnostics and status 101, got $status" >&2
        exit 1
    fi
fi
LC_ALL=C readelf -hWrs "$out/xtty" >"$work/elf"
audit() {
    LC_ALL=C awk -v diagnostic="$diagnostic" -v trace="$trace" -v owned="$owned" -v arch="$arch" -v out="$root" -v sys="$sys" -v lib="$lib" \
        -f scripts/crabc-closure.awk - "$trace" "$out/xtty.map" "$work/extra" <"$work/elf"
}
: >"$work/extra"
audit >"$work/inputs"
cmp "$work/inputs" "$out/xtty.inputs"
if [ "$owned" = 1 ]; then
    trace=$work/trace
    for input in "$sys/libc.a(mimalloc-v3.5.0-static.o)" \
        "$root/libexample-1a.rlib(other-2b.other.3c-cgu.0.rcgu.asm.o)"; do
        cp "$out/xtty.trace" "$trace"
        printf '%s\n' "$input" >>"$trace"
        if audit >/dev/null; then
            echo "accepted discarded object $input" >&2
            exit 1
        fi
    done
    trace=$out/xtty.trace
fi
for input in "$sys/libcrabc-unwind.a(foreign.o)" "$sys/libunwind.a(unwind.o)" "$root/libexample.rlib(helper.o)" "$root/libexample-1a.rlib(other-2b.other.3c-cgu.0.rcgu.o)" "$sys/libgcc.a(helper.o)" /usr/lib/crti.o; do
    printf '0 0 4 4 %s:(.text)\n' "$input" >"$work/extra"
    if audit >/dev/null; then
        echo "accepted unexpected object $input" >&2
        exit 1
    fi
done
: >"$work/extra"
printf '0 0 R_UNKNOWN\n' >>"$work/elf"
if audit >/dev/null; then
    echo "accepted unexpected relocation" >&2
    exit 1
fi
LC_ALL=C readelf -hWrs "$out/xtty" >"$work/elf"
printf "Symbol table '.dynsym' contains 2 entries:\n1: 0 0 FUNC WEAK DEFAULT UND gettid\n" >>"$work/elf"
if audit >/dev/null; then
    echo "accepted dynamic import" >&2
    exit 1
fi

for build in "$target/release" "$out"; do
    timeout -k 2 30 "$build/xtty" --headless "$work/frame.ppm" /bin/sh "$PWD/scripts/test-crabc.sh" child "$work/signal"
    test -s "$work/signal"
    rm "$work/signal"
    test -s "$work/frame.ppm"
    if [ "$build" = "$target/release" ]; then
        mv "$work/frame.ppm" "$work/reference.ppm"
    else
        cmp "$work/reference.ppm" "$work/frame.ppm"
    fi
done

# Cargo would rebuild the executable with the default libc for integration tests.
export CARGO_BIN_EXE_xtty="$out/xtty"
for suite in headless sway; do
    rustc --edition=2024 --test "crates/xtty/tests/$suite.rs" -o "$work/$suite"
    timeout -k 5 120 "$work/$suite" --include-ignored
done
(cd "$out" && sha256sum -c xtty.sha256)
