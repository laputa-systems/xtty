#!/bin/sh
set -eu
root=$(pwd)
mkdir -p .work/tmp
repo=$(mktemp -d "$root/.work/tmp/ci-paths.XXXXXXXX")
trap 'rm -rf "$repo"' EXIT
cd "$repo"
git init -q
git config user.name 'CI path test'
git config user.email 'ci-path-test@example.invalid'
echo base > product
git add product
git commit -qm base
base=$(git rev-parse HEAD)
mkdir -p work/tickets
echo '{}' > work/tickets/XTTY-1.json
git add work
git commit -qm work
[ "$(sh "$root/scripts/ci-product-changed.sh" "$base" HEAD)" = false ]
echo changed >> product
git add product
git commit -qm product
[ "$(sh "$root/scripts/ci-product-changed.sh" "$base" HEAD)" = true ]
[ "$(sh "$root/scripts/ci-product-changed.sh" 0000000000000000000000000000000000000000 HEAD)" = true ]
if sh "$root/scripts/ci-product-changed.sh" missing HEAD > /dev/null 2>&1; then
    echo 'missing base unexpectedly accepted' >&2
    exit 1
fi
echo 'CI path classification passed'
