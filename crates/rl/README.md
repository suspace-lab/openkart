# openkart-rl

Resident CPU training environments for a local race pack. The crate depends only on
`openkart-runtime`. It does not start the CLI, create a window, load user configuration,
read best times, play ghosts or record runs. `PreparedRace::load` requires
`GhostMode::Off` and accepts an explicit directory and region.

```rust
use openkart_rl::{Action, Env, PreparedRace, RaceOptions, Region, VecEnv, WIDTH};
use std::path::Path;

fn rollout(data: &Path) -> Result<(), String> {
    let prepare = || PreparedRace::load(
        data, "village_R01", "dragonSaberX", "bazzi", RaceOptions::new(1), Region::Cn,
    );
    let mut env = Env::new(prepare()?, 12_000)?;
    let forward = Action::from_axes(0., 1.);
    let first = env.step(forward)?;
    assert_eq!(first.status.ticks, 1);
    env.reset()?;

    let mut batch = VecEnv::new(prepare()?, 8, 12_000, 4)?;
    let step = batch.step_repeat(&[forward; 8], 4)?;
    assert_eq!(step.observations.len(), 8 * WIDTH);
    batch.reset_at(2)?;
    Ok(())
}
```

## Time and controls

Construction and `reset` publish the starting pose at time zero. `last()` returns that
pose until the first step. Each tick advances 16 ms with the native 2 ms physics
substeps. The limit includes countdown ticks. A hot reset uses the existing session's
restart and clears held buttons. It does not reopen the pack.

`Action` represents held keys. `from_axes` quantizes steering and throttle to buttons.
Values below −0.5 select left or brake, values above 0.5 select right or forward,
and the closed interval in between is neutral. There is no analog force scaling.
Changes emit releases before presses. A held boost only generates one press until
released. Use two successive calls for a tap.

`step_repeat(action, n)` requires positive `n`. It checks for finish after each tick,
counts drift starts and collisions across the repeat, and exports only the final
observation. `Status.advanced` reports the actual tick count. A race finish sets
`terminated` and `finish_ms`, including a finish on the limit tick. Reaching the
limit otherwise sets `truncated`. A completed row stays frozen with zero new ticks
and events until reset. Rewards belong to the caller.

## Batch output

`VecEnv::new(selection, count, tick_limit, threads)` partitions rows across
`min(count, threads)` persistent workers. The loader reuses parsed assets and the
archive index while creating sessions sequentially, then drops them. Each worker
creates, advances and drops its own worlds. Bevy checks ownership of non-send
resources at runtime even when the world type passes a Rust Send check. Keep a
single `Env` on its creating thread. A `VecEnv` handle can move between threads.
There is no shared simulation lock or global thread pool. After a worker error
discard the batch, since some rows may have advanced.

`Batch.observations` borrows the contiguous row-major f32 buffer. Each row contains
48 values. Offsets below are zero-based and ranges include both ends.

| Offset | Values |
| --- | --- |
| 0–5 | World position and velocity, three components each |
| 6–14 | Forward, right and up basis vectors in native frame order |
| 15–18 | Speed in km/h, lap, section, continuous distance |
| 19–23 | Three native slot values, gauge ratio, booster state |
| 24–28 | Wheel contact, wrong way, finished, drifting, cumulative race crashes |
| 29–31 | Phase, elapsed race ms, kart reset on final tick |
| 32–47 | Four groups of lateral, vertical, forward, valid at 10, 25, 50 and 100 route units |

Each lookahead point comes from the local driver's default route branch. Subtract
the kart position and project onto the frame's right, up and forward axes.
Missing samples are four zeros. Flags are 0 or 1. The native lateral axis points
toward the positive steering input (left) on the test course. See the pack test
for a closed-loop controller. Crash counts follow the native race counter's
two-second debounce. Observing them leaves audio events pending.

For a C or PyO3 adapter, own a `VecEnv` behind an opaque handle, validate the
action count and map eight button bytes per row to `Action` in declaration order.
Copy the f32 slice and separate per-row status fields into caller-owned arrays
before the next mutable call. Rust structs and enum layouts are private to Rust.
Release the Python interpreter lock while stepping. No binding is required here.

## Checks and measurements

Set `OPENKART_TEST_P3563_DATA` to the local Data directory for the ignored tests
and example. They use region CN. Run the two measurements in separate processes.

```sh
cargo test -p openkart-rl --lib
cargo test -p openkart-rl --test pack -- --ignored --nocapture
cargo build -p openkart-rl --example throughput
/usr/bin/time -l target/debug/examples/throughput 1
/usr/bin/time -l target/debug/examples/throughput 4
```

The example reports single-session cold start, 100 hot resets, four-session
construction and aggregate simulated seconds per wall second after 400 warmup
ticks. It counts actual ticks across all four environments with repeat 8.
The macOS time utility reports process peak RSS in bytes including startup.
