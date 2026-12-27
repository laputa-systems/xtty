#!/bin/sh
# Compares XTTY and the Ghostty program of its engine's revision with the oracle
# and with foot, an unrelated terminal, inside an Alpine container.
# Usage: qualify.sh [aarch64|x86_64]
set -eu
cd "$(dirname "$0")/.."

arch=${1:-aarch64}
case $arch in
	aarch64) platform=linux/arm64 ;;
	x86_64) platform=linux/amd64 ;;
	*) echo "qualify.sh: unknown architecture $arch" >&2; exit 2 ;;
esac
target=$arch-linux-musl
ENGINE_TARGET=$target sh scripts/engine.sh
sh scripts/oracle.sh "$arch"
sh scripts/oracle.sh "$arch" "$(cat engine.lock)"
exec docker run --rm --platform "$platform" \
	-v "$PWD:/xtty:ro" -w /xtty \
	-v "xtty-$arch-rustup:/usr/local/rustup" \
	-v xtty-cargo:/usr/local/cargo/registry \
	-v xtty-cargo-git:/usr/local/cargo/git \
	-v "xtty-$arch-target:/target" \
	-e CARGO_TARGET_DIR=/target \
	-e "XTTY_ENGINE_DIR=/xtty/.work/engine/$(cat engine.lock)-$target" \
	-e "ORACLE=/xtty/.work/oracle/$(cat oracle.lock)-$arch/ghostty" \
	-e "GHOSTTY=/xtty/.work/oracle/$(cat engine.lock)-$arch/ghostty" \
	rust:1-alpine sh scripts/qualify-container.sh
