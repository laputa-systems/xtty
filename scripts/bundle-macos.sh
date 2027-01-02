#!/bin/sh
# Builds XTTY.app from the pinned engine, signed for this machine only.
# Usage: bundle-macos.sh DIRECTORY
set -eu
[ $# -eq 1 ] || { echo "usage: bundle-macos.sh DIRECTORY" >&2; exit 2; }
mkdir -p "$1"
output=$(cd "$1" && pwd)
cd "$(dirname "$0")/.."

sh scripts/engine.sh
cargo build --locked --release --package xtty
version=$(target/release/xtty --version)

# Only a bundle that passes its checks replaces the last one.
staging=$(mktemp -d "$output/bundle.XXXXXX")
trap 'rm -rf "$staging"' EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
app=$staging/XTTY.app
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp target/release/xtty "$app/Contents/MacOS/xtty"
cp crates/xtty/Info.plist "$app/Contents/Info.plist"
plutil -replace CFBundleShortVersionString -string "${version#xtty }" "$app/Contents/Info.plist"
target/release/xtty --terminfo >"$staging/terminfo"
tic -x -o "$app/Contents/Resources/terminfo" "$staging/terminfo"
codesign --force --sign - "$app"
codesign --verify --strict "$app"

# The child must see the terminal that the bundle describes.
"$app/Contents/MacOS/xtty" --headless "$staging/frame.ppm" \
	/bin/sh -c 'infocmp -x > "$1"' sh "$staging/entry" 2>"$staging/log" || { cat "$staging/log" >&2; exit 1; }
grep -q '^xterm-ghostty|' "$staging/entry" || { echo "bundle-macos.sh: the child does not see xterm-ghostty" >&2; exit 1; }

rm -rf "$output/XTTY.app"
mv "$app" "$output/XTTY.app"
# The release artifact: a ready-to-install bundle, not a disk image.
mkdir -p "$output/dist"
COPYFILE_DISABLE=1 tar -cJf "$output/dist/XTTY-aarch64-apple-darwin.tar.xz" -C "$output" XTTY.app
tar -tJf "$output/dist/XTTY-aarch64-apple-darwin.tar.xz" | grep -qx XTTY.app/Contents/MacOS/xtty
echo "$output/XTTY.app"
