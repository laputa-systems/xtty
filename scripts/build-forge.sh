#!/bin/sh
# Cross-build with a qualified Forge runtime profile in a new output directory.
set -eu
export LC_ALL=C
if [ -z "${FORGE:-}" ]; then
    FORGE=${FORGE_ROOT:?set FORGE_ROOT to the locked Buildlib Forge installation}
    export FORGE_CRABC_PROFILE="${FORGE_CRABC_PROFILE:-crabc-unwind}"
    TARGET=$(rustc --print host-tuple)
    export TARGET
    PLUGIN=$FORGE/lib/librustc_codegen_forge.so
    FORGE_SYSROOT=$FORGE/runtime/$FORGE_CRABC_PROFILE
    (cd "$FORGE" && sha256sum -c runtime/SHA256SUMS)
    (cd "$FORGE_SYSROOT" && sha256sum -c SHA256SUMS)
fi
case ${TARGET:-} in
    aarch64-unknown-linux-musl|x86_64-unknown-linux-musl) arch=${TARGET%%-*} ;;
    *) echo "expected a Linux musl TARGET" >&2; exit 1 ;;
esac
forge=$(cd "${FORGE:?expected the Forge checkout}" && pwd)
FORGE_OUT=$(cd "${FORGE_SYSROOT:?expected a Forge Crabc product}" && pwd)
export FORGE_OUT
case ${FORGE_CRABC_PROFILE:-crabc-abort} in
    crabc-abort) panic=immediate-abort; diagnostic=0 ;;
    crabc-unwind) panic=unwind; diagnostic=1 ;;
    *) echo "unknown Crabc profile" >&2; exit 2 ;;
esac
export CRABC_LIB="$FORGE_OUT/crabc" FORGE_DEPS="$FORGE_OUT/lib/rustlib/$TARGET/lib"
test -d "$FORGE_DEPS" && test -s "$CRABC_LIB/libc.a" || exit 1
test -s "${PLUGIN:?expected the matching Forge backend}"
RUSTC=$(rustup which rustc)
export RUSTC PATH="${RUSTC%/*}:$PATH"
host=$(rustc --print host-tuple)
sysroot=$(rustc --print sysroot)
export FORGE_TOOLS="$sysroot/lib/rustlib/$host/bin"
ENGINE_TARGET="$arch-linux-musl" sh scripts/engine.sh
revision=$(cat engine.lock)
export XTTY_ENGINE_DIR="$PWD/.work/engine/$revision-$arch-linux-musl"

mkdir -p "$(dirname "${1:?expected a fresh output directory}")"
mkdir "$1"
dest=$(cd "$1" && pwd)
export CARGO_TARGET_DIR="$dest/target"
out=$CARGO_TARGET_DIR/$TARGET/release
export FORGE_CARGO_BUILD="$out/build"
unset RUSTFLAGS __FORGE_LLVM_CODEGEN __FORGE_LTO_CACHE_ID FORGE_CGU_CACHE FORGE_STORE
export CARGO_INCREMENTAL=0 RUSTC_WRAPPER='' RUSTC_WORKSPACE_WRAPPER='' FORGE_NO_LLVM_FALLBACK=1
export FORGE_TIME=1 __FORGE_TIME_LOG="$dest/codegen.log"
: >"$dest/codegen.log"
set -- "--sysroot=$FORGE_OUT" "-Zcodegen-backend=$PLUGIN" -Zunstable-options "-Cpanic=$panic" \
    -Clink-self-contained=no -Crelocation-model=pic -Clinker-flavor=ld.lld "-Clinker=$forge/scripts/linux/crabc-abort-link.sh"
flags=$(IFS=$(printf '\037'); printf '%s' "$*")
export CARGO_ENCODED_RUSTFLAGS="$flags"
cargo build -vv --target "$TARGET" --locked --release -p xtty --bin xtty >"$dest/build.log" 2>&1 || {
    status=$?
    tail -n 16 "$dest/build.log" >&2
    exit "$status"
}
for unit in xtty xtty_engine wayland_client_core kbvm; do
    if ! awk -v unit="$unit" '$1 == "[forge]" && $2 == "cgu" && index($3, unit ".") == 1 && $6 > 0 && $8 == "backend" { found=1 } END { exit !found }' "$dest/codegen.log"; then
        echo "missing Forge object generation for $unit" >&2
        exit 1
    fi
done
set -- "$out"/build/xtty/*/out/xtty.map
test "$#" -eq 1
cmp "$out/xtty" "${1%.map}"
cp "$1" "$dest/xtty.map"
cp "${1%.map}.trace" "$dest/xtty.trace"
cp "$out/xtty" "$dest/xtty"
cd "$dest"
"$FORGE_TOOLS/llvm-readobj" --elf-output-style=GNU --file-headers --program-headers \
    --dynamic-table --relocations --dyn-symbols --symbols xtty >xtty.elf
awk -v profile="${FORGE_CRABC_PROFILE:-crabc-abort}" -v target="$TARGET" -f "$forge/scripts/linux/crabc-abort-elf.awk" xtty.elf
printf '%s\n' "$out" "$CRABC_LIB" "$FORGE_DEPS" >xtty.roots
awk -v diagnostic="$diagnostic" -v owned=1 -v trace=xtty.trace -v arch="$arch" -v out="$out" -v sys="$CRABC_LIB" -v lib="$FORGE_DEPS" \
    -f "$OLDPWD/scripts/crabc-closure.awk" - xtty.trace xtty.map <xtty.elf >xtty.inputs
sha256sum xtty xtty.map xtty.trace xtty.inputs xtty.roots >xtty.sha256
