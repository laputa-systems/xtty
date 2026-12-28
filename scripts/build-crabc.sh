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
cleanup() {
    trap 'rm -f "$scratch"' EXIT
    trap 'interrupt INT' INT
    trap 'interrupt TERM' TERM
    trap 'interrupt HUP' HUP
}
interrupt() {
    trap - EXIT INT TERM HUP
    rm -f "$scratch"
    kill -s "$1" "$$"
}
if [ -z "${CRABC_ARCHIVE:-}" ] && [ ! -f "$archive" ]; then
    scratch=$(mktemp "$archive.partial.XXXXXXXX")
    cleanup
    timeout 120 wget -O "$scratch" "https://github.com/joshuarli/crabc/releases/download/$release/$name.tar.xz"
    printf '%s  %s\n' "$hash" "$scratch" | sha256sum -c -
    mv "$scratch" "$archive"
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
# A fresh linker argument prevents Cargo from reusing a binary with a stale map.
rm -f "$out/xtty.sha256"
scratch=$(mktemp "$out/xtty.map.XXXXXXXX")
cleanup
# Crabc's static PIE startup requires PT_PHDR, omitted by GNU ld here.
cargo rustc --locked --release -p xtty --bin xtty -- \
    -Cmetadata="$hash" -Crelocation-model=pic -Clink-self-contained=no -Lnative="$sys" \
    -Clink-arg="-B$lib/../bin/gcc-ld/" -Clink-arg=-fuse-ld=lld \
    -Clink-arg=-nostartfiles -Clink-arg=-static-pie \
    -Clink-arg="$sys/rcrt1.o" -Clink-arg="$sys/crti.o" -Clink-arg="$sys/crtn.o" \
    -Clink-arg="-Wl,-Map=$scratch"

sh scripts/check-pie.sh "$out/xtty"
elf=$(readelf -hWrs "$out/xtty")
printf '%s\n' "$elf" | awk -v arch="$arch" -v out="$out" -v sys="$sys" -v lib="$lib" \
    -f scripts/crabc-closure.awk - "$scratch" >"$out/xtty.inputs"
mv "$scratch" "$out/xtty.map"
trap - EXIT INT TERM HUP
(cd "$out" && sha256sum xtty xtty.map xtty.inputs >xtty.sha256)
