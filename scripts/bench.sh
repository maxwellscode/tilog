#!/bin/sh
# Measures this working tree and, next to it, an older commit:
#
#     scripts/bench.sh            only this one (same as `cargo bench`)
#     scripts/bench.sh v0.1.0     and the tag, branch or commit given
#
# The older one is built in target/bench-base, from a copy of the commit: the working tree and
# the branch stay as they are.
set -eu
cd "$(dirname "$0")/.."

if [ $# -gt 0 ]; then
    commit=$(git rev-parse --verify "$1^{commit}")
    base=$PWD/target/bench-base
    rm -rf "$base/src"
    mkdir -p "$base/src"
    git archive "$commit" | tar -x -C "$base/src"
    (cd "$base/src" && CARGO_TARGET_DIR="$base/target" cargo build --release --locked)
    export TILOG_BENCH_BASE="$base/target/release/tilog"
fi
exec cargo bench --bench speed
