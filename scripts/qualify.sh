#!/bin/sh
# Compares XTTY and the Ghostty program of its engine's revision with the oracle
# and with foot, an unrelated terminal, inside an Alpine container. FORGE_BUILD
# is a directory that build-forge.sh wrote. Its executable is compared as well.
# QUALIFY_OWNED=1 builds both candidates from the Forge installation instead.
# Usage: qualify.sh [aarch64|x86_64] [FORGE_BUILD]
set -eu
cd "$(dirname "$0")/.."

arch=${1:-aarch64}
case $arch in
	aarch64) platform=linux/arm64 ;;
	x86_64) platform=linux/amd64 ;;
	*) echo "qualify.sh: unknown architecture $arch" >&2; exit 2 ;;
esac
forge=
if [ -n "${2:-}" ]; then
	forge=$(cd "$2" && pwd)
	test -s "$forge/xtty" && test -s "$forge/xtty.sha256" || { echo "qualify.sh: no executable and digests in $2" >&2; exit 2; }
fi
target=$arch-linux-musl
ENGINE_TARGET=$target sh scripts/engine.sh
sh scripts/oracle.sh "$arch"
sh scripts/oracle.sh "$arch" "$(cat engine.lock)"
set --
if [ "${QUALIFY_OWNED:-0}" = 1 ]; then
	test -z "$forge" || { echo "qualify: choose installed Forge or FORGE_BUILD" >&2; exit 2; }
	if [ -z "${FORGE_ROOT:-}" ]; then
		bin=$(command -v forge) || { echo "qualify: install Forge with Buildlib" >&2; exit 1; }
		FORGE_ROOT=${bin%/bin/forge}
	fi
	zig_bin=$(command -v zig)
	zig_root=${LINUX_ZIG_ROOT:-${zig_bin%/bin/zig}}
	test -x "$zig_root/bin/zig" && test -s "$FORGE_ROOT/runtime/SHA256SUMS" || exit 1
	revision=$(cat engine.lock)
	if ! git -C .work/ghostty cat-file -e "$revision^{commit}" 2>/dev/null; then
		git init -q .work/ghostty
		git -C .work/ghostty fetch -q --depth 1 "${GHOSTTY_REPO:-https://github.com/joshuarli/ghostty}" "$revision"
	fi
	set -- -v "$FORGE_ROOT:/owned:ro" -v "$zig_root:/zig:ro" -e QUALIFY_OWNED=1
fi
# Holds the frames when the terminals differ.
output=$PWD/.work/qualify-$arch
rm -rf "$output"
mkdir -p "$output"
exec docker run --rm --platform "$platform" \
	"$@" \
	-v "$PWD:/xtty:ro" -v "$output:/output" -w /xtty \
	${forge:+-v "$forge:/forge:ro"} \
	-v "xtty-$arch-rustup:/usr/local/rustup" \
	-v xtty-cargo:/usr/local/cargo/registry \
	-v xtty-cargo-git:/usr/local/cargo/git \
	-v "xtty-$arch-target:/target" \
	-e CARGO_TARGET_DIR=/target \
	-e "XTTY_ENGINE_DIR=/xtty/.work/engine/$(cat engine.lock)-$target" \
	-e "ORACLE=/xtty/.work/oracle/$(cat oracle.lock)-$arch/ghostty" \
	-e "GHOSTTY=/xtty/.work/oracle/$(cat engine.lock)-$arch/ghostty" \
	rust:1-alpine@sha256:1906bb6dd3d6de828a5b0707f06fb35c1f1de4e79c3bceb0193df54e7caa6d32 sh scripts/qualify-container.sh
