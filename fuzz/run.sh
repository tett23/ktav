#!/bin/sh
set -eu

usage() {
    echo "usage: fuzz/run.sh <target> <positive-seconds>" >&2
    exit 2
}

[ "$#" -eq 2 ] || usage
target=$1
seconds=$2
case "$target" in
    '' | *[!A-Za-z0-9_]*) usage ;;
esac
case "$seconds" in
    '' | *[!0-9]*) usage ;;
esac
[ "$seconds" -gt 0 ] || usage

cd "$(dirname "$0")"
[ -f "fuzz_targets/$target.rs" ] || usage
mkdir -p "corpus/$target"
set -- "corpus/$target" "seeds/$target"
if [ -d "regressions/$target" ]; then
    set -- "$@" "regressions/$target"
fi
set -- "$@" --
if [ -f "dict/$target.dict" ]; then
    set -- "$@" "-dict=dict/$target.dict"
fi
exec cargo +"$(cat nightly.txt)" fuzz run "$target" "$@" \
    "-max_total_time=$seconds" -max_len=20000 \
    -timeout=10 -rss_limit_mb=2048 -malloc_limit_mb=256
