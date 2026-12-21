#!/usr/bin/env bash
# Independent Linux clients. Reserve stdout for the optional race trace.
set -euo pipefail
case "${1:-}" in
    "") mode=--check-api ;;
    --race) mode=--race ;;
    *) echo "Usage: bash tools/compat/check.sh [--race]" >&2; exit 2 ;;
esac
root=$(cd "$(dirname "$0")/../.." && pwd)
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$root/target}"
CARGO_TARGET_DIR=$(realpath -m "$CARGO_TARGET_DIR")
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
lib="$CARGO_TARGET_DIR/debug"
cargo build --locked --manifest-path "$root/Cargo.toml" -p openkart-rl-ffi
cc -std=c11 -Wall -Wextra -Werror -I"$root/crates/rl-ffi" "$root/tools/compat/client.c" \
    -L"$lib" -Wl,-rpath,"$lib" -lopenkart_rl_ffi -o "$work/client"
"$work/client"

# A separate workspace avoids inheriting features from unrelated packages.
mkdir "$work/src"
cp "$root/tools/compat/client.rs" "$work/src/main.rs"
cp "$root/Cargo.lock" "$work/Cargo.lock"
cat > "$work/Cargo.toml" <<'TOML'
[workspace]
[package]
name = "openkart-downstream"
version = "0.0.0"
edition = "2021"

[profile.dev]
debug = 0

[dependencies]
TOML
python3 - "$root" >> "$work/Cargo.toml" <<'PYTHON'
import json
import sys
from pathlib import Path

for name in ("runtime", "renderer", "rl"):
    path = Path(sys.argv[1]) / "crates" / name
    print(f"openkart-{name} = {{ path = {json.dumps(str(path), ensure_ascii=False)} }}")
PYTHON
cargo run --manifest-path "$work/Cargo.toml" -- "$mode"
