# OpenKart project scope and roadmap

**English** | [简体中文](roadmap.zh-CN.md)

OpenKart is an open-source kart racing engine and command-line tool written in
Rust. It focuses on driving physics, rendering, headless simulation, replays,
and interfaces for external programs.

## Current scope

- The engine owns simulation, collision handling, race rules, timing and replay
  behavior shared by desktop and headless runs.
- The workspace provides a desktop runner, native rendering and audio, headless
  execution, and training interfaces.
- External programs can use the CLI, local session protocol, Rust APIs, C ABI,
  and Python bindings. See [supported interfaces](integration/public-api.md).
- Specify the local `Data` directory with `--client`; see the
  [README](../README.md).

## Technical priorities

| Area | Work |
| --- | --- |
| Input and replay | Record inputs with stable tick and event order, reproduce races from those records, and verify replay results. Sampled telemetry may aggregate steps and is not a race record. |
| Shared race world | Advance multiple participants in one world and clock. Define deterministic event ordering and a single result authority. See [Shared race world architecture](engine/multiplayer.md). |
| Interfaces | Preserve documented CLI, session, Rust, C and Python contracts. See [compatibility checks](testing/compatibility.md). |

## Unified still previews and real-time 3D rendering

[PNG previews and Showroom](integration/viewers.md) currently export stills and
display a live kart and driver respectively. The planned `RenderView` will
share scene assembly, materials, lighting, camera logic and animation sampling.
Each view owns its scene state, camera, animation clock and render target.
Rendering runs independently of race simulation.

| Entry point | Lifecycle and output |
| --- | --- |
| `openkart api render preview` | Create a temporary in-process view, render one frame with the existing framing and background defaults, write a PNG and release the view. Preserve arguments, dimensions, result format and error semantics. No session is required. |
| `openkart session --showroom` | Map existing `setDisplay` and `orbit` commands to one persistent view. Preserve the advertised alpha mode and control protocol. |
| General real-time views (planned) | Create, update, pause, resize and destroy views by ID within a session. Publish frames through shared GPU textures. Export a selected frame as a PNG with its camera, equipment and animation time intact. |

### Implementation order and acceptance

1. **Unify frame rendering.** Start with individual karts, characters and assembled drivers. Preserve overhead track previews. On the same backend, compare a one-shot preview with a live snapshot using identical assets, camera, lighting, background, sampling settings and animation time. Check framing, color and transparent edges. Capture must leave the animation clock unchanged.
2. **Verify transparent composition.** Read `preview.hosted.showroomAlpha` as specified in the [shared texture protocol](integration/preview.md). Check premultiplied edges and translucent materials over light and dark backgrounds. Verify compatibility with legacy consumers and backends that do not specify alpha. Continue ignoring alpha for race frames.
3. **Expand scene assembly.** Support individual equipment models, items, pets and equipped characters with automatic framing, orbit, zoom, playback and seeking. Expose model, attachment and animation capabilities per asset source. Report icon-only assets and missing attachment points explicitly. Keep the last valid scene if assembly fails.
4. **Schedule multiple views.** Share the GPU device, meshes and texture cache within a session. Limit frame rates per view and redraw idle views only on changes. Scope texture generations and frame sequences to each view. Reclaim old textures after consumer release. Exercise concurrent equipment changes, resize, pause and teardown. Check state isolation, peak GPU memory, frame time and resource release.

## Architecture convergence

The [race-host stabilization plan (S0–S4, in Chinese)](engine/architecture-stabilization.zh-CN.md)
defines host responsibilities, acceptance criteria and stopping points.
Its stages are independent of the multiplayer milestones below.

M0–M7 document existing implementations and experiments. The following stages are ordered by dependency. Record the commands, revision, environment and results for each stage and run the [compatibility checks](testing/compatibility.md).

| Stage | Starting gap | Acceptance criteria |
| --- | --- | --- |
| R0 Input and settlement | Extended clients and fault tests resend differently. A host timeout can bypass settlement. | Share four steps of input history between the sender and fault tests. Drop the first tap packet. A redundant copy arriving before its step triggers exactly one cast despite duplicates, reordering and stale packets. Cover 50/100/200 ms RTT × 0/5% loss. The authority marks all DNF if nobody finishes in time and preserves the full finish window for a late winner. Retries and WAL reopen yield one receipt. |
| R1 Shared progression | Solo and grid sessions started with separate lifecycles. | Extend the existing solo lifecycle to support 1–8 drivers in one world with shared course, physics, rules and settlement. Offline solo has one local player and requires no network. Compare countdown, taps, resets, gates, finishes and delivery retries step by step across desktop, headless and training through one commit path. Preserve existing calls and record formats. |
| R2 Authority replay | In-memory logs and settlement WAL cannot independently reconstruct a race. | Export a versioned manifest, seeds, effective inputs and missing-input decisions. Replay eight cars with contacts, items, teams and disconnects in a fresh process. Compare events, ranks and results step by step and reject mismatched resources or altered records. |
| R3 Desktop multiplayer | Snapshot following and loopback bots leave human response unverified. | Enter multiplayer through the native game and reuse its solo 3D scene, camera, HUD, audio and post-race flow. Finish a two-machine QUIC race with keyboard or gamepad. Verify cars, camera, HUD, audio and receipts. Cover eight cars, reconnect, spectators and prediction correction with interactions. Repeat the R0 matrix on impaired QUIC links and report input-to-display latency, correction distance, bandwidth and queue depth. |
| R4 Continuous validation | Default tests skip key regressions and target capacity is unknown. | Run synthetic fixtures in default CI and real assets in an isolated job covering recording, eight cars, faults and recovery. Report skips. Run 100 races and scale concurrent rooms per the [capacity plan](engine/multiplayer.md). Verify eight-car physics P99 < 8 ms and set a node limit from missed deadlines and memory budgets. |

### R1 acceptance scenarios for a single race lifecycle

Extend the native solo lifecycle across all modes. Specify control or trajectory source, collision, item use, timing and ranking eligibility per actor. Networking supplies remote inputs and synchronization independently of the number of actors.

| Scenario | Acceptance |
| --- | --- |
| Offline time trial | One local player starts and finishes without a network service. |
| Time trial with ghost | Add a recorded trajectory to the same scene and race clock. Synchronize resets and restarts. Show its reference time without collisions, items or official ranking. Toggling the ghost preserves the player's per-step physics and result for identical inputs and starting positions. Check reserved replay slots separately. |
| Story | Scripts configure players, AI or scripted actors, triggers and objectives. Reuse progression and settlement entry points. Match existing success, failure, retry and save behavior. |
| Local and network competition | Add local, AI or remote drivers through the same entry point. Compare interactions, ranks and results step by step for identical rules and accepted inputs. |

### Current progress

- **R0** shares four-step input history and routes first-finish timeouts through authority settlement and receipt retries.
- **R1** uses the native `RaceField` for ordinary driving, scripted missions, training and room authority. A replay follows the race clock. The starting grid still reserves recorded slots. Test a [complete solo race](development.md#before-pushing), [mixed rosters, independent resets and story restarts](development.md#race-regressions), and delivery retries whenever this path changes.
- **R2** exports `race.okr` in direct rooms. Fresh processes verified two- and eight-car recordings and rejected mismatched resources, truncation and changed digests. See [recording details](../crates/direct/README.md#recording-and-replay).
- **R3** uses the native window for local drivers (`--local-player`), QUIC drivers and spectators ([`--connect`](../crates/direct/README.md)). Test local driving and final ranks in the window. Use the separate SDL client for diagnostics. **Human racing on two machines remains unverified.** Loopback measurements do not establish audio fidelity or capacity with eight native windows.
- **R4** includes synthetic room and recording tests in [CI](development.md#ci-githubworkflowsciyml), triggered manually or by a `v*` tag. Run the [two- and eight-driver process tests](development.md#race-regressions) separately.

  In earlier measurements, the 100-race cleanup test passed with an eight-car physics P99 of 0.178 ms. Across 12 release trials on Linux, the minima were 2 static and 2 dynamic rooms. **Plan for 2 eight-driver rooms on this loopback host.** A full two-driver race missed its work budget. A separate check passed both full races. See [pre-release regression checks](engine/multiplayer.md#pre-release-regression-checks).

## R5 Overload protection and stability tests

**Planned for the next stage. Acceptance is pending.** Each room runs independently
on a fixed 16 ms clock. Rooms shorten the wait after a slow step. Send queues
are bounded. Some clients support prediction and correction. R4 measures normal
capacity. R5 will test whether a stalled room can recover while other races continue.

Keep overload handling in room scheduling and message delivery. Preserve every
input decision, physics step, collision, timing rule, item effect and settlement
in the shared race lifecycle. Never skip steps, increase the step duration or
switch to simplified race rules.

| Planned protection | Acceptance |
| --- | --- |
| Bounded catch-up and display recovery | Cap consecutive catch-up steps, yield at the cap and retain pending steps. Use prediction or interpolation for display and reconcile with authority on recovery. Predictions cannot commit events or results. |
| Load shedding and admission control | Reduce optional telemetry and coalesce replaceable display updates when behind. Preserve reliable events, recordings and receipts. Reject new rooms above the node load limit. Reopen only after sustained recovery below the lower threshold. Existing rooms and reconnects remain available. |
| Isolation and circuit breaking | If progress stops beyond the recovery deadline, isolate only the stalled room, notify clients and release resources. A host stall cannot count as a driver disconnect or retirement. An aborted race cannot create a result. Retrying a committed settlement returns its single receipt. |

### R5 acceptance scenarios

The following targets are proposed. Use R4 defaults with two eight-driver rooms
on each course type, static and dynamic. Run a fault-free control first, then
inject faults in one room while the other continues racing.

- **Brief stalls.** Pause for 50, 100 and 500 ms in three independent trials per
  duration. Within 1 second of resuming, reduce lag to at most one step and
  stay within that bound for 60 consecutive steps. Reject unexpected disconnects
  or duplicate events. Replay the same accepted inputs and missing input decisions
  in a fresh process and compare states, events, ranks and results step by step.
- **Sustained overload.** Force each step to take at least 20 ms for 30 seconds.
  Verify the catch-up cap, load shedding, rejection of new rooms and reopening.
  Separately stop all progress in one room to trigger the circuit breaker.
  Fix and record thresholds, queue limits and recovery deadlines before testing.
  Exceeding limits, repeated toggling or leaked resources fails the test.
- **Isolation and regression.** Keep the healthy room within R4 budgets throughout.
  At most 0.1% of steps may exceed 16 ms of work and at most 1% may finish late.
  Peak process RSS must stay within 1 GiB. Report maximum backlog, recovery time,
  peak queue depth and deadline misses per room. Report injected samples separately.
  Repeat the full R4 capacity and result checks after removing faults.

## Independent desktop rendering and physics

**Planned. Acceptance is pending.** Normal window redraws usually wait for a
2 ms physics substep, limiting redraws to about 500 FPS even with VSync and the
frame limiter off. Keep the 500 Hz physics substeps and the 16 ms online room clock.

1. **Independent scheduling.** Start on one thread. Allow redraws between physics
   updates with `--fps-limit unlimited`. Keep the existing scheduler for comparison
   and respect VSync and explicit caps. Extra draws must never advance the race,
   consume input early or repeat events.
2. **Display interpolation.** Evaluate karts, characters, cameras and moving track
   elements separately. Measure input latency and frame intervals. Reset history
   on respawns, replay seeks and camera cuts. Never feed display poses into physics.
3. **Optional parallelism.** Only if profiling identifies single-thread scheduling
   as a bottleneck, evaluate separate simulation and render threads using read-only
   snapshots and measure synchronization costs.

Compare windowed and offscreen runs on the same Windows PC. Record physics steps,
redraws, distinct images and P99 frame intervals separately. Verify that a capable
system can exceed 500 windowed FPS with VSync off. Replay identical timestamped
inputs and compare drift, collision, replay and ghost states at each step. Compare
screenshots at matching simulation times with interpolation disabled. Cover pause,
resume, occlusion and catch-up at low frame rates.

## Open content v1

**Specification available. Implementation and acceptance pending.** Follow
[the technical contracts](content-v1/README.md) in C0–C4 order. This sequence
is independent of R5. Keep `--client` and the current replay and training
interfaces covered by regression tests at each stage.

| Stage | Implementation | Acceptance |
| --- | --- | --- |
| [C0 Validation](content-v1/tests.md#c0-source-tree-and-validation) | Add the CPU-only content and tool crates, [schema](content-v1/schema.json), loose catalog and validator. | Rebuild the [11-file fixture](content-v1/example.md), match its digest and reject unsafe or inconsistent references. |
| [C1 Static race](content-v1/tests.md#c1-static-race) | Compile [collision, gates and grid](content-v1/track.md) and vehicle data into the [shared host](content-v1/runtime.md). | Complete one lap without a Data directory. Match CPU and training traces, including reset, gates and finish. |
| [C2 Desktop](content-v1/tests.md#c2-desktop-projection) | Load [rigid models, HUD and audio](content-v1/assets.md) using the same prepared inputs. | Match the headless race step by step. Test resizing, resource recovery and teardown. |
| [C3 Packaging](content-v1/tests.md#c3-packing-and-verification) | Add [WKRM v2 and WKPK v1](content-v1/storage.md) packing, reading and verification. | Rebuild identical bytes twice, compare loose and packed races and reject damaged data. |
| [C4 Tooling and rooms](content-v1/tests.md#c4-dependencies-editor-and-rooms) | Enable pinned dependencies, [editor export](content-v1/authoring.md), local grids and [direct verification](content-v1/interfaces.md#direct-rooms-and-recording). | Test two and eight slots, fresh-process replay and rejection of gameplay mismatches before step zero. |

## Compatibility

Desktop, headless and training sessions use the same race progression. Training
and FFI builds omit desktop dependencies. Changes to public interfaces should
preserve supported calls, data layouts and existing configuration, profile,
recording and replay formats. See [interface compatibility](integration/public-api.md) and
the [compatibility checks](testing/compatibility.md).
