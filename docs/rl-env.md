# Reinforcement learning environment

`openkart-rl` is a small Rust sidecar crate for using OpenKart as a resident
training environment or for collecting race traces. It advances the same race
runtime used by the application, but starts the CPU `HeadlessRaceHost` directly
and exposes each observation and transition to the caller.

## Scope and boundaries

The crate depends only on `openkart-runtime`. It does not start `openkart-cli`,
resolve the CLI's configuration or default selectors, create a desktop window,
start the desktop input/audio loop, or call an external game client. `PreparedRace::load`
receives a pack `Data` directory, track/kart/character IDs, `RaceOptions`, and a
`Region` explicitly.

Training load sets record saving off and skips saved-best record reads. The
loader rejects every ghost mode except `GhostMode::Off`, so it does not read or
write `~/.openkart/ghosts`. It does not read `~/.openkart/config.yaml`, create
files below `~/.openkart`, or write to the selected pack. It still needs
read-access to the supplied local pack and may return an error if assets or
selectors are missing.

Supported races are one local driver in `RaceMode::TimeAttack` or
`RaceMode::InfiniteBoost`. `RaceOptions::new(laps)` uses the supplied lap count;
the example passes `1`. Its defaults are standard speed, time attack, and ghost
off. Set the public `mode` field to select infinite boost. Team, item, and other runtime modes are
not implemented by this environment. The environment does not add a reward
function, episode randomizer, or opponent population.

## Build and run

From another crate in this workspace, add the path dependency:

```toml
[dependencies]
openkart-rl = { path = "crates/rl" }
```

The small example below performs one frame, then resets the same loaded race.
Use the pack's asset IDs in place of the placeholders.

```rust
use openkart_rl::{Action, Env, PreparedRace, RaceOptions, Region};
use std::path::Path;

fn rollout(data: &Path) -> Result<(), String> {
    let race = PreparedRace::load(
        data,
        "YOUR_TRACK",
        "YOUR_KART",
        "YOUR_CHARACTER",
        RaceOptions::new(1),
        Region::Auto,
    )?;
    let mut env = Env::new(race, 12_000)?;
    let initial = env.last();
    assert_eq!(initial.status.ticks, 0);

    let action = Action::from_axes(0.0, 1.0);
    let one_tick = env.step(action)?;
    assert_eq!(one_tick.status.advanced, 1);
    let after_eight = env.step_repeat(action, 8)?;
    println!("tick {}: {} km/h", after_eight.status.ticks,
        after_eight.observation.speed_kmh);
    env.reset()?;
    Ok(())
}
```

`PreparedRace::load` returns `Result<PreparedRace, String>`. `Env::new` takes
ownership of that value, builds one headless session, and rejects a zero tick
limit. Methods return `Result<_, String>` for runtime, selection, and worker
errors. `RaceOptions::new(1)` selects the default time-attack mode. To select
infinite boost, change the mode before loading:

```rust
use openkart_rl::{RaceMode, RaceOptions};

let mut options = RaceOptions::new(1);
options.mode = RaceMode::InfiniteBoost;
```

For several rows, pass one `PreparedRace` to `VecEnv`; it creates all sessions
from the loaded assets and partitions them across persistent workers:

```rust
use openkart_rl::{Action, PreparedRace, VecEnv, WIDTH};

let mut batch = VecEnv::new(race, 8, 12_000, 4)?;
let action = Action::from_axes(0.0, 1.0);
let result = batch.step_repeat(&[action; 8], 4)?;
assert_eq!(result.observations.len(), 8 * WIDTH);
assert_eq!(result.statuses.len(), 8);
let row_zero = &result.observations[..WIDTH];
batch.reset_at(2)?;
let _all_rows = batch.reset()?;
```

`count`, `threads`, and `limit` must be positive. The worker count is
`min(count, threads)`. `step` is `step_repeat(..., 1)`. `VecEnv::step` and
`step_repeat` require exactly one `Action` per row; `reset_at(index)` rejects an
out-of-range index. A `Batch` borrows the flat row-major observation buffer and
status slice until the next mutable batch operation. Copy values out if they
must outlive that borrow.

## Time, reset, and status

One environment tick is `TICK_MS == 16` milliseconds. The runtime advances its
physics in native 2 ms substeps. The initial observation is published at time
zero. The episode `limit` counts runtime ticks, including the start countdown.

`Env::step` advances one tick. `step_repeat(action, n)` requires `n > 0`, holds
that `Action` across ticks, checks for a finish after every tick, and returns
only the final observation. `Status.advanced` is the actual number of ticks
advanced, so it can be less than `n` when the episode ends early. Repeated
transitions such as drift starts and collision count changes are accumulated
for the call.

`reset()` calls the runtime's in-session restart, clears held buttons, and
publishes the starting pose without reopening the pack or reconstructing the
world. In `VecEnv`, `reset()` resets all rows; `reset_at(index)` resets one row
and returns that row's `Step`.

| `Status` field | Meaning |
| --- | --- |
| `advanced` | Ticks advanced by the latest call; zero for an already finished row. |
| `drift_starts` | False-to-true drifting transitions across the ticks in this call. |
| `collisions` | Increase in the runtime's cumulative race crash counter during this call. |
| `ticks` | Cumulative episode ticks, including countdown ticks. |
| `terminated` | The runtime reported a race finish. `finish_ms` is populated. |
| `truncated` | Tick limit reached before a finish. |
| `finish_ms` | Runtime finish time in milliseconds, or `None` before a finish. |

`Status::done()` is `terminated || truncated`. A finish on the limit tick is
`terminated`, not `truncated`. Once done, calls to `step` leave the observation
frozen and advance zero ticks until reset. Rewards and any policy-level stop
rules belong to the trainer.

If a `VecEnv` call returns an error from a worker, discard that batch. Other
workers may already have completed the submitted command, so the rows may no
longer be synchronized.

## Observation layout

`Observation::row()` and every `Batch::observations` row contain exactly
`WIDTH == 48` `f32` values. Batch rows are contiguous and row-major. Integer
fields and booleans are converted to `f32`; booleans are `0.0` or `1.0`. The
names below refer to the public `Observation` members; the lookahead values
are `ahead[distance_index] -> Option<[right, up, forward]>`. The runtime does
not normalize the full row.

| Index | Name | Unit / range | Meaning |
| ---: | --- | --- | --- |
| 0 | `position[0]` | Native world coordinate | Kart position X. |
| 1 | `position[1]` | Native world coordinate | Kart position Y. |
| 2 | `position[2]` | Native world coordinate | Kart position Z. |
| 3 | `velocity[0]` | Native simulation velocity | Velocity X, copied from the runtime simulation read. |
| 4 | `velocity[1]` | Native simulation velocity | Velocity Y. |
| 5 | `velocity[2]` | Native simulation velocity | Velocity Z. |
| 6 | `forward[0]` | Unitless frame component | Forward basis X. |
| 7 | `forward[1]` | Unitless frame component | Forward basis Y. |
| 8 | `forward[2]` | Unitless frame component | Forward basis Z. |
| 9 | `right[0]` | Unitless frame component | Right basis X. |
| 10 | `right[1]` | Unitless frame component | Right basis Y. |
| 11 | `right[2]` | Unitless frame component | Right basis Z. |
| 12 | `up[0]` | Unitless frame component | Up basis X. |
| 13 | `up[1]` | Unitless frame component | Up basis Y. |
| 14 | `up[2]` | Unitless frame component | Up basis Z. |
| 15 | `speed_kmh` | km/h, clamped to `>= 0` | Runtime driving speed. |
| 16 | `lap` | Integer lap count represented as `f32` | Current lap; the runtime starts at lap 1. |
| 17 | `section` | Integer runtime section ID represented as `f32` | Current route section ID. |
| 18 | `distance` | Native route-distance units | Continuous distance reported by the runtime. |
| 19 | `slots[0]` | Raw native slot value as `f32` | First value from the runtime's three-slot array; not normalized. |
| 20 | `slots[1]` | Raw native slot value as `f32` | Second value from the runtime's three-slot array; not normalized. |
| 21 | `slots[2]` | Raw native slot value as `f32` | Third value from the runtime's three-slot array; not normalized. |
| 22 | `gauge` | `0.0..=1.0` | Runtime gauge ratio, clamped to this interval. |
| 23 | `booster_state` | Raw integer state code represented as `f32` | Runtime booster state; the RL layer does not remap it. |
| 24 | `grounded` | `0.0` or `1.0` | Whether the runtime reports wheel contact. |
| 25 | `wrong_way` | `0.0` or `1.0` | Whether a wrong-way timer is active. |
| 26 | `finished` | `0.0` or `1.0` | Whether the runtime reports the race finished. |
| 27 | `drifting` | `0.0` or `1.0` | Current drifting flag from runtime driving events. |
| 28 | `crashes` | Cumulative integer count represented as `f32` | Runtime race crash counter at this observation; counts are debounced by the native counter. |
| 29 | `phase` | Raw integer phase code represented as `f32` | Runtime race phase; the RL layer does not remap it. |
| 30 | `elapsed_ms` | Milliseconds, clamped to `>= 0` | Runtime elapsed race time. |
| 31 | `reset_kart` | `0.0` or `1.0` | A successful kart reset event on the published frame, including automatic recovery. |
| 32 | `ahead[0] → right` | Native displacement units | 10-unit route sample projected onto `right`. |
| 33 | `ahead[0] → up` | Native displacement units | Same sample projected onto `up`. |
| 34 | `ahead[0] → forward` | Native displacement units | Same sample projected onto `forward`. |
| 35 | `ahead[0].is_some()` | `0.0` or `1.0` | Whether the 10-unit route sample exists. |
| 36 | `ahead[1] → right` | Native displacement units | 25-unit route sample projected onto `right`. |
| 37 | `ahead[1] → up` | Native displacement units | Same sample projected onto `up`. |
| 38 | `ahead[1] → forward` | Native displacement units | Same sample projected onto `forward`. |
| 39 | `ahead[1].is_some()` | `0.0` or `1.0` | Whether the 25-unit route sample exists. |
| 40 | `ahead[2] → right` | Native displacement units | 50-unit route sample projected onto `right`. |
| 41 | `ahead[2] → up` | Native displacement units | Same sample projected onto `up`. |
| 42 | `ahead[2] → forward` | Native displacement units | Same sample projected onto `forward`. |
| 43 | `ahead[2].is_some()` | `0.0` or `1.0` | Whether the 50-unit route sample exists. |
| 44 | `ahead[3] → right` | Native displacement units | 100-unit route sample projected onto `right`. |
| 45 | `ahead[3] → up` | Native displacement units | Same sample projected onto `up`. |
| 46 | `ahead[3] → forward` | Native displacement units | Same sample projected onto `forward`. |
| 47 | `ahead[3].is_some()` | `0.0` or `1.0` | Whether the 100-unit route sample exists. |

The four sample distances are route units, not a documented conversion to
metres. Each valid lookahead stores `(right, up, forward)` displacement from
the current kart position, projected onto the current native frame. If the
route query has no sample at a distance, its three displacement values and
valid flag are all zero. The sign is defined by the native frame: the P3563
pack test notes that positive lateral displacement aligns with positive/left
steering input on its test course. Do not treat the slot, booster-state, or
phase codes as normalized values.

The crash counter suppresses another count within 2,000 ms of the previous
count. `Status.collisions` is the increase in that debounced counter during the
latest call, not a raw count of every contact. Reading the driving-events
observation does not acknowledge pending audio or motion effects in the runtime.

## Actions

`Action` is eight held boolean controls, in this declaration and adapter-byte
order:

| Adapter slot | Field | Runtime action code |
| ---: | --- | ---: |
| 0 | `left` | 0 |
| 1 | `right` | 1 |
| 2 | `forward` | 2 |
| 3 | `brake` | 3 |
| 4 | `drift` | 4 |
| 5 | `boost` | 5 |
| 6 | `swap` | 6 |
| 7 | `instant_boost` | 8 |

The crate exposes these as `Action` fields, not as a packed byte. A binding may
choose the listed slot order for its own adapter. The runtime action codes are
not the adapter slot numbers; there is no field at runtime code 7 in this
action set.

`Action::from_axes(steer, throttle)` quantizes two `f32` inputs to digital
buttons:

| Input | Result |
| --- | --- |
| `steer < -0.5` | `left = true` |
| `steer > 0.5` | `right = true` |
| `-0.5 <= steer <= 0.5` | neither steering button |
| `throttle < -0.5` | `brake = true` |
| `throttle > 0.5` | `forward = true` |
| `-0.5 <= throttle <= 0.5` | neither throttle button |

These are thresholds, not analog scaling. Values beyond the threshold do not
increase steering or throttle force. Positive steering selects right. Use a
custom `Action` to set `drift`, `boost`, `swap`, or `instant_boost`.

Actions stay held across calls. Changes produce input edges on the first tick
of a call; a direction change releases the previous direction before pressing
the opposite one. Keeping `boost` true does not generate repeated boost presses.
For a tap, step once with `boost: true` and then step with it false.

## Threads and vector batches

`Env` is thread-affine because its `HeadlessSession` owns a Bevy world with
non-send resources. Construct, use, reset, and drop one `Env` on the same
thread. `VecEnv` starts a fixed set of named worker threads. Each worker builds,
advances, and drops its own `Env` values and worlds; rows are split into
contiguous chunks. The parsed race assets and archive reader are reused while
sessions are built, then the loader is dropped. There is no shared simulation
lock or global thread pool during stepping.

The `VecEnv` handle communicates with those workers through bounded channels
and owns the flat output buffers. It can be moved between threads, but one
caller should make its mutable calls sequentially. `Batch.observations` has
`count * 48` values, with each row at `index * WIDTH..(index + 1) * WIDTH`;
`Batch.statuses[index]` describes the same row.

## Repeatability and randomness

There is no random-seed field in `RaceOptions`, `Env`, or `VecEnv`, and reset
does not accept a seed. The environment currently supplies the same local
driver race and input interface on every run. If the policy or data-generation
pipeline needs randomized actions, seed that code in the trainer and record
the seed alongside the generated trace.

The ignored pack test replays one input trace and compares `f32::to_bits()` for
single environments and `VecEnv` with one and two workers; it also checks reset
and early finish behavior. This is evidence for repeatability with the same
pack, selection, build, and action sequence on a given machine. It is not a
cross-platform bitwise guarantee, and the runtime exposes no environment seed
with which to request a different simulation trajectory.

## Performance measurement

The repository includes `examples/throughput.rs`; it needs a local P3563 pack
and prints its measurements rather than relying on an assumed speedup. Set
`OPENKART_TEST_P3563_DATA` to the pack's `Data` directory, then build the
optimized example. Run each worker count in a separate process so the OS
reports one process's peak RSS:

```sh
export OPENKART_TEST_P3563_DATA=/path/to/p3563/Data
cargo build --release -p openkart-rl --example throughput

# macOS
/usr/bin/time -l target/release/examples/throughput 1
/usr/bin/time -l target/release/examples/throughput 4

# Linux with GNU time
/usr/bin/time -v target/release/examples/throughput 1
/usr/bin/time -v target/release/examples/throughput 4
```

For each process, the example reports:

| Metric | Measurement in the example |
| --- | --- |
| `cold` | One `PreparedRace::load` plus one `Env` construction and initial observation. |
| `reset_p50` / `reset_p95` | Sorted durations for 100 hot `Env::reset()` calls; the 50th and 95th indexed samples. |
| `batch_cold` | One pack preparation plus four `Env` constructions in a `VecEnv`. |
| `simulated_s_per_s` | Actual ticks reported across four rows after a 400-tick warmup request per row, divided by measured wall seconds; the timed loop uses `step_repeat(..., 8)`. |
| peak RSS | Process peak resident memory from the external `time` command; it includes process and pack startup. |

The example uses `village_R01`, `dragonSaberX`, and `bazzi` from P3563 as its
measurement selection. Results depend on the pack, host, Rust toolchain, and
worker count. The repository does not publish a universal throughput or RSS
claim. No local P3563 `Data` path was configured in this checkout, so there
are no measured numbers to quote here.

## Limits and integration choices

- Steering and throttle are digital buttons. `from_axes` only applies the
  thresholds above; it does not provide native continuous axis control.
- There is no built-in reward, opponent population, curriculum, action-space
  wrapper, or episode seed.
- There is no PyO3 module or C ABI. The current interface is Rust.
- A PyO3 shim can own a `VecEnv` behind a Python class, validate row counts and
  action bytes, copy out the 48 `f32` values and status fields, then release the
  GIL around the blocking step call using the GIL-release API for the PyO3
  version in use. Copy the borrowed `Batch` data before the next mutable call.
- A C-ABI shim can expose create/step/reset/drop functions around an opaque
  handle and caller-owned fixed-width input/output buffers. Define and version
  that wire layout in the shim; do not expose Rust struct or enum memory layout
  as a C ABI.
- A long-running process can also host `VecEnv` behind a pipe or socket and
  exchange fixed-width action and observation buffers. Keep the Rust worlds in
  their worker threads and copy data at the boundary.

Use the older CLI when you want a one-off headless smoke run or the desktop
application. `openkart run --headless --ticks N` is a CLI-owned, config-aware
run that advances its built-in scripted input and prints a summary; it does
not give a caller an observation and accept an action on every tick. Use
`openkart-rl` when a trainer needs an in-process closed loop, hot resets, or
fixed-thread batches.
