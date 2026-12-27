#!/bin/sh
# Builds the engine archive from the Ghostty revision pinned in engine.lock.
# GHOSTTY_REPO overrides the repository, for example with a local checkout.
# ENGINE_TARGET cross-compiles, for example to aarch64-linux-musl.
set -eu
root=$(dirname "$0")/..
cd "$root"

revision=$(cat engine.lock)
prefix=$PWD/.work/engine/$revision${ENGINE_TARGET:+-$ENGINE_TARGET}
source=$PWD/.work/ghostty
[ ! -f "$prefix/lib/libghostty-engine.a" ] || exit 0

# An interrupted install must not look like a finished one.
staging=$prefix.partial
trap 'rm -rf "$staging"' EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
rm -rf "$staging"
mkdir -p .work
[ -d "$source" ] || git init -q "$source"
git -C "$source" fetch -q --depth 1 "${GHOSTTY_REPO:-https://github.com/joshuarli/ghostty}" "$revision"
git -C "$source" checkout -q --detach "$revision"
cd "$source"
zig build -Dapp-runtime=host -Drenderer=software -Dsentry=false \
	${ENGINE_TARGET:+"-Dtarget=$ENGINE_TARGET" -Dcpu=baseline} \
	-Doptimize="${ENGINE_OPTIMIZE:-ReleaseSafe}" --prefix "$staging"
rm -rf "$prefix"
mv "$staging" "$prefix"
