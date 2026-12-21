#!/usr/bin/env bash
# Build a local CPU training library with a driving profile. The default
# workspace artifacts and compiler flags are left untouched.
set -euo pipefail

: "${OPENKART_TEST_P3563_DATA:?Set OPENKART_TEST_P3563_DATA to a local P3563 Data directory}"
OPENKART_TEST_P3563_DATA=$(cd "$OPENKART_TEST_P3563_DATA" && pwd)
cd "$(dirname "$0")/.."
host=$(rustc -vV | awk '/^host:/ {print $2}')
profdata=${LLVM_PROFDATA:-"$(rustc --print sysroot)/lib/rustlib/$host/bin/llvm-profdata"}
if ! command -v "$profdata" >/dev/null; then
    echo "Install rustup component llvm-tools-preview or set LLVM_PROFDATA to a matching llvm-profdata." >&2
    exit 1
fi

export CARGO_TARGET_DIR="$PWD/target/rl-pgo"
mkdir -p "$CARGO_TARGET_DIR"
work=$(mktemp -d "$CARGO_TARGET_DIR/profile.XXXXXXXX")
trap 'rm -rf "$work"' EXIT
# Instrument only the workspace hot path, leaving third-party dependencies
# reusable. Cargo cannot see a flag passed by a wrapper, so invalidate these
# packages in this dedicated directory before each pass.
export RUSTC_WORKSPACE_WRAPPER=""
export RUSTC_WRAPPER="$work/compile"
cat > "$RUSTC_WRAPPER" <<'WRAPPER'
#!/usr/bin/env bash
case "${3:-}" in
    openkart_simulation|openkart_race_core|openkart_race_engine|openkart_race_host|openkart_rl|openkart_rl_ffi|drive|throughput)
        exec "$@" "$PROFILE_FLAG" -Cstrip=none ;;
    *) exec "$@" ;;
esac
WRAPPER
chmod +x "$RUSTC_WRAPPER"
invalidate() {
    cargo clean --release -p openkart-simulation -p openkart-race-core -p openkart-race-engine \
        -p openkart-race-host -p openkart-rl -p openkart-rl-ffi
}
export PROFILE_FLAG="-Cprofile-generate=$work"
invalidate
cargo build --locked --release -p openkart-rl --example drive --example throughput
export LLVM_PROFILE_FILE="$work/%p-%m.profraw"
examples="$CARGO_TARGET_DIR/release/examples"
"$examples/throughput" 4
if [[ $# == 0 ]]; then
    set -- village_R01 forest_R02 pirate_I01
fi
for track in "$@"; do
    "$examples/drive" "$track"
done
unset LLVM_PROFILE_FILE
"$profdata" merge -o "$work/drive.profdata" "$work"/*.profraw

export PROFILE_FLAG="-Cprofile-use=$work/drive.profdata"
invalidate
cargo build --locked --release -p openkart-rl-ffi --lib
cargo build --locked --release -p openkart-rl --example drive --example throughput
echo "Built the training library and examples under $CARGO_TARGET_DIR/release"
