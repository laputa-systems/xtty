#!/bin/sh
# Builds Ghostty for an architecture inside the Alpine container that oracle.sh
# starts. The container has the host's own architecture, because Zig does not run
# under Rosetta.
set -eu
arch=$1
profile=$2
host=$(uname -m)

# The Zig that Ghostty's .github/tools.lock.json names.
release='release-0e00b494470e81ec3bb130b45e69a24fedb941e1'
name=zig-0.17.1-$host-unknown-linux-musl
case $host in
	aarch64) sum=13053b47187400ea52a0300472000a393602e44b2b8aad257d9ff124bb6a4ee4 ;;
	x86_64) sum=c0bf503fc51bcc59dd7f058062be3ab2a5081fee60f09dc12048eb465b06b9f0 ;;
esac

libraries='libffi-dev libxkbcommon-dev libxkbcommon-static'
# shellcheck disable=SC2086
apk add -q --no-cache git $libraries ncurses pkgconfig wayland-dev >/dev/null
root=
if [ "$arch" != "$host" ]; then
	root=/target
	mkdir -p $root/etc/apk
	cp /etc/apk/repositories $root/etc/apk/
	cp -RL "/usr/share/apk/keys/$arch" $root/etc/apk/keys
	# shellcheck disable=SC2086
	apk add -q --no-cache --root $root --arch "$arch" --initdb --no-scripts $libraries >/dev/null
	rm $root/usr/lib/*.so*
	export PKG_CONFIG_SYSROOT_DIR=$root PKG_CONFIG_LIBDIR=$root/usr/lib/pkgconfig
fi
if [ ! -x "/cache/$name/bin/zig" ]; then
	wget -q -O /cache/zig.tar.xz "https://github.com/laputa-systems/zig-build/releases/download/$release/$name.tar.xz"
	echo "$sum  /cache/zig.tar.xz" | sha256sum -c -s - || { echo "oracle-container.sh: $name does not match its checksum" >&2; exit 1; }
	tar -xJf /cache/zig.tar.xz -C /cache
	rm /cache/zig.tar.xz
fi
export PATH="/cache/$name/bin:$PATH" ZIG_GLOBAL_CACHE_DIR=/cache/global ZIG_LOCAL_CACHE_DIR=/cache/local

# Mounted directories are slow on a macOS host.
cp -R /source /build
cd /build
# Finished downloads survive a failed build here.
mkdir -p /cache/packages
ln -s /cache/packages zig-pkg
git config --global --add safe.directory /build
# Alpine's arm64 libffi calls atomics that GCC's runtime has and Zig's lacks.
if [ "$arch" = aarch64 ]; then
	[ -z "$root" ] || { echo "oracle-container.sh: aarch64 needs an aarch64 host" >&2; exit 1; }
	apk add -q --no-cache binutils gcc >/dev/null
	mkdir /tmp/atomics
	(
		cd /tmp/atomics
		ar x "$(gcc -print-libgcc-file-name)"
		nm -A ./*.o | sed -n 's/^\([^:]*\):.* T __aarch64_.*_sync$/\1/p' | xargs ar r /usr/lib/libffi.a lse-init.o
	)
	# Zig would take a compiler here for a complete C toolchain.
	apk del -q gcc >/dev/null
fi
set -- -Dapp-runtime=wayland -Drenderer=software -Doptimize=ReleaseFast \
	"-Dtarget=$arch-linux-musl" -Dcpu=baseline
if [ "$profile" = oracle ]; then
	set -- "$@" -Demit-themes=false
fi
[ -z "$root" ] || set -- "$@" --search-prefix $root/usr
tries=5
until zig build "$@" --fetch; do
	tries=$((tries - 1))
	[ $tries -gt 0 ] || exit 1
	sleep 5
done
zig build "$@" --prefix /tmp/install
mkdir -p /output/assets
cp src/font/res/GlassTTY-Soft.ttf "dist/themes/Black Phosphor" /output/assets/
cp /tmp/install/bin/ghostty /output/ghostty.partial
mv /output/ghostty.partial /output/ghostty
