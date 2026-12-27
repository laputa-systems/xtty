#!/bin/sh
# Builds XTTY.app from the pinned engine, signed for this machine only.
# Usage: bundle-macos.sh DIRECTORY
set -eu
[ $# -eq 1 ] || { echo "usage: bundle-macos.sh DIRECTORY" >&2; exit 2; }
mkdir -p "$1"
app=$(cd "$1" && pwd)/XTTY.app
cd "$(dirname "$0")/.."

sh scripts/engine.sh
cargo build --locked --release --package xtty
version=$(target/release/xtty --version)

rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp target/release/xtty "$app/Contents/MacOS/xtty"
cp crates/xtty/Info.plist "$app/Contents/Info.plist"
plutil -replace CFBundleShortVersionString -string "${version#xtty }" "$app/Contents/Info.plist"
tic -x -o "$app/Contents/Resources/terminfo" ".work/engine/$(cat engine.lock)/share/ghostty.terminfo"
codesign --force --sign - "$app"

# The child must see the terminal that the bundle describes.
check=$(mktemp -d "$PWD/.work/check.XXXXXX")
trap 'rm -rf "$check"' EXIT
"$app/Contents/MacOS/xtty" --headless "$check/frame.ppm" \
	/bin/sh -c 'infocmp -x > "$1"' sh "$check/entry" 2>"$check/log" || { cat "$check/log" >&2; exit 1; }
grep -q '^xterm-ghostty|' "$check/entry" || { echo "bundle-macos.sh: the child does not see xterm-ghostty" >&2; exit 1; }
codesign --verify --strict "$app"
echo "$app"
