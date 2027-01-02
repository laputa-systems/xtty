#!/bin/sh
# Print false only when the entire diff consists of work records.
set -eu
base=$1
head=$2
if [ "$base" = 0000000000000000000000000000000000000000 ]; then
    echo true
    exit
fi
changed=$(git diff --name-only "$base" "$head" -- . ':(exclude)work/**')
if [ -n "$changed" ]; then echo true; else echo false; fi
