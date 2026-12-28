#!/bin/sh
# Build on the matching Alpine host with the pinned Rust musl toolchain.
set -eu
export LC_ALL=C
lib=$(rustc --print target-libdir)
case "$lib" in
    */aarch64-unknown-linux-musl/lib|*/x86_64-unknown-linux-musl/lib) ;;
    *) echo "build-linux: use the native aarch64 or x86_64 musl toolchain" >&2; exit 1 ;;
esac
sys=$lib/self-contained
out=${CARGO_TARGET_DIR:-target}/release
mkdir -p "$out"
out=$(cd "$out" && pwd)
map=$out/xtty.map

# The pinned arm64 musl target requests crt1.o even with relocation-model=pic.
# Let GCC select the PIE startup objects from Rust's own musl directory.
cargo rustc --locked --release -p xtty --bin xtty -- \
    -Crelocation-model=pic -Clink-self-contained=no \
    -Clink-arg="-B$sys/" -Clink-arg=-static-pie -Clink-arg="-Wl,-Map=$map"

for object in rcrt1.o crti.o crtbeginS.o libc.a libunwind.a crtendS.o crtn.o; do
    if ! awk -v file="$sys/$object" '$0 == "LOAD " file { found=1 } END { exit !found }' "$map"; then
        echo "build-linux: expected $sys/$object in $map" >&2
        exit 1
    fi
done
sh scripts/check-pie.sh "$out/xtty"
