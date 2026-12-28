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

out=$target/crabc/release
arch=$(uname -m)
lib=$(rustc --print target-libdir)
sys=$out/crabc-static-$arch-unknown-linux-musl/sysroot/usr/lib
(cd "$out" && sha256sum -c xtty.sha256)
LC_ALL=C readelf -hWrs "$out/xtty" >"$work/elf"
audit() {
    LC_ALL=C awk -v arch="$arch" -v out="$out" -v sys="$sys" -v lib="$lib" \
        -f scripts/crabc-closure.awk - "$out/xtty.map" "$work/extra" <"$work/elf"
}
: >"$work/extra"
audit >"$work/inputs"
cmp "$work/inputs" "$out/xtty.inputs"
for input in "$out/libexample.rlib(helper.o)" "$sys/libgcc.a(helper.o)" /usr/lib/crti.o; do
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
(cd "$out" && sha256sum -c xtty.sha256)
