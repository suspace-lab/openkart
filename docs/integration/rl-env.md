# Reinforcement learning environment

`openkart-rl` is a small Rust sidecar crate for using OpenKart as a resident
training environment or for collecting race traces. It advances the same race
runtime used by the application, but starts the CPU `HeadlessRaceHost` directly
and exposes each observation and transition to the caller.

The [local race event stream](session.md) shares the runtime's action, observation,
status and step types. RL keeps its in-process fixed-step API, batch workers,
snapshots and policy projection. It never serializes events on the training path.

## Scope and boundaries

The crate depends directly on `openkart-race-host` with desktop features disabled. It does not start `openkart-cli`,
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
the example passes `1`. Its defaults are standard speed, automatic era selection, time attack, and ghost
off. Set the public `mode` field to select infinite boost. Team, item, and other runtime modes are
not implemented by this environment. The raw Rust environment does not add a reward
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
returns the starting pose without reopening the pack or reconstructing the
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

### Rollouts, checkpoints and neutral starts

`PreparedRace::rollout()` creates a low-level `RolloutSession`. Call
`advance(0., &[])` once after creation or `restart()`, then use increasing
16 ms timestamps. It returns driving telemetry without route lookahead.
Every course uses the same training step and restart sequence. Each step
updates any active scene using the previous kart position, then advances
the resident lifecycle and physics without publishing a display frame.
Static courses release the scene and animation bank once the physics and
route tables are ready. Dynamic courses retain them for sampling.
Rows from one loader share identical immutable road
and route tables after bootstrap. Each row keeps independent driving, query
and event state.

Training and ordinary headless sessions consume the same fixed-size physics
header and variable-length event list. The resident kernel returns them through
`Kernel::drive_frame`. The existing `Kernel::outer_frame` interface still
returns the contiguous packet, including the elapsed time, team queue
commands and event count. Custom kernels that implement only the original
interface use the default packet adapter.

`let saved = env.snapshot()?;` and `env.restore(&saved)?;` allow repeated
branches, including held controls, countdown, tick budget and the last step.
Snapshots are in-memory, specific to the creating world and configuration,
and unavailable for dynamic scenes. No portable serialization is implied.

`reset_with_preroll(n)` is equivalent to reset followed by n neutral ticks,
including their status. Zero performs a normal reset. Each environment caches
one eligible prefix for later calls and replays it when snapshots are
unavailable. For the example pack 187 ticks lead to the last frame before GO.
A policy pressing forward during countdown has a different starting state.
`VecEnv` also supports `reset_at_with_preroll(index, n)` and `reset_done(n)`.
The latter resets all completed rows in one dispatch without changing active
rows. Copy final observations before resetting.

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

Use `Action::mask` and `Action::from_mask` for packed controls. Bits 0 through 7
represent forward, brake, left, right, drift, boost, instant boost and swap.
Rust constructors, `okrl_v1_create`, Python and the player CLI all default
to `auto`. The [speed table](../gameplay/driving-eras.md#defaults-by-speed) selects the
effective era. Standard speed resolves to `modern`. To reproduce a previous
`peak` run, set `options.era = Era::Peak` in Rust, `"era":"peak"` in C
configuration or `era="peak"` in Python. Log both speed and era with traces.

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

`Env` is thread-affine because its `RolloutSession` owns a Bevy world with
non-send resources. Construct, use, reset, and drop one `Env` on the same
thread. `VecEnv` starts a fixed set of named worker threads. Each worker builds,
advances, and drops its own `Env` values and worlds; rows are split into
contiguous chunks. The selected item records, parsed race assets and archive
reader are reused while sessions are built, then the loader is dropped.
Bit-identical geometry, route tables and static surface descriptors are shared
across worlds with copy-on-write access. Each row keeps its own road query
scratch, moving surfaces, vehicle state and clocks. There is no shared simulation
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
| `first`, `warm_p50`, `warm_p95` | First 187-tick neutral reset and 100 subsequent resets, each following 256 driving ticks. |
| `solo_ticks_s`, `env_ticks_s` | 50 × 400 identical throttle ticks after the neutral prefix, through low-level telemetry and through `Env` including row conversion. |
| peak RSS | Process peak resident memory from the external `time` command; it includes process and pack startup. |

The example uses `village_R01`, `dragonSaberX`, and `bazzi` from P3563 as its
measurement selection. Results depend on the pack, host, Rust toolchain, and
worker count. The repository does not publish a universal throughput or RSS
claim.

### Driving baseline and optional profile-guided build

The `drive` example holds the throttle and steers toward a route sample 25 units
ahead. It prints the tick count, finish time, distance and crashes. A missing
finish time means the controller reached the 12,000-tick limit. Use it to
check the selected track and controls before collecting training data.

```sh
cargo run --locked --release -p openkart-rl --example drive -- village_R01
```

On Linux or macOS, you can build a separate profile-guided training library
with the same local pack. Use the LLVM tools from the active Rust toolchain,
or set `LLVM_PROFDATA` to a matching `llvm-profdata` executable.

```sh
rustup component add llvm-tools-preview
tools/build-rl-pgo.sh
target/rl-pgo/release/examples/throughput 4
```

The script profiles the throughput workload and a drive on each of
`village_R01`, `forest_R02` and `pirate_I01`. Pass track IDs as arguments
to replace the three drives. It rebuilds the affected packages in
`target/rl-pgo`, leaving the normal release build in place. It changes no
physics settings. Run one build at a time in that directory. Compare both
builds on your own workload and check the same input trace before switching.
For Python, select the optimized library before importing the binding.

```sh
# On macOS use libopenkart_rl_ffi.dylib.
export OPENKART_RL_LIB="$PWD/target/rl-pgo/release/libopenkart_rl_ffi.so"
export PYTHONPATH="$PWD/crates/rl-ffi/python"
python3 crates/rl-ffi/python/test_openkart_rl.py
```

## Python and C

Build the separate `openkart-rl-ffi` library. The Python binding needs NumPy.
The optional imitation learning example also needs PyTorch. Run from the
workspace root with the same local data variable as the throughput example.

```sh
cargo build --release -p openkart-rl-ffi
export PYTHONPATH="$PWD/crates/rl-ffi/python"
python3 crates/rl-ffi/python/test_openkart_rl.py
python3 crates/rl-ffi/python/imitate.py policy.npz
```

For a custom target directory or profile, set `OPENKART_RL_LIB` to the full
library filename. The example collects a demonstration, fits a linear steering
classifier on the lateral lookahead, saves to a new file, then reloads it to
drive a fresh environment. It tests imitation on a single course. It does not
measure generalization or learning from reward alone.

```python
import os
import numpy as np
from openkart_rl import Env

race = dict(data=os.environ["OPENKART_TEST_P3563_DATA"], region="cn",
            track="village_R01", kart="dragonSaberX", character="bazzi")
with Env(**race, count=4, threads=4, limit=12000, repeat=2) as env:
    obs, status = env.reset()
    obs, status = env.step(np.ones(4, dtype=np.uint8))  # forward
    obs, status = env.reset(row=2)

with Env(**race, policy=True, preroll=187) as env:
    env.save()
    next_obs, final_obs, tail = env.step([5])  # forward + left
    env.restore()
    other_next, other_final, other_tail = env.step([9])
```

Always use a context manager or call `close()` on the creating thread.
The library releases the GIL during ctypes calls. A single row runs inline.
Multiple rows use `VecEnv` with the requested number of workers. Returned
arrays retain their own backing buffer across calls. No callbacks, sockets
or background service are needed. Keep the handle on its original thread
and create separate environments in separate processes.

The [versioned C header](../../crates/rl-ffi/openkart_rl.h) uses opaque numeric
handles, UTF-8 JSON and caller-owned buffers. The full configuration for one
row is shown below. Only `era` is optional in C. In Python only the four
asset selectors are required. `repeat` is a Python option passed as the STEP
argument. Positive `limit` counts ticks including `preroll`, which must be
smaller than the limit. The mode accepts `time-attack` and `infinite-boost`.

```json
{"data":"Data","track":"village_R01","kart":"dragonSaberX","character":"bazzi",
 "region":"auto","speed":"standard","era":"auto","mode":"time-attack","laps":1,
 "count":1,"threads":1,"limit":12000,"preroll":0,"policy":false}
```

Call `okrl_v1_describe()` for a borrowed UTF-8 JSON string valid until the
library unloads. Python exposes the same object as `openkart_rl.describe()`.
Check `era.enum`, `era.default` and `era.autoBySpeed` before comparing runs.
The descriptor also includes the ABI, drive schema, tick, mask order, raw and
policy widths, feature and reward revisions, and snapshot limits. Use a
matching library and wrapper. Rebuild earlier alpha libraries that lack the
descriptor. An unknown era fails before pack access.

The C and Python **mask** uses bits 0 through 7 for forward, brake, left,
right, drift, boost, instant boost and swap. This differs from the Rust field
order above. Use bytes or a one-dimensional uint8 array, one byte per row.

- **Raw mode** returns 55 float32 values per row. The first 48 match the
  Rust observation. The remaining seven are advanced, ticks, collisions,
  drift starts, terminated, truncated and finish milliseconds (zero if absent).
  Python returns two strided views. Done rows freeze. Integer precision in
  float32 is limited beyond 2²⁴.
- **Policy mode** concatenates three row-major float32 matrices with 40, 40
  and 6 columns respectively. The first holds the next input (completed
  episodes already reset), the second the actual final observation, and the
  third the transition data. Non-step calls return identical observations
  and zero transition data. A saved checkpoint captures the current state,
  which after an automatic reset is the next episode's start.
- **Transition columns** are reward, boundary (0 active, 1 finish, 2 timeout),
  outcome (0 active, 1 finish, 5 timeout), continuous distance, decision count
  and finish milliseconds. Decision count is the ceiling of ticks after
  preroll divided by repeat. Keep repeat fixed. Reward clips distance change
  to ±3 per actual tick advanced, subtracts 0.4 per debounced crash and
  adds 10 for finishing. This baseline does not handle progress exploits
  or add task-specific early termination. Use raw mode for custom rewards.

| Policy columns | Values |
| --- | --- |
| 0–3 | Speed / 300 and velocity along forward, right, up / 80 |
| 4–7 | Grounded, wrong way, finished, drifting |
| 8–11 | Distance / 3500, section / 61, reset event, gauge |
| 12–15 | Fraction of first two slots ≥ 0, their two values / 10, crash increment present |
| 16–19 | Reserved zero, positive booster state, state / 10, elapsed ms / 100000 |
| 20–23 | Drift start present, reserved zero, cumulative crashes / 10, lap |
| 24–39 | Four lookahead groups in raw order, displacement divided by sample distance and unchanged valid bit |

The scales are fixed constants, including on longer tracks. The positive
booster flag is a proxy. This layout is specific to OpenKart.

### Local trainer adapters

With kart-train's Python modules on the import path, supply its decoder and
the lap length used for reporting. The worker accepts the trainer's R/S byte
requests and 96 action IDs. Its response includes the terminal observation
needed for timeout bootstrapping.

```python
import train
from action_space import decode_action
from openkart_rl import KartWorker

worker = KartWorker(decode_action, 3455.34, **race, count=4, threads=4,
                    repeat=2, limit=1024)
env = train.VecEnv([worker])
try:
    obs = env.reset()
    obs, final, tail = env.step(np.full(4, 3, np.uint8))
finally:
    env.close()
```

ReKart Arena Starter Kit 03's local Python training loop can construct
`ArenaClient(**race, count=4, threads=4, limit=512)` in place of its Node
client. Use `env.obs_dim`, `env.reset()`, `env.step(masks)` and `env.close()`.
This adapter takes seven-bit masks at repeat 1. It returns next observations,
rewards, combined done flags and per-row info with speedKmh, distance,
finished, truncated and finish_ms. The seventh bit maps to instant boost.

For a complete local example with the trainer's own network, add the directory
containing its Python module to `PYTHONPATH`. Install that trainer's Python
dependencies first. Each command writes a fresh state dict, reloads it and
runs a deterministic evaluation through the adapter.

```sh
# kart-train, with train.py and action_space.py on PYTHONPATH
python3 crates/rl-ffi/python/warm_start.py kart-train steering.pt
# Starter Kit 03, with train_ppo.py on PYTHONPATH
python3 crates/rl-ffi/python/warm_start.py arena steering-arena.pt
```

The example uses 26,000 teacher labels from four independent rows with
different probabilities of steering errors. It trains the actor with
supervised loss on three lateral offsets. Load the saved weights with
`load_state_dict` on the same architecture before policy optimization.
The critic, optimizer and observation statistics still need training.

To evaluate the same weights on other courses without fitting again, pass
one or more track IDs. The command reports each result and exits with a
nonzero status if any episode reaches the 12,000-tick limit.

```sh
python3 crates/rl-ffi/python/warm_start.py kart-train steering.pt --evaluate-only --eval-track village_R02 --eval-track forest_R02
```

To fine-tune, create a fresh trainer run with matching 40-input heads. Insert
the following after constructing its policy and before creating the optimizer.
Use the same architecture and input normalization as in the example.

```python
policy.load_state_dict(torch.load(weights_path, map_location="cpu", weights_only=True))
```

One local PPO smoke configuration uses four rows, 256 decisions per rollout,
repeat 1, a 6,500-tick training limit, learning rate 1e-5 and 24 updates.
Set the evaluation limit to 12,000 ticks. Keep the best deterministic
evaluation alongside the latest weights. A 512-tick episode on this course
ends well before a full lap and is only useful for exercising the interface.

These are local training interfaces. Configure the upstream entry point's
environment factory and asset selection separately. Train fresh 40-input
policies. The adapters do not load other observation layouts, implement a
competition sampler, replace a judge or guarantee matching rewards or controls
in another engine.

## Limits and integration choices

- Steering and throttle are digital buttons. There is no continuous axis force.
- Opponents, curricula, environment seeds and recording are outside this API.
- The raw Rust API leaves reward and reset policy to the caller.

Use the older CLI when you want a one-off headless smoke run or the desktop
application. `openkart run --headless --ticks N` is a CLI-owned, config-aware
run that advances its built-in scripted input and prints a summary; it does
not give a caller an observation and accept an action on every tick. Use
`openkart-rl` when a trainer needs an in-process closed loop, hot resets, or
fixed-thread batches.
