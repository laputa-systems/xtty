#!/bin/sh
set -eu
export LC_ALL=C
lib=$(rustc --print target-libdir)
case "$lib" in
    */aarch64-unknown-linux-musl/lib) arch=aarch64; hash=aef7b689f518e24c73b246cdae021e434a1f53cd00d7ac73241c1f2bab0b5ed1 ;;
    */x86_64-unknown-linux-musl/lib) arch=x86_64; hash=2e611be906e0bf2ad5ba00bbcbd7ed9b4cfbbb381ad96c374dcdb9af2a6bd888 ;;
    *) echo "build-crabc: use native aarch64 or x86_64 Alpine" >&2; exit 1 ;;
esac
release='release-d783a6435c41f0878d7556039c93f2fdb12867ba'
name=crabc-static-$arch-unknown-linux-musl
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-target}/crabc"
mkdir -p "$CARGO_TARGET_DIR/release"
out=$(cd "$CARGO_TARGET_DIR/release" && pwd)
archive=${CRABC_ARCHIVE:-$out/$name.tar.xz}
if [ -z "${CRABC_ARCHIVE:-}" ] && [ ! -f "$archive" ]; then
    partial=$(mktemp "$archive.partial.XXXXXXXX")
    trap 'rm -f "$partial"' EXIT
    interrupt() {
        trap - EXIT INT TERM HUP
        rm -f "$partial"
        kill -s "$1" "$$"
    }
    trap 'interrupt INT' INT
    trap 'interrupt TERM' TERM
    trap 'interrupt HUP' HUP
    timeout 120 wget -O "$partial" "https://github.com/joshuarli/crabc/releases/download/$release/$name.tar.xz"
    printf '%s  %s\n' "$hash" "$partial" | sha256sum -c -
    mv "$partial" "$archive"
    trap - EXIT INT TERM HUP
fi
printf '%s  %s\n' "$hash" "$archive" | sha256sum -c -
tar -xJf "$archive" -C "$out" "$name/sysroot/usr/lib"
sys=$out/$name/sysroot/usr/lib
# The published no_std archive exports its private panic handler alongside std's.
symbols=$(nm -g --defined-only "$sys/libc.a")
panic=$(printf '%s\n' "$symbols" | awk '/___rustc17rust_begin_unwind$/ {symbol=$3; n++} END {if (n == 1) print symbol}')
case "$panic" in
    _RN*___rustc17rust_begin_unwind) ;;
    *) echo "build-crabc: expected the Crabc panic handler" >&2; exit 1 ;;
esac
objcopy --localize-symbol="$panic" "$sys/libc.a"
cp "$lib/self-contained/libunwind.a" "$sys/"
map=$out/xtty.map
# Crabc's static PIE startup requires PT_PHDR, omitted by GNU ld here.
cargo rustc --locked --release -p xtty --bin xtty -- \
    -Cmetadata="$hash" -Crelocation-model=pic -Clink-self-contained=no -Lnative="$sys" \
    -Clink-arg="-B$lib/../bin/gcc-ld/" -Clink-arg=-fuse-ld=lld \
    -Clink-arg=-nostartfiles -Clink-arg=-static-pie \
    -Clink-arg="$sys/rcrt1.o" -Clink-arg="$sys/crti.o" -Clink-arg="$sys/crtn.o" \
    -Clink-arg="-Wl,-Map=$map"

if ! awk -v dir="$sys/" '
    $5 ~ /\/([^\/]*crt[^\/]*\.o:|lib(c|unwind)\.a\()/ {
        file = $5
        sub(/[:(].*/, "", file)
        if (index(file, dir) != 1) bad=1
        seen[substr(file, length(dir)+1)] = 1
    }
    END { exit bad || !seen["rcrt1.o"] || !seen["crti.o"] || !seen["crtn.o"] ||
        !seen["libc.a"] || !seen["libunwind.a"] }
' "$map"; then
    echo "build-crabc: unexpected or missing runtime inputs in $map" >&2
    exit 1
fi
sh scripts/check-pie.sh "$out/xtty"
