.PHONY: engine build build-linux build-musl build-crabc test-crabc lint test test-linux qualify bundle check-work

engine:
	sh scripts/engine.sh

build: engine
	cargo build --workspace

build-linux:
	sh scripts/build-forge.sh "$(or $(OUT),target/forge)"

build-musl: engine
	sh scripts/build-linux.sh

build-crabc: engine
	sh scripts/build-crabc.sh

test-crabc: build-musl build-crabc
	sh scripts/test-crabc.sh

lint: engine
	CARGO_BUILD_WARNINGS=deny cargo check --locked --workspace --all-targets

test: engine
	sh scripts/test-archive.sh
	cargo test --locked --workspace

test-linux:
	sh scripts/test-linux.sh $(ARCH)

qualify:
	sh scripts/qualify.sh "$(or $(ARCH),aarch64)" $(FORGE_BUILD)

bundle:
	sh scripts/bundle-macos.sh target

# Use the pinned fleet policy checkout and its pinned usr reader.
check-work:
	@test -n "$(FLEET_POLICY_DIR)" && test -n "$(FLEET_WORK_READER_PATH)"
	cd "$(FLEET_POLICY_DIR)" && fleet/xsh "$(FLEET_WORK_READER_PATH)" -- snapshot-v2 --source laputa-systems/xtty "$$(git -C "$(CURDIR)" rev-parse HEAD)" "$(CURDIR)/work/tickets" --decisions "$(CURDIR)/work/decisions"
