# Shared Race World Architecture

**English** | [简体中文](multiplayer.zh-CN.md)

This document describes the proposed architecture and acceptance criteria for
multi-participant races. See [architecture](architecture.md) for current
implementation and the [project roadmap](roadmap.md) for technical priorities.
Names and network parameters below are design proposals.

## Race model

Each race has one world, one clock and one authoritative result. An offline
process or online server advances that world through the same Rust simulation
and rules. The initial reference scenario is a headless race on one static
track with two to eight independently controlled participants.

The baseline uses a common kart setup and individual scoring. It includes
drifting, boost collection and use, resets, and track collisions. Karts do not
collide with one another in this scenario; contact can be added after latency
and prediction behavior have been measured.

| Decision | Reason and constraint |
| --- | --- |
| Simulate all karts on the server from submitted inputs | Position relay reduces server work but can produce conflicting collision and finish outcomes. Server simulation supplies one state for checkpoints, items and results. |
| Use fixed steps and authoritative snapshots | Waiting for every input lets one delayed peer stall the race. The server advances on schedule; clients predict and correct for input delay and cross-platform floating-point differences. |
| Reconcile the local kart first | Full-world rollback requires history for every kart, moving object and event. Start by measuring local recovery, then extend history when contact is introduced. |
| Keep transport outside the engine | The engine exposes headless race progression. Room lifecycle, connection authentication and persistence belong to the hosting application. |

## Engine boundaries

[NativeSession](../crates/race-host/src/host/session.rs) exposes driving inputs
and observations. [PreparedRace](../crates/race-host/src/lib.rs) reuses parsed
assets while each training session owns an isolated world. Add participants
within one world so the course and clock advance once per simulation step.

| Component | Responsibility |
| --- | --- |
| `race-core` | Define race, participant and vehicle IDs, configuration, inputs and events. IDs remain stable for a race as connections and viewpoints change. |
| `race-engine` | Host `RaceWorld` in the ECS world. Each race owns mutable course state and random streams; each kart owns driving, progress and inventory state. Races may share immutable course data. |
| `simulation` and `rules` | Compute motion and contacts; resolve resets, checkpoints, items, ranking and finishes without a window, GPU or audio device. |
| `race-host` | Load a race, accept inputs by step, and expose events and snapshots. Adapt the single-driver API by selecting one participant on this path. |
| Desktop runner and network client | Collect controls, select a viewpoint, predict the local kart and display remote karts. Camera, HUD, sound and frame rate do not affect results. |

Validate these boundaries with in-process calls first. Extract `net-protocol`
for versioning, messages and codecs when there are two consumers. Put prediction
and connection handling in an optional `net-client`. Physics, standalone
training and FFI builds do not depend on a network runtime. Keep the
[local session protocol](session.md) for tools on the same machine.

## Simulation step

1. Map keyboard, controller, AI, replay and remote commands to a common input.
   Record target tick, sequence, held state, and ordered press and release
   edges. Preserve a tap when both edges occur within one tick.
2. Freeze accepted inputs at the step boundary. Bind drivers to connections
   and validate race ID, sequence, tick window and control ranges. On loss,
   retain held state briefly, then return to neutral. Discard expired commands
   and deduplicate one-shot actions by event ID.
3. Advance with the existing 16 ms step. Sample course mechanisms once, update
   vehicles, then resolve contacts and rules in stable order. Validate
   checkpoints and finishes against the same route history. Sort finishes by
   crossing time within the step; break exact ties by published starting slot.
4. Commit once and emit events keyed by race, tick and event ID. Record applied
   inputs, missing-input decisions and random seeds for replay. Retransmission
   and redraw do not advance the race again.

## Room lifecycle

`Ready → Loading → Countdown → Racing → Settlement → Return to room`

- **Ready and loading:** Freeze the roster, grid and manifest. Check protocol
  and simulation versions, step size, seed, lap count, and digests of collision
  geometry, checkpoints, kart parameters and rules. Textures, UI and music may
  differ. Each side supplies its own authorized resources. Report missing or
  mismatched components and block the start.
- **Countdown and racing:** Announce a common start tick after all participants
  load. On loading timeout, return to ready. Apply the input timeout after a
  disconnect, then mark the participant unfinished after the grace period.
  Close the race after the agreed interval following the first finish. Assign a
  fresh race ID to the next race and reject stale messages.
- **Settlement and return:** Freeze results and persist asynchronously by race
  ID. Retry the same payload and return the original receipt for duplicate
  submissions. Publish the authoritative result after commit. Slow storage does
  not block other rooms. Crash recovery requires a durable journal of pending
  writes before recovery can be guaranteed.

Initially, run isolated rooms in one process and allow SQLite for result
storage. If capacity measurements require it, separate room hosts from the
storage service and assign each race to one host to avoid cross-node physics
synchronization.

## Network transport and recovery

Prototype native transport with Quinn over QUIC. Use reliable streams for room
changes, load acknowledgments, start ticks, critical events, full baselines and
results. Use datagrams for inputs and time-sensitive snapshots. Both use the
same connection. Measure UDP reachability, congestion and bandwidth before
adding a transport fallback.

Start at 62.5 simulation steps per second. Send input every one or two steps
and snapshots every two or three steps. Include recent unacknowledged commands
until acknowledged or expired. Each snapshot carries the server tick and the
processed input sequence for every driver. Coalesce stale state under
backpressure and queue reliable events separately. Start with independently
decodable snapshots; add deltas and missing-baseline recovery only when
bandwidth measurements support the added complexity.

| Data | Contents and boundary |
| --- | --- |
| `RaceCheckpoint` | All state required to resume at a tick boundary: clock, kart internals, progress, random streams, mechanisms, items and pending events. Used for internal recovery and verification. |
| `NetworkSnapshot` | Display and interpolation state for remote karts, plus enough physics and rule state to resume local prediction, including drift phase, boost charge and held controls. Version the wire format independently. |
| `RenderSnapshot` | Camera, animation, HUD and sound data. Smoothing affects presentation only. |

For example, a client predicted through tick 108 and receives authoritative
state at the end of tick 104. Restore that state, retire processed inputs and
replay valid commands for ticks 105 through 108 on the server timeline. Correct
physics immediately and smooth small visual errors. Snap to a fresh baseline
after reset, teleport or missing history. Deduplicate sound by event ID.
Interpolate remote karts slightly behind server time, bound extrapolation and
request synchronization after prolonged loss.

Current training checkpoints exclude dynamic scenes. Before enabling dynamic
tracks, verify that restored mechanisms, moving collision geometry and triggers
take effect on the same ticks. Reconnecting participants and spectators start
from a full network baseline, race phase and event cursor at the same tick,
then consume newer messages. A reconnecting participant must prove ownership of
the seat.

## Delivery and acceptance

Run the [compatibility checks](p00-checks.md) throughout, covering offline,
headless and training paths, CLI, session protocols, Rust callers, C ABI,
Python observations, existing profiles, records and replays.

| Stage | Acceptance criteria |
| --- | --- |
| M0 Inputs and identity | Compare the single-driver adapter step by step with the existing path, including same-tick taps, resets and countdown. Reproduce a fixture from exact inputs. |
| M1 Shared world | Run eight independently controlled karts headlessly without networking. Verify one course update per step, isolated resets and stable same-tick finish order. |
| M2 Headless authority | Script loading, start, timeout and settlement. Restore a static-track race mid-session and compare subsequent events, lap times and ranking. Duplicate submissions produce one result. |
| M3 Direct racing | Finish on two machines, then test the eight-participant reference scale. Exercise incompatible resources, loss, reordering, duplicate inputs, disconnects and stale race messages. Verify that all clients receive the same result. |
| M4 Interactions | Introduce kart contact, dynamic tracks, items and teams in order. Test simultaneous contacts, contested pickups and a hit coinciding with a reset. Resolve each interaction once. |
| M5 Host scaling | Exercise reconnects, spectators, settlement recovery after crashes and room isolation. Use load tests to set single-node limits and determine when multi-process or multi-node room hosting is needed. |

### Capacity tests

Record hardware, build, track, kart count and network conditions with each
input log and test report.

- Target a 99th percentile physics time below 8 ms for one eight-kart room.
  Also record total step time and the count above 16 ms for rules, encoding and
  scheduling overhead.
- Test 50, 100 and 200 ms round trips with jitter at 0% and 5% loss. Record
  input-to-display latency, correction distance, bandwidth per driver and queue
  depth. Verify that drifts end, releases clear held controls, one-shot actions
  fire once and results agree.
- Run 100 consecutive races. Check that memory, entity counts and queues
  stabilize after returning to the room. Increase concurrent rooms and set host
  limits from missed step deadlines and memory budgets.
