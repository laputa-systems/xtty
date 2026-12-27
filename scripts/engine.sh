#!/bin/sh
# Builds the engine archive from the Ghostty revision pinned in engine.lock.
# GHOSTTY_REPO overrides the repository, for example with a local checkout.
set -eu
cd "$(dirname "$0")/.."

revision=$(cat engine.lock)
prefix=$PWD/.work/engine/$revision
source=$PWD/.work/ghostty
[ ! -f "$prefix/lib/libghostty-engine.a" ] || exit 0

mkdir -p .work
[ -d "$source" ] || git init -q "$source"
git -C "$source" fetch -q --depth 1 "${GHOSTTY_REPO:-https://github.com/joshuarli/ghostty}" "$revision"
git -C "$source" checkout -q --detach "$revision"
cd "$source"
zig build -Dapp-runtime=host -Drenderer=software -Dsentry=false \
	-Doptimize="${ENGINE_OPTIMIZE:-ReleaseSafe}" --prefix "$prefix"
