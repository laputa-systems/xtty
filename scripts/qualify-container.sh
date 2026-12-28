#!/bin/sh
# Runs the probe in each terminal under Sway, inside the Alpine container that
# qualify.sh starts, and judges the reports.
set -eu
apk add -q font-dejavu foot grim mesa-dri-gallium ncurses-terminfo-base sway tmux xkbcli xkeyboard-config >/dev/null
# Containers may not run a file with capabilities. A copy has none.
cp /usr/bin/sway /usr/local/bin/sway
# The oracle draws its built-in font only when the system has it too, and reads
# its default theme from a file.
mkdir -p /usr/share/fonts/glasstty /root/.config/ghostty/themes
cp "$(dirname "$ORACLE")/assets/GlassTTY-Soft.ttf" /usr/share/fonts/glasstty/
cp "$(dirname "$ORACLE")/assets/Black Phosphor" /root/.config/ghostty/themes/
cargo build -q --locked --package qualify
sh scripts/build-linux.sh
forge=
if [ -d /forge ]; then
	forge=forge
	(cd /forge && sha256sum -c xtty.sha256)
fi

XDG_RUNTIME_DIR=$(mktemp -d)
export XDG_RUNTIME_DIR
export WAYLAND_DISPLAY=wayland-1 SWAYSOCK="$XDG_RUNTIME_DIR/sway.sock" GHOSTTY_LOG=no-stderr
cd "$XDG_RUNTIME_DIR"
printf 'xwayland disable\ndefault_border none\noutput HEADLESS-1 resolution 1280x720\n' >config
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
	set -- "$@" /bin/sh -c "exec /target/debug/qualify probe \"\$@\" 2>\"\$1.error\"" sh "$PWD/$name"
	if [ "$name" = oracle ]; then
		set -- "$@" function-key-prefix
	fi
	timeout -k 10 900 "$@" >"$name.log" 2>&1 || :
	[ -f "$name" ] || { cat "$name.log" "$name.error" >&2; cp -R "$name.frames" /output/ || :; echo "qualify: the probe did not finish in the $name" >&2; exit 1; }
}
observe oracle "$ORACLE" --image-storage-limit=320000000 -e
observe ghostty "$GHOSTTY" -e
observe xtty /target/release/xtty --still
if [ "$forge" ]; then
	observe forge /forge/xtty --still
	(cd /forge && sha256sum -c xtty.sha256)
fi
observe foot foot
if ! /target/debug/qualify judge oracle foot ghostty xtty $forge; then
	cp -R ./*.frames /output/
	exit 1
fi
echo "qualify: $(($(wc -l <xtty) - 1)) cases and $(find xtty.frames -type f | wc -l) frames agree"
