#!/bin/sh
# Runs the probe in each terminal under Sway, inside the Alpine container that
# qualify.sh starts, and judges the reports.
set -eu
apk add -q font-dejavu foot mesa-dri-gallium sway xkbcli xkeyboard-config >/dev/null
# Containers may not run a file with capabilities. A copy has none.
cp /usr/bin/sway /usr/local/bin/sway
cargo build -q --locked --package xtty --package qualify

XDG_RUNTIME_DIR=$(mktemp -d)
export XDG_RUNTIME_DIR
export WAYLAND_DISPLAY=wayland-1 GHOSTTY_LOG=no-stderr
cd "$XDG_RUNTIME_DIR"
printf 'xwayland disable\noutput HEADLESS-1 resolution 1280x720\n' >config
WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 WLR_RENDERER=pixman \
	env -u WAYLAND_DISPLAY sway --config config >sway.log 2>&1 &
sway=$!
trap 'kill $sway' EXIT
for layout in us de fr; do
	xkbcli compile-keymap --layout "$layout" >"$layout.xkb"
done
tries=100
until [ -S "$WAYLAND_DISPLAY" ]; do
	tries=$((tries - 1))
	[ $tries -gt 0 ] || { cat sway.log >&2; exit 1; }
	sleep 0.1
done

# Usage: observe NAME TERMINAL [ARG...]
observe() {
	name=$1
	shift
	timeout -k 10 300 "$@" /bin/sh -c 'exec /target/debug/qualify probe "$1" 2>"$1.error"' sh "$PWD/$name" >"$name.log" 2>&1 || :
	[ -f "$name" ] || { cat "$name.log" "$name.error" >&2; echo "qualify: the probe did not finish in the $name" >&2; exit 1; }
}
observe oracle "$ORACLE" -e
observe ghostty "$GHOSTTY" -e
observe xtty /target/debug/xtty --
observe foot foot
/target/debug/qualify judge oracle foot ghostty xtty
echo "qualify: $(($(wc -l <xtty) - 1)) cases agree"
