.PHONY: engine build test test-linux

engine:
	sh scripts/engine.sh

build: engine
	cargo build --workspace

test: engine
	cargo test --workspace

test-linux:
	sh scripts/test-linux.sh
