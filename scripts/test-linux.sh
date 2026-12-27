#!/bin/sh
# Runs the tests on static ARM64 Linux from another host: cross-compiles the
# pinned engine, then builds and tests in an Alpine container.
set -eu
cd "$(dirname "$0")/.."

target=aarch64-linux-musl
revision=$(cat engine.lock)
ENGINE_TARGET=$target sh scripts/engine.sh
exec docker run --rm --platform linux/arm64 \
	-v "$PWD:/xtty:ro" -w /xtty \
	-v xtty-rustup:/usr/local/rustup \
	-v xtty-cargo:/usr/local/cargo/registry \
	-v xtty-cargo-git:/usr/local/cargo/git \
	-v xtty-arm64-target:/target \
	-e CARGO_TARGET_DIR=/target \
	-e "XTTY_ENGINE_DIR=/xtty/.work/engine/$revision-$target" \
	rust:1-alpine cargo test --locked --workspace
