#!/usr/bin/env bash
# Compare complete native races against a named Git revision without
# changing the checkout or reusing its generated records.
set -euo pipefail
cd "$(dirname "$0")/../.."
: "${PACK:?Set PACK to your Data directory}" "${TRACK:?}" "${KART:?}" "${RIDER:?}"
ref=$(git rev-parse --verify "${1:?Supply the baseline revision}^{commit}")
shift
tracks=("$TRACK" "$@")
mkdir -p target
work=$(mktemp -d "$PWD/target/solo-check.XXXXXXXX")
trap 'rm -rf "$work"' EXIT
export OPENKART_GHOST_DIR="$work/records"
build="${CARGO_TARGET_DIR:-$PWD/target/solo-build}"
mkdir "$OPENKART_GHOST_DIR" "$work/base"
git archive "$ref" | tar -x -C "$work/base"
for side in base current; do
    # Both revisions can have identical package names and versions.
    # Keep Cargo from reusing the other revision's artifacts.
    export CARGO_TARGET_DIR="$build/$side"
    dir="$PWD"
    if [[ $side == base ]]; then dir="$work/base"; fi
    pkg="$work/$side-client"
    mkdir -p "$pkg/src"
    cp tools/compat/full-race.rs "$pkg/src/main.rs"
    cp "$dir/Cargo.lock" "$pkg/"
    cat >"$pkg/Cargo.toml" <<TOML
[workspace]
[package]
name = "solo-comparison"
version = "0.0.0"
edition = "2021"
[profile.dev]
debug = 0
incremental = false
[dependencies]
openkart-race-host = { path = "$dir/crates/race-host" }
TOML
    for index in "${!tracks[@]}"; do
        export OPENKART_GHOST_DIR="$work/records/$side-$index"
        mkdir "$OPENKART_GHOST_DIR"
        TRACK="${tracks[index]}" cargo run --manifest-path "$pkg/Cargo.toml" >"$work/$side-$index.trace"
        if [[ $side == current ]]; then
            cmp "$work/base-$index.trace" "$work/current-$index.trace"
            printf '%s native frames match %s on %s\n' \
                "$(wc -l <"$work/current-$index.trace")" "$ref" "${tracks[index]}"
        fi
    done
done
