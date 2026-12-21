# P00 implementation boundaries

[中文](p00-boundaries.zh-CN.md) · [Call paths](p00.md) · [Priorities](roadmap.md)

The baseline is v5.1.1. Both hosts share a world per session, one stepping
implementation and one training path for all courses. Standalone training
builds omit the desktop dependencies. The CLI still includes both modes.

### P00-1 · Schedule installation

[install_simulation](../crates/race-engine/src/engine_schedule/driving.rs) and
[install_view](../crates/race-engine/src/engine_schedule/view.rs)
can run in either order. Each checks its own work resource before installing
systems. Both share counters, observation state and native lifecycle owners.
The single-threaded Input → Simulation → Observation order is unchanged.
Preparing a view alone does not install a driving schedule.

The [CPU host](../crates/race-engine/src/desktop_api.rs) starts without view
handles, a GPU publication queue, a pose collector or an actor pose cache.
Scene data for moving roads and
obstacles remains available.

### P00-2 · Frame commit, view preparation and shutdown

[Frame state](../crates/race-core/src/frame.rs) rejects duplicate requests
and stale presentation revisions. A camera or publication retry uses the view
schedule on the same world. Headless sessions still call `present` to update
the presentation revision without stepping physics.

JSON and binary observations share [event delivery](../crates/race-core/src/delivery.rs).
Stage one-shot events before checking bindings. Skip successful local effect
routing on an encoding retry. The host acknowledges each sealed ticket once.

[Desktop shutdown](../crates/race-engine/src/simulation/view.rs) releases views
before clearing the scene and detaches actor bindings before retiring entities.
Headless sessions skip both callbacks. [Shared shutdown](../crates/race-engine/src/simulation.rs)
retires the session even if releasing a view fails.

### P00-3 · Shared core and scene resources

[Race core](../crates/race-core/src/lib.rs) owns the frame protocol, revision
state, event receipts and RuntimeError. The renderer re-exports the same error
type. The [world adapter](../crates/race-engine/src/engine_frame.rs) validates
the session and entity before invoking the core component. The
[effect adapter](../crates/race-engine/src/race/frame/delivery.rs) still routes
events to resident owners. Both operate on the existing race state.

CI checks the isolated core dependency tree and runs its tests before building
desktop targets.

#### CPU scene resources

- The [scene compiler](../crates/race-core/src/scene/mod.rs) consumes decoded
  resource graphs and installs their buffers in the caller's world. It releases
  a new scene if installation fails. Both hosts use the same traversal, authored
  transforms and key order.
- [Manifest generation](../crates/race-core/src/scene/manifest.rs) resolves
  bindings, textures, durations and the first authored camera. [Sequence
  reading](../crates/race-core/src/sequence.rs) preserves face order and
  duplicate indices without instantiating an actor.
- The [registry](../crates/race-core/src/registry.rs) owns one table per thread.
  Each retained handle shares the original graph until edited. Dropping either
  handle leaves the other valid. Only the original accounts for source bytes.
- For offline motion, the [host](../crates/race-engine/src/asset/core_scene/mod.rs)
  reads the active session from the [current world](../crates/race-engine/src/cold_runtime.rs).
  The core validates parameters before rejecting an active race, then uses
  a temporary scene in that world and releases it after sampling.

Renderer re-exports the same ResourceAsset type with its original
[display methods](../crates/race-engine/src/desktop_api/studio.rs).
[Callbacks](../crates/race-engine/src/asset/core_scene/callbacks.rs) read
controllers and morph targets. The [bank](../crates/race-engine/src/asset/core_scene/bank.rs)
retains animation history and updates [geometry](../crates/race-engine/src/asset/geometry.rs).
Only desktop publishes those changes to visible models and materials.

### Shared driving paths

[SimulationParams::advance and SoloAccess::advance](../crates/race-engine/src/race/lifecycle/orchestrator/native_phase.rs)
both reach [resident::advance](../crates/race-engine/src/race/lifecycle/orchestrator/resident.rs)
for ordinary solo driving. The first can dispatch rule-bound races separately.
The second refuses AI fleets, recording and non-ordinary races. Preserve those
guards. Training skips display publication on every course. Dynamic scenes still
sample their transforms before each step.

## State and dependency boundaries

| Owner | Writes and lifetime | What to do |
| --- | --- | --- |
| [simulation](../crates/simulation/src/app_runtime/native_kernel.rs) | Kernel parameters borrow the physics, route and scene data in the host world. The resident driver borrows the kernel for a step. | Keep numeric substeps, contacts, route progression, scene sampling and course sharing here. Preserve the vector fallback for custom kernel implementations. Never introduce a dependency on rules, runtime or renderer. |
| [rules](../crates/rules/src/race_lifecycle.rs) | Rule objects update mode state and return actions. This particular Lifecycle handles **multiplayer** timing. [Bindings](../crates/race-engine/src/race/lifecycle_rules/mod.rs) select rule objects and apply effects. | Keep rule decisions in rules, binding and synchronous application in shared execution. The ordinary solo Clock has different semantics. Merging the two clocks would change timing. |
| [Lifecycle](../crates/race-engine/src/race/lifecycle/mod.rs) | The race entity retains the clock, driver, recording, AI, multiplayer, rule and warp state. Session and race IDs locate the owner. | Move the resident state and its command handlers together. Split HUD timing, pause intent and finish visuals at read boundaries. Keep record eligibility and the effective best time on the race side. |
| [Engine frame](../crates/race-core/src/frame.rs) | Admits request IDs and owns generations and simulation/presentation revisions. Reset, restart and restore invalidate rule sideband data. Only restart and restore mark a [control discontinuity](../crates/race-core/src/protocol.rs). | Keep commit, stale checks and presentation acknowledgement with shared execution. GPU retry must not resubmit driving input. |
| [Observation](../crates/race-engine/src/race/frame/mod.rs) | Stages effects and expired events, routes them to FxOwners, commits a revision, encodes and seals a [delivery](../crates/race-core/src/delivery.rs). | Preserve resident event routing and host receipt as distinct operations. Keep event consumption and rule sideband invalidation in the shared path. Let views read committed data. |
| [Runtime](../crates/race-host/src/host/session.rs) | Converts input edges, updates dynamic scenes, submits a request, decodes observations, preserves cues and results, acknowledges and presents. Desktop drives the clock. CLI and RL supply explicit times. | Keep the public session, frame fields and call order. Separate audio events from playback, and typed driving data from the [preview and transport endpoints](../crates/race-host/src/session.rs). |
| [Training](../crates/rl/src/lib.rs) | Owns held actions, status, episode limits and branch snapshots. [Engine checkpoint](../crates/race-engine/src/race/lifecycle/practice.rs) retains driver, kernel state, clock, warp and owner identity. | Preserve world affinity, checkpoint validation and thread ownership. Keep training off the storage and ghost paths. No extra serialization per step. |

Two timing details deserve explicit tests. Ordinary solo evaluates lap progress
before advancing physics. Timestamped edges follow the input timeline and
moving-road updates at interval boundaries. Preserve both the time-zero sample
and the existing distinction between a host call and an elapsed tick.

### Loading and release

- [Race::bootstrap](../crates/race-host/src/lib.rs) reads the track and kart
  graphs through VisualAssets. [bootstrap_race](../crates/race-host/src/host/bootstrap.rs)
  passes the mapped vehicle class through `driver_options.motorcycle` to
  [vehicle physics](../crates/simulation/src/kart/dynamics.rs). Preserve the
  distinct tire and steering behavior. Resolve the class once and pass it
  independently to physics and presentation when separating the modules. A moving road,
  configured obstacle, admitted event or map item can require scene updates.
  A simple animated-mesh check would miss some of these cases.
- [ResourceAsset](../crates/race-engine/src/asset/resources/mod.rs) holds an Arc
  and a thread-local handle with Drop cleanup. Keep one handle table. Static
  rollout releases the scene bank and disposes the sampled scene after course
  admission. Dynamic rollout retains the scene and rejects snapshots.
- [Desktop](../crates/race-host/src/desktop.rs) disposes world presentation before
  ending the session. [simulation::end](../crates/race-engine/src/simulation/view.rs)
  validates the generation, disposes remaining views, clears scene and world
  state, lifecycle, presentation, audio and frames, drains retirements and
  releases ownership. Preserve cleanup on partial failure. Test failed load,
  stale handles, repeated start/end, retry and dropping a training world.
  Training world destruction and explicit NativeSession::end are distinct paths.

## P00-4 · Package graph

Arrows point to dependencies. Lower-level libraries are omitted.

```text
rl-ffi → rl → race-host → race-engine → race-core
cli → runtime → race-host (desktop) → race-engine (desktop)
renderer → race-engine (desktop)
```

- Race core owns protocols, frame and event bookkeeping, scene compilation and handles.
- Race engine owns the world, lifecycle, schedules, callbacks and headless host.
  Desktop adds view preparation, models, GPU assets and device recovery.
- Race host owns loading, sessions and observation. Desktop adds window
  input, playback, preview and remote control.
- Runtime and renderer always enable desktop and re-export the original types.
  Disabling default features on either public package preserves its full API.

Cargo unifies features within a build. Check RL and FFI separately for
dependency isolation. Use a combined build to check type identity across
the desktop and training APIs.

## Verification matrix

| Boundary | Evidence required before accepting a move |
| --- | --- |
| Simulation and rules | Existing library tests plus matched input traces. Compare bits for positions, velocities, axes, speed, gauge and times on the same target. Compare phase, lap, collisions, resets, finish and eligibility. |
| Publication | Frame, schedule, resident, delivery and sideband tests. Inject a failed submission, retry it, and verify one advance and one successful delivery. |
| Rust and CLI | Compile an unchanged downstream caller using both old import paths. Check default and disabled-default builds, CLI machine and session suites, schema output, exit codes, existing profiles, saved records and replay files. |
| Training | Run the ignored pack suite and an independent dynamic track case. Test snapshot refusal on dynamic scenes, static restore, foreign handles, batch reset and full-race replay. |
| FFI | Link an old C client. Compare the five okrl_v1 symbols, operation values, buffer errors, raw 48+7 and policy 40+40+6 widths. Run Python tests against the new library. |
| Desktop and build | Run camera, audio, preview, focus, finish and retry smoke tests per supported OS. For each CPU root inspect normal and build dependencies in isolation for wgpu, bevy_render, winit and rodio. Compare training throughput on the same machine and configuration. |

Use [the baseline commands](p00.md) and [development checks](development.md).
A passing baseline describes the current implementation. Repeat it for each
migration before claiming compatibility.

[Reproducible downstream checks](p00-checks.md)
