.PHONY: engine build test

engine:
	sh scripts/engine.sh

build: engine
	cargo build --workspace

test: engine
	cargo test --workspace
