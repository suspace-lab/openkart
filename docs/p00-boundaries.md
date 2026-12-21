# P00 implementation boundaries

[中文](p00-boundaries.zh-CN.md) · [Call paths](p00.md) · [Priorities](roadmap.md)

The baseline is v5.1.1. The internal openkart-race-core package now
contains the first shared components. The openkart-race-host package remains a proposal.

## Decision

The renderer now installs each schedule on demand. Keep a single stepping
implementation, the current world per session, and one training path for all courses.
Then extract the shared execution code below both hosts. Keep the existing
runtime and renderer as public entry points. A process that happens to run
without a window can still link desktop libraries.

### P00-1 · Schedule installation

[install_simulation](../crates/renderer/src/engine_schedule/driving.rs) and
[install_view](../crates/renderer/src/engine_schedule/view.rs)
can run in either order. Each checks its own work resource before installing
systems. Both share counters, observation state and native lifecycle owners.
The single-threaded Input → Simulation → Observation order is unchanged.
Preparing a view alone does not install a driving schedule.

The [CPU host](../crates/renderer/src/desktop_api.rs) starts without view
handles, a GPU publication queue, a pose collector or an actor pose cache.
Scene data for moving roads and
obstacles remains available. The Cargo dependency graph is unchanged.

### P00-2 · Frame commit, view preparation and shutdown

[Frame state](../crates/race-core/src/frame.rs) rejects duplicate requests
and stale presentation revisions. A camera or publication retry uses the view
schedule on the same world. Headless sessions still call `present` to update
the presentation revision without stepping physics.

JSON and binary observations share [event delivery](../crates/race-core/src/delivery.rs).
Stage one-shot events before checking bindings. Skip successful local effect
routing on an encoding retry. The host acknowledges each sealed ticket once.

[Desktop shutdown](../crates/renderer/src/simulation/view.rs) releases views
before clearing the scene and detaches actor bindings before retiring entities.
Headless sessions skip both callbacks. [Shared shutdown](../crates/renderer/src/simulation.rs)
retires the session even if releasing a view fails.

### P00-3 · First race-core components

[Race core](../crates/race-core/src/lib.rs) owns the frame protocol, revision
state, event receipts and RuntimeError. The renderer re-exports the same error
type. The [world adapter](../crates/renderer/src/engine_frame.rs) validates
the session and entity before invoking the core component. The
[effect adapter](../crates/renderer/src/race/frame/delivery.rs) still routes
events to resident owners. Both operate on the existing race state.

CI checks the isolated core dependency tree and runs its tests before building
desktop targets. RL and FFI still depend on runtime and renderer.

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
- For offline motion, the [host](../crates/renderer/src/asset/core_scene/mod.rs)
  reads the active session from the [current world](../crates/renderer/src/cold_runtime.rs).
  The core validates parameters before rejecting an active race, then uses
  a temporary scene in that world and releases it after sampling.

The public ResourceAsset type stays in renderer with all inherent methods,
including [display bounds](../crates/renderer/src/desktop_api/studio.rs).
The next step is to separate CPU animation state from model and material
updates in the [scene callback bank](../crates/renderer/src/asset/core_scene/bank.rs).

### Shared driving paths

[SimulationParams::advance and SoloAccess::advance](../crates/renderer/src/race/lifecycle/orchestrator/native_phase.rs)
both reach [resident::advance](../crates/renderer/src/race/lifecycle/orchestrator/resident.rs)
for ordinary solo driving. The first can dispatch rule-bound races separately.
The second refuses AI fleets, recording and non-ordinary races. Preserve those
guards. Training skips display publication on every course. Dynamic scenes still
sample their transforms before each step.

## State and dependency boundaries

| Owner | Writes and lifetime | What to do |
| --- | --- | --- |
| [simulation](../crates/simulation/src/app_runtime/native_kernel.rs) | Kernel parameters borrow the physics, route and scene data in the host world. The resident driver borrows the kernel for a step. | Keep numeric substeps, contacts, route progression, scene sampling and course sharing here. Preserve the vector fallback for custom kernel implementations. Never introduce a dependency on rules, runtime or renderer. |
| [rules](../crates/rules/src/race_lifecycle.rs) | Rule objects update mode state and return actions. This particular Lifecycle handles **multiplayer** timing. [Bindings](../crates/renderer/src/race/lifecycle_rules/mod.rs) select rule objects and apply effects. | Keep rule decisions in rules, binding and synchronous application in shared execution. The ordinary solo Clock has different semantics. Merging the two clocks would change timing. |
| [Lifecycle](../crates/renderer/src/race/lifecycle/mod.rs) | The race entity retains the clock, driver, recording, AI, multiplayer, rule and warp state. Session and race IDs locate the owner. | Move the resident state and its command handlers together. Split HUD timing, pause intent and finish visuals at read boundaries. Keep record eligibility and the effective best time on the race side. |
| [Engine frame](../crates/race-core/src/frame.rs) | Admits request IDs and owns generations and simulation/presentation revisions. Reset, restart and restore invalidate rule sideband data. Only restart and restore mark a [control discontinuity](../crates/race-core/src/protocol.rs). | Keep commit, stale checks and presentation acknowledgement with shared execution. GPU retry must not resubmit driving input. |
| [Observation](../crates/renderer/src/race/frame/mod.rs) | Stages effects and expired events, routes them to FxOwners, commits a revision, encodes and seals a [delivery](../crates/race-core/src/delivery.rs). | Preserve resident event routing and host receipt as distinct operations. Keep event consumption and rule sideband invalidation in the shared path. Let views read committed data. |
| [Runtime](../crates/runtime/src/host/session.rs) | Converts input edges, updates dynamic scenes, submits a request, decodes observations, preserves cues and results, acknowledges and presents. Desktop drives the clock. CLI and RL supply explicit times. | Keep the public session, frame fields and call order. Separate audio events from playback, and typed driving data from the [preview and transport endpoints](../crates/runtime/src/session.rs). |
| [Training](../crates/rl/src/lib.rs) | Owns held actions, status, episode limits and branch snapshots. [Engine checkpoint](../crates/renderer/src/race/lifecycle/practice.rs) retains driver, kernel state, clock, warp and owner identity. | Preserve world affinity, checkpoint validation and thread ownership. Keep training off the storage and ghost paths. No extra serialization per step. |

Two timing details deserve explicit tests. Ordinary solo evaluates lap progress
before advancing physics. Timestamped edges follow the input timeline and
moving-road updates at interval boundaries. Preserve both the time-zero sample
and the existing distinction between a host call and an elapsed tick.

### Loading and release

- [Race::bootstrap](../crates/runtime/src/lib.rs) reads the track and kart
  graphs through VisualAssets. [bootstrap_race](../crates/runtime/src/host/bootstrap.rs)
  passes the mapped vehicle class through `driver_options.motorcycle` to
  [vehicle physics](../crates/simulation/src/kart/dynamics.rs). Preserve the
  distinct tire and steering behavior. Resolve the class once and pass it
  independently to physics and presentation when separating the modules. A moving road,
  configured obstacle, admitted event or map item can require scene updates.
  A simple animated-mesh check would miss some of these cases.
- [ResourceAsset](../crates/renderer/src/asset/resources/mod.rs) holds an Arc
  and a thread-local handle with Drop cleanup. Keep one handle table. Static
  rollout releases the scene bank and disposes the sampled scene after course
  admission. Dynamic rollout retains the scene and rejects snapshots.
- [Desktop](../crates/runtime/src/desktop.rs) disposes world presentation before
  ending the session. [simulation::end](../crates/renderer/src/simulation/view.rs)
  validates the generation, disposes remaining views, clears scene and world
  state, lifecycle, presentation, audio and frames, drains retirements and
  releases ownership. Preserve cleanup on partial failure. Test failed load,
  stale handles, repeated start/end, retry and dropping a training world.
  Training world destruction and explicit NativeSession::end are distinct paths.

## Proposed package graph

Arrows mean “depends on”. Existing lower-level dependencies such as
rules → replay → simulation/resources remain in place.

```text
cli → runtime → renderer → race-core → simulation, rules, replay, resources
          └─→ race-host → race-core
rl-ffi → rl → race-host
```

- **race-core** owns ECS execution, resident lifecycle, protocol, frame
  delivery, CPU scene support, checkpointing and HeadlessRaceHost. Use
  bevy_ecs without the rendering stack. The desktop adapter supplies its
  existing world. Avoid copying the world or serializing state between hosts.
- **race-host** owns reusable admission, bootstrap, NativeSession, PreparedRace,
  rollout, action and observation types. It may depend on CPU-only HUD data
  types while public FrameObservation includes them. Split common loading out
  of Race::load_selection. Keep the desktop Race and its inherent methods
  together in runtime. Store shared prepared inputs in PreparedRace instead
  of the private desktop Race field.
- **renderer** keeps the Bevy application, views, actors, camera presentation,
  GPU, preview and device recovery. **runtime** keeps window/input mapping,
  audio devices, viewer, files, transport and the desktop runner. Existing
  Rust imports continue through re-exports. Keep the CLI's default build.
- The separate host package keeps the loader above the execution layer. Session code needs the CPU host, while
  a desktop renderer must implement the session adapter. Define the minimal
  adapter in race-core and implement it for the local BevyRenderer in renderer.
  Keep the macro-generated operation list in one place. If implementing
  in a separate crate, expose only the necessary adapter API across crates.
  Rust forbids runtime from implementing a foreign trait for a foreign type.
- Keep existing feature combinations, including builds with defaults disabled.
  Simply gating current public methods on a new default desktop feature
  would break callers that already disable defaults. Building RL alongside
  the CLI can also unify Cargo features. Test isolated roots and combined builds.

### Public types block a mechanical move

| Existing edge | Required treatment |
| --- | --- |
| `openkart_rl::PreparedRace` = `openkart_runtime::PreparedRace` | Re-export the same item from both. Use a single owner for options, region, action, status, observations and steps. Update RL examples and tests that currently import runtime so the CPU build does not silently depend on it. |
| `HeadlessSession` = `NativeSession<openkart_renderer::HeadlessRaceHost>` | Keep the identity, public engine field, constructor, generics and inherent methods. Re-export the CPU host through renderer. SharedCourse is already defined in simulation. |
| `HeadlessRaceHost::simulation_raw_scene(session, &ResourceAsset, roots)` | Move the resource type and all inherent methods together. CPU graph queries now live in race-core. Preserve access to the existing world for offline sampling. Preserve retain/drop and stale-handle behavior. Block the move if any method still requires renderer. |
| [Surface errors](../crates/renderer/src/error.rs) | Keep GPU error classification in renderer. The core constructor takes the message and retry flag. Preserve Display, error conversions and is_surface_retry. |
| `NativeSession::audio_frame`, `FrameObservation`, `RolloutFrame` | Extract plain audio data from the device engine. Keep HUD result and dashboard field types. Test source assignments across both original import paths, plus Send/Sync expectations. |
| `controls::KeyCode`, `session::Preview`, `AntialiasingMode` | Keep original winit and renderer types at the desktop facade. Split out the driving subset from these modules. Do not substitute lookalike enums. |

## Merge order and stop conditions

1. **Baseline only.** Save old downstream source and C header outside the
   changed workspace. Pin the pack, selectors, clock and input sequence locally.
   Record raw samples, statuses, events, results and failure responses.
2. **Schedule installation (implemented).** Keep the two installation orders,
   repeated installation, idle schedules and reopening after failed control
   requests covered by the renderer tests. Verify real races with the pack suite.
3. **Projection and cleanup (implemented inside renderer).** Split the frame transaction from view
   preparation and release. Verify failed projection retries, no duplicate
   cues, stale acknowledgements, reset/retry and late presentation. Keep the
   desktop path on the same ECS world.
4. **Extract race-core (in progress).** Continue with scene callbacks,
   lifecycle, scheduler and host. Move each existing type
   exactly once. Keep renderer forwarding paths in the same commit. Check the
   CPU tree, owner cleanup and both course types before proceeding.
5. **Extract race-host and switch RL.** Split common loading and session types,
   retain old imports, then point RL at the CPU host package. Keep rl-ffi's
   symbols, header, column order and Python wrapper unchanged. Check the
   standalone and combined builds before switching release packaging.

For each change, revert the affected migration if any existing caller needs
edits, a result or event changes, or the CPU target acquires a desktop dependency
after isolation. Keep the previous implementation in version control rather
than running two competing writers.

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
