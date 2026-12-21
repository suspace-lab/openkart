# P00 downstream compatibility checks

Use an independent caller outside the workspace. Keep that caller and the
baseline header unchanged across migrations. Run against a fixed checkout
path or change only the dependency paths below. Save the lockfile and use
the same compiler, target, profile, local pack and selectors for both runs.
Keep paths, selectors and traces local.

## Rust caller

Create a temporary project with the following Cargo.toml. Replace /path/to/openkart
with the absolute repository path. Copy the repository Cargo.lock as a starting
point and allow Cargo to add the external package on its first build.

```toml
[package]
name = "p00-client"
version = "0.0.0"
edition = "2021"

[dependencies]
openkart-runtime = { path = "/path/to/openkart/crates/runtime" }
openkart-rl = { path = "/path/to/openkart/crates/rl" }
openkart-renderer = { path = "/path/to/openkart/crates/renderer" }

[profile.dev]
debug = 0
```

Save the following as src/main.rs. It uses the CN region. Set PACK to a local
Data directory, KART and RIDER to exact IDs, and TRACK to a known track ID.
Set SCENE to static or dynamic according to the expected snapshot behavior.
Use one track of each kind. Do not silently switch tracks after a failure.

```rust
use openkart_renderer::HeadlessRaceHost;
use openkart_runtime::{
    action, HeadlessSession, InputEdge, NativeSession, PreparedRace, RaceOptions, Region,
};
use std::env;

fn main() -> Result<(), String> {
    let data = env::var("PACK").unwrap();
    let mut race: openkart_rl::PreparedRace = PreparedRace::load(
        data.as_ref(),
        &env::var("TRACK").unwrap(),
        &env::var("KART").unwrap(),
        &env::var("RIDER").unwrap(),
        RaceOptions::new(1),
        Region::Cn,
    )?;
    let mut train = race.rollout()?;
    match (env::var("SCENE").unwrap().as_str(), train.snapshot()) {
        ("static", Ok(_)) => (),
        ("dynamic", Err(e)) if e == "Dynamic scenes cannot be checkpointed" => (),
        _ => return Err("unexpected snapshot behavior".into()),
    }
    let mut ordinary: HeadlessSession = race.session()?;
    let full: &mut NativeSession<HeadlessRaceHost> = &mut ordinary;
    let go = [InputEdge {
        action: action::FORWARD,
        down: true,
    }];
    for tick in 0..=500 {
        let edges: &[InputEdge] = if tick == 1 { &go } else { &[] };
        let t = f64::from(tick * openkart_rl::TICK_MS);
        let f = full.advance(t, edges)?;
        let r: &openkart_renderer::RolloutFrame = train.advance(t, edges)?;
        let _: &openkart_runtime::RolloutFrame = r;
        let sample = (
            f.position.map(f64::to_bits),
            f.velocity.map(f64::to_bits),
            f.elapsed_ms.to_bits(),
            f.phase,
            f.lap,
            f.section,
        );
        assert_eq!(
            sample,
            (
                r.position.map(f64::to_bits),
                r.velocity.map(f64::to_bits),
                r.elapsed_ms.to_bits(),
                r.phase,
                r.lap,
                r.section
            ),
            "tick {tick}"
        );
        println!("{tick} {sample:?}");
    }
    full.end();
    Ok(())
}
```

Run once per track per revision from the caller directory. After the migration
let Cargo refresh local package entries if needed and review the lockfile diff
for unrelated version changes. Retain the original outputs in separate files.

```sh
# Baseline
cargo run --quiet > "before-$SCENE.txt" && test "$(wc -l < "before-$SCENE.txt")" -eq 501
# Candidate
cargo run --quiet > "after-$SCENE.txt" && cmp "before-$SCENE.txt" "after-$SCENE.txt"
```

The assertions compare the ordinary headless path to training in the same
build. Comparing the files also detects a regression shared by both paths.
The sample covers zero time and 500 ticks. Use the pack suite for full races,
checkpoint restoration and additional fields.

## Linux C caller

Save the original crates/rl-ffi/openkart_rl.h beside this client.c before
changing the library. This checks operation numbers, link symbols and failure
handling without a pack. The Python suite exercises successful calls with data.

```c
#include "openkart_rl.h"
#include <string.h>
#include <assert.h>
int main(void) {
  _Static_assert(OKRL_RESET==0 && OKRL_STEP==1 && OKRL_RESET_AT==2 && OKRL_SAVE==3 && OKRL_RESTORE==4 && OKRL_LAST==5,"operations");
  assert(strstr(okrl_v1_describe(),"rawWidths"));
  assert(okrl_v1_create("{}")==0);
  assert(okrl_v1_error() && *okrl_v1_error());
  assert(!okrl_v1_call(0,OKRL_RESET,0,NULL,0,NULL,0));
  assert(!okrl_v1_drop(0));
}
```

Set LIBDIR to the absolute directory containing the candidate shared library.
Compile from the directory containing client.c and the original header.

```sh
cc -std=c11 -Wall -Werror client.c -L"$LIBDIR" -Wl,-rpath,"$LIBDIR" -lopenkart_rl_ffi -o client
./client
nm -D --defined-only "$LIBDIR/libopenkart_rl_ffi.so" | grep ' okrl_v1_'
```

## CPU scene compatibility

Use the same track files for both builds. In a fresh process per build, open
each file through `openkart_renderer::resources::ResourceAsset::new("track", bytes)`.
Compare the full `scene_requirements()` string, `display_bounds()`, handle
sequence and `resource_asset_stats()` at the same points. Retain the asset,
drop the original, and read the manifest again. After the last drop, counts
must match their starting values. Keep pack data and manifests local.

The [lease tests](../crates/race-engine/src/asset/resources/lease_tests.rs) also
exercise the reverse drop order, failed edits, stale handles and active races.
The [core tests](../crates/race-core/src/scene/manifest.rs) check repeated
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
cargo test --locked -p openkart-race-engine --features desktop --lib -- error:: race::lifecycle:: engine_schedule:: sample_participant_tests lease_tests::
cargo test --locked -p openkart-race-host --features desktop -p openkart-rl -p openkart-rl-ffi --lib
cargo test --locked -p openkart-cli --test machine --test session
cargo test --locked -p openkart-cli --test session -- --ignored
cargo test --locked -p openkart-rl --test pack -- --ignored --test-threads=1
cargo build --locked -p openkart-rl-ffi
(cd crates/rl-ffi/python && python3 -m unittest test_openkart_rl)
```

Run [dependency checks](p00.md) separately. The Rust caller deliberately
links desktop packages to check type identity, so its own dependency tree
cannot establish CPU isolation. See [acceptance criteria](p00-boundaries.md)
for manual checks and platform coverage.

## Baseline coverage at c7d635b

On Linux x86-64, the simulation and rules library suites passed (121 and 120
tests). The selected renderer checks passed (32 lifecycle, schedule and frame
tests plus 5 delivery and asset lease tests). Runtime, RL and FFI library tests
passed (189, 1 and 3). The CLI machine and session suites passed 14 and 7
default tests. The separate local-pack session test, all 6 RL pack tests and
all 6 Python tests passed. Other ignored tests were outside this run.

An independent Rust client compared the six sample fields above at 501 points
per track on one static and one dynamic course. Both paths matched within
this build. The C client linked against the current header and called all five
entry points. No pre/post-migration comparison, desktop GPU or audio-device
test, cross-platform run or throughput comparison is implied by this baseline.
