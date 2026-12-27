#!/bin/sh
# Builds Ghostty's own static Wayland program, to compare XTTY with. Takes the
# revision in oracle.lock, or the one given.
# Usage: oracle.sh aarch64|x86_64 [REVISION]
set -eu
cd "$(dirname "$0")/.."

arch=${1:?usage: oracle.sh aarch64|x86_64 [REVISION]}
case $arch in
	aarch64 | x86_64) ;;
	*) echo "oracle.sh: unknown architecture $arch" >&2; exit 2 ;;
esac
oracle=$(cat oracle.lock)
revision=${2:-$oracle}
program=$PWD/.work/oracle/$revision-$arch/ghostty
source=$PWD/.work/oracle/source
if [ -x "$program" ] && [ -d "$(dirname "$program")/assets" ]; then
	exit 0
fi

mkdir -p .work/oracle "$(dirname "$program")"
[ -d "$source" ] || git init -q "$source"
git -C "$source" fetch -q --depth 1 "${GHOSTTY_REPO:-https://github.com/joshuarli/ghostty}" "$revision"
git -C "$source" checkout -q --detach "$revision"
host=$(docker info --format "{{.Architecture}}")
profile=candidate
if [ "$revision" = "$oracle" ]; then
	profile=oracle
fi
docker run --rm --platform "linux/$host" \
	-v "$source:/source:ro" \
	-v "$PWD/scripts:/scripts:ro" \
	-v "$(dirname "$program"):/output" \
	-v "xtty-$host-oracle:/cache" \
	alpine:3.25.1@sha256:deacde40308b959536d03736c06b3d40e090189155a25fe244ec5c606cf9dc2e sh /scripts/oracle-container.sh "$arch" "$profile"
