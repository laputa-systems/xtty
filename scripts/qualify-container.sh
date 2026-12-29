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
owned_ghostty=
diagnostic=
if [ "${QUALIFY_OWNED:-0}" = 1 ]; then
	apk add -q binutils git jq ncurses swaybg wl-clipboard wtype >/dev/null
	export PATH="/zig/bin:$PATH" FORGE=/owned PLUGIN=/owned/lib/librustc_codegen_forge.so
	export FORGE_SYSROOT=/owned/runtime/crabc-abort
	(cd /owned && sha256sum -c runtime/SHA256SUMS)
	(cd "$FORGE_SYSROOT" && sha256sum -c SHA256SUMS)
	toolchain=$(rustup show active-toolchain)
	RUSTUP_TOOLCHAIN=${toolchain%% *}
	TARGET=$(rustc --print host-tuple)
	export RUSTUP_TOOLCHAIN TARGET
	rustup component add llvm-tools
	sh scripts/build-forge.sh /forge
	sh scripts/test-crabc.sh --forge /forge
	(cd /owned/runtime/crabc-unwind && sha256sum -c SHA256SUMS)
	FORGE_SYSROOT=/owned/runtime/crabc-unwind FORGE_CRABC_PROFILE=crabc-unwind sh scripts/build-forge.sh /diagnostic
	sh scripts/test-crabc.sh --forge-unwind /diagnostic
	mkdir /candidate
	git -c safe.directory=/xtty/.work/ghostty -C .work/ghostty archive "$(cat engine.lock)" -o /candidate.tar
	tar xf /candidate.tar -C /candidate
	/candidate/dist/linux/build-forge.sh /owned-ghostty
	(cd /owned-ghostty && sha256sum ghostty ghostty.map ghostty.inputs >ghostty.sha256)
	for program in "$ORACLE" "$GHOSTTY" /owned-ghostty/ghostty /target/release/xtty /forge/xtty /diagnostic/xtty; do
		gzip -9 <"$program" >/output/size.gz
		printf 'qualify: %s bytes, %s gzip bytes, %s\n' "$(wc -c <"$program")" "$(wc -c </output/size.gz)" "$program"
	done
	rm /output/size.gz
	owned_ghostty=owned-ghostty
	diagnostic=diagnostic
fi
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
if [ "$owned_ghostty" ]; then
	(cd /owned-ghostty && sha256sum -c ghostty.sha256)
	observe owned-ghostty /owned-ghostty/ghostty -e
	(cd /owned-ghostty && sha256sum -c ghostty.sha256)
fi
observe xtty /target/release/xtty --still
if [ "$forge" ]; then
	observe forge /forge/xtty --still
	(cd /forge && sha256sum -c xtty.sha256)
fi
if [ "$diagnostic" ]; then
	(cd /diagnostic && sha256sum -c xtty.sha256)
	observe diagnostic /diagnostic/xtty --still
	(cd /diagnostic && sha256sum -c xtty.sha256)
fi
observe foot foot
if ! /target/debug/qualify judge oracle foot ghostty xtty $forge $owned_ghostty $diagnostic; then
	cp -R ./*.frames /output/
	exit 1
fi
echo "qualify: $(($(wc -l <xtty) - 1)) cases and $(find xtty.frames -type f | wc -l) frames agree"
if [ "$diagnostic" ]; then
	for app in ghostty xtty; do
		dir="/output/$app-rc"
		mkdir -p "$dir/bin" "$dir/share/terminfo"
		case $app in
			ghostty) binary=/owned-ghostty/ghostty; info=+show-terminfo ;;
			xtty) binary=/diagnostic/xtty; info=--terminfo ;;
		esac
		cp "$binary" "$dir/bin/$app-rc"
		"$binary" "$info" >"$dir/share/xterm-ghostty.info"
		tic -x -o "$dir/share/terminfo" "$dir/share/xterm-ghostty.info"
		infocmp -x -A "$dir/share/terminfo" xterm-ghostty >/dev/null
		(cd "$dir" && sha256sum bin/* share/*.info share/terminfo/*/* >SHA256SUMS)
	done
fi
