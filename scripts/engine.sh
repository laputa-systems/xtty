#!/bin/sh
# Builds the engine archive from the Ghostty revision pinned in engine.lock.
# GHOSTTY_REPO overrides the repository, for example with a local checkout.
# ENGINE_TARGET cross-compiles, for example to aarch64-linux-musl.
set -eu
root=$(dirname "$0")/..
cd "$root"

revision=$(cat engine.lock)
suffix=${ENGINE_TARGET:+-$ENGINE_TARGET}
baseline=
host_os=$(uname -s)
if [ -n "${ENGINE_TARGET:-}" ]; then
    baseline=1
elif [ "$host_os" = Linux ]; then
    arch=$(uname -m)
    suffix=-native-linux-$arch-baseline
    baseline=1
fi
prefix=$PWD/.work/engine/$revision$suffix
source=$PWD/.work/ghostty
profile=$PWD/profile.sha256

check_engine_archive() {
    members=$(zig ar t "$1") || return 1
    # Linux members include the build cache path. Darwin stores basenames.
    if ! printf '%s\n' "$members" | awk -F/ '
        $NF == "ghostty_zcu.o" { engine++ }
        $NF == "compiler_rt.o" { runtime++ }
        END { exit !(NR == 2 && engine == 1 && runtime == 1) }
    '; then
        printf 'engine.sh: expected only ghostty_zcu.o and compiler_rt.o in %s, got\n%s\n' "$1" "$members" >&2
        return 1
    fi
}

if [ -f "$prefix/lib/libghostty-engine.a" ]; then
    check_engine_archive "$prefix/lib/libghostty-engine.a"
    if cmp -s "$profile" "$prefix/share/profile.sha256"; then
        exit 0
    fi
fi

# An interrupted install must not look like a finished one.
staging=$prefix.partial
trap 'rm -rf "$staging"' EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
rm -rf "$staging"
mkdir -p .work
[ -d "$source" ] || git init -q "$source"
git -C "$source" fetch -q --depth 1 "${GHOSTTY_REPO:-https://github.com/joshuarli/ghostty}" "$revision"
git -C "$source" checkout -q --detach "$revision"
cd "$source"
sha256sum -c "$profile"
zig build -Dapp-runtime=host \
	${ENGINE_TARGET:+"-Dtarget=$ENGINE_TARGET"} ${baseline:+-Dcpu=baseline} \
	-Doptimize="${ENGINE_OPTIMIZE:-ReleaseSafe}" --prefix "$staging"
check_engine_archive "$staging/lib/libghostty-engine.a"
cp "$profile" "$staging/share/profile.sha256"
rm -rf "$prefix"
mv "$staging" "$prefix"
