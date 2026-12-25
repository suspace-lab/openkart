# Downstream compatibility checks

[Public interfaces and migration rules](../integration/public-api.md) · [简体中文](../integration/public-api.zh-CN.md)

Check each CPU package separately before Cargo combines desktop features.
[CI](../../.github/workflows/ci.yml) checks normal and build dependencies for
desktop adapters, rendering, windows and audio, then runs the CPU library tests.

```sh
for package in openkart-race-core openkart-rl openkart-rl-ffi; do
    cargo tree --locked -p "$package" -e normal,build --prefix none
done
```

A combined build checks type identity across the desktop and training APIs.
Compare CLI output, exit codes, session events, stored profiles, records and
replays under identical inputs. Test desktop audio, preview, focus, finish and
restart on each supported OS. See [development](../development.md) for fixture
and pack tests and [desktop timing](../desktop/desktop-timing.md) for performance checks.

## External callers

Run [the Linux downstream check](../../tools/compat/check.sh) from the repository
root with Cargo, Python 3 and a C11 compiler. CI runs the same command without a pack.
It builds the CPU shared library in isolation, links a [C caller](../../tools/compat/client.c)
and builds a [Rust caller](../../tools/compat/client.rs) in a separate Cargo package
using the workspace lockfile as a starting point. The caller depends only on
the three legacy package names. Keep the caller fixed across migrations.

```sh
bash tools/compat/check.sh
```

For a race comparison, set PACK to a local CN Data directory, KART and RIDER
to exact IDs and TRACK to a known track ID. Set SCENE to static or dynamic.
Use one track of each kind. Run the following on both revisions, keeping the
same caller, compiler, pack and settings. Save traces outside the repository.

```sh
# Baseline
bash tools/compat/check.sh --race > "before-$SCENE.txt" && test "$(wc -l < "before-$SCENE.txt")" -eq 501
# Candidate
bash tools/compat/check.sh --race > "after-$SCENE.txt" && cmp "before-$SCENE.txt" "after-$SCENE.txt"
```

The Rust caller checks snapshot availability and compares published and
rollout frames at zero time and for 500 ticks. Comparing files also catches
changes shared by both paths. The C caller pins v1 declarations, operation
numbers and invalid-call handling. For a release, also compile it against the
previous release header with the candidate library. Use the Python and pack
suites below for successful calls and full races.

## CPU scene compatibility

Use the same track files for both builds. In a fresh process per build, open
each file through `openkart_renderer::resources::ResourceAsset::new("track", bytes)`.
Compare the full `scene_requirements()` string, `display_bounds()`, handle
sequence and `resource_asset_stats()` at the same points. Retain the asset,
drop the original, and read the manifest again. After the last drop, counts
must match their starting values. Share only the immutable graph across
threads and register a local lease on each thread. Keep pack data and
manifests local.

The [lease tests](../../crates/race-engine/src/asset/resources/lease_tests.rs) also
exercise the reverse drop order, failed edits, stale handles and active races.
The [core tests](../../crates/race-core/src/scene/manifest.rs) check repeated
offline sampling with an existing scene. For the browser math path, install
the wasm32-unknown-unknown target and run
`cargo check --locked -p openkart-race-core --target wasm32-unknown-unknown --features browser-host`.

## Existing tests

From the repository root, set OPENKART_TEST_P3563_DATA to the matching local
Data directory and OPENKART_RL_LIB to the absolute path of the built library.
The session test uses OPENKART_TEST_DATA. Use an isolated records directory.

```sh
cargo test --locked -p openkart-simulation -p openkart-rules --lib
cargo test --locked -p openkart-race-core --lib
cargo test --locked -p openkart-race-core --doc
cargo test --locked -p openkart-race-engine --features desktop --lib
cargo test --locked -p openkart-race-host -p openkart-rl -p openkart-rl-ffi --features openkart-race-host/desktop --lib
cargo test --locked -p openkart-runtime --no-default-features --test public_types
cargo test --locked -p openkart-rl --test public_api
cargo test --locked -p openkart-cli --test skills --test machine --test session
cargo test --locked -p openkart-cli --test session -- --ignored
cargo test --locked -p openkart-rl --test pack -- --ignored --test-threads=1
cargo build --locked -p openkart-rl-ffi
(cd crates/rl-ffi/python && python3 -m unittest test_openkart_rl)
```

The [pack suite](../../crates/rl/tests/pack.rs) compares published and training
frames on static and dynamic tracks, including restart and checkpoint behavior.
After an incomplete committed restart, rebuild the rollout session. Only
`NativeSession` exposes `retry_delivery`.

For a separate profile-guided build, install `llvm-tools-preview` and run
[`bash tools/build-rl-pgo.sh`](../../tools/build-rl-pgo.sh) with the same P3563
data. Its output stays under `target/rl-pgo`.
