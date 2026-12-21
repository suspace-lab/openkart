#!/usr/bin/env bash
# Build instrumented binaries outside the checkout. Use distinct Cargo targets
# so workspace crates at the same package version cannot reuse each other.
set -euo pipefail
probe=instrument
if [[ ${1:-} == --diagnostics ]]; then
    probe=diagnose
    shift
fi
if [[ $# != 3 ]]; then
    echo "Usage: bash tools/desktop/build.sh [--diagnostics] OUTPUT OLD_REV NEW_REV" >&2
    exit 2
fi
root=$(git rev-parse --show-toplevel)
mkdir "$1"
out=$(cd "$1" && pwd)
for side in pre post; do
    rev=$2
    if [[ $side == post ]]; then rev=$3; fi
    commit=$(git rev-parse --verify --end-of-options "$rev^{commit}")
    echo "$side $commit" >> "$out/revisions.txt"
    mkdir "$out/$side"
    git archive "$commit" | tar -x -C "$out/$side"
    python3 -B "$root/tools/desktop/$probe.py" "$out/$side"
    (cd "$out/$side" && CARGO_TARGET_DIR="$out/$side/target" cargo build --release --locked -p openkart-cli)
    cp "$out/$side/target/release/openkart" "$out/$side.bin"
done
