.PHONY: engine build build-linux lint test test-linux qualify bundle

engine:
	sh scripts/engine.sh

build: engine
	cargo build --workspace

build-linux: engine
	sh scripts/build-linux.sh

lint: engine
	CARGO_BUILD_WARNINGS=deny cargo check --locked --workspace --all-targets

test: engine
	sh scripts/test-archive.sh
	cargo test --locked --workspace

test-linux:
	sh scripts/test-linux.sh $(ARCH)

qualify:
	sh scripts/qualify.sh $(ARCH)

bundle:
	sh scripts/bundle-macos.sh target
