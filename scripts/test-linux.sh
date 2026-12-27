#!/bin/sh
# Runs the tests on static Linux from another host: cross-compiles the pinned
# engine, then builds and tests in an Alpine container, also under Sway.
# Usage: test-linux.sh [aarch64|x86_64]
set -eu
root=$(dirname "$0")/..
cd "$root"

arch=${1:-aarch64}
case $arch in
	aarch64) platform=linux/arm64 ;;
	x86_64) platform=linux/amd64 ;;
	*) echo "test-linux.sh: unknown architecture $arch" >&2; exit 2 ;;
esac
target=$arch-linux-musl
revision=$(cat engine.lock)
ENGINE_TARGET=$target sh scripts/engine.sh
exec docker run --rm --platform "$platform" \
	-v "$PWD:/xtty:ro" -w /xtty \
	-v "xtty-$arch-rustup:/usr/local/rustup" \
	-v xtty-cargo:/usr/local/cargo/registry \
	-v xtty-cargo-git:/usr/local/cargo/git \
	-v "xtty-$arch-target:/target" \
	-e CARGO_TARGET_DIR=/target \
	-e "XTTY_ENGINE_DIR=/xtty/.work/engine/$revision-$target" \
	rust:1-alpine@sha256:1906bb6dd3d6de828a5b0707f06fb35c1f1de4e79c3bceb0193df54e7caa6d32 sh scripts/test-container.sh
