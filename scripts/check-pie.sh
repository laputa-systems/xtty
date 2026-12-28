#!/bin/sh
set -eu
export LC_ALL=C
headers=$(readelf -hlWd "$1")
if ! printf '%s\n' "$headers" | awk '
    /INTERP|NEEDED|TEXTREL/ { bad=1 }
    /Type:.*DYN/ { dyn=1 }
    /GNU_STACK.* RW / { stack=1 }
    /GNU_RELRO/ { relro=1 }
    /FLAGS.*NOW/ { now=1 }
    /FLAGS_1.*PIE/ { pie=1 }
    END { exit bad || !dyn || !stack || !relro || !now || !pie }
'; then
    echo "build-linux: expected a static PIE with a non-executable stack, RELRO and immediate binding" >&2
    exit 1
fi
"$1" --version
