#!/bin/sh
# Runs every test inside the Alpine container that test-linux.sh starts.
set -eu
apk add -q sway swaybg grim wtype wl-clipboard jq mesa-dri-gallium >/dev/null
# Containers may not run a file with capabilities. A copy has none.
cp /usr/bin/sway /usr/local/bin/sway
CARGO_BUILD_WARNINGS=deny exec cargo test --locked --workspace -- --include-ignored
