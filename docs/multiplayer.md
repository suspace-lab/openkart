# Shared Race World Architecture

**English** | [简体中文](multiplayer.zh-CN.md)

This document describes the proposed architecture and acceptance criteria for
multi-participant races. See [architecture](architecture.md) for current
implementation and the [project roadmap](roadmap.md) for technical priorities.
The design targets below are followed by implementation notes and M7 measurements.

## Race model

Each race has one world, one clock and one authoritative result. An offline
process or online server advances that world through the same Rust simulation
and rules. The initial reference scenario is a headless race on one static
track with two to eight independently controlled participants.

The baseline uses a common kart setup and individual scoring. It includes
drifting, boost collection and use, resets, and track collisions. Karts pass through one another in this scenario. Contact is opt-in.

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

Direct rooms use Quinn over QUIC. Use reliable streams for room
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

Training checkpoints cover static scenes. A time-trial `WorldSession` can save
and restore a committed step in the same world, including moving surfaces,
scene transforms, animated events, obstacles and ForceZone clocks. The direct
collision digest also covers the dynamic track graph and admission features.
Other map objects and story mode remain out of scope. Reconnecting participants and spectators start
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

### Implementation through M6

M0–M2 cover fixed-step inputs, a shared world for up to eight karts, gate order,
checkpoints and authoritative settlement. M3 and M5 add direct rooms, rotating
seat credentials, a read-only spectator, isolated room threads and a settlement
journal. The WAL can complete an intact pending result after restart. It cannot
restore a live race or its connections. Its SHA-256 detects corruption. Anyone
able to rewrite the whole journal can also replace the checksum.

M4 adds dynamic tracks and optional interactions. Contact uses swept kart
bounds and accumulates pair corrections before applying them in grid order.
A reset takes priority. Separation cannot add a gate crossing. Each pair emits
at most one contact per step. Item boxes resolve by box index, distance at the
end of the step and grid slot, with radius 2 and a 125-step cooldown. A
`SWAP_SLOT` press can use the single slot starting on the next step. Shields
last 125 steps and stop one hit. Rockets target the leading opponent, halve
velocity after 16 steps and give 16 steps of protection on impact. Reset,
teleport, finish and DNF exclude new hits. Teams score 10/8/6/5/4/3/2/1 in
finish order, zero for DNF. Best rank then lower team ID break ties.

M6 carries these rules through [direct rooms](../crates/direct/README.md),
spectating and settlement recovery. Peers compare dynamic and contact flags,
grid and team assignments, seed and ordered box digest. The default static
individual race retains v1 datagrams, local prediction and replay. With any
extension enabled, use matching builds. Drivers and spectators receive full
ordered display baselines on the first step, every third step, on admission and
at settlement. They include input acknowledgments, DNF flags, ranks, scores,
contacts, inventories, cooldowns, protection and projectiles. Drivers also get
held controls and route samples. Physical checkpoints stay on the host.
Extended clients replace display state without local physics rollback.

Gate, contact and item events precede each baseline in that order. IDs combine
the zero-based step and the within-step index in two 32-bit halves. A per-race
cursor suppresses duplicates and skips history covered by a reconnect baseline.
Final ranks, scores and step count must match the result and receipt.

### R0 input redundancy and first finish deadline

Direct rooms publish `first_finish_steps` in the agreement. The authority
processes gates before checking the deadline of 12,000 committed steps including
countdown. With no winner it settles all drivers as DNF through the usual WAL
path. A first finish on step 12,000 still opens the full 600-step window.
Use matching client and host builds. Old WALs without this field remain readable.

Extended drivers send inputs every 16 ms between baselines, extrapolating at
most two ticks. Each datagram carries up to four recent steps. A redundant
copy must arrive before input freeze to recover a tap. The
[R0 checks](../crates/direct/README.md#r0-回归检查) deliberately drop the
first packet containing the tap. M7 measurements below predate this change.

### M7 loopback measurements

Apple M5, 24 GiB, macOS, rustc 1.98.1, `--release --locked -p openkart-direct`,
P3563 `original/Data`. Separate QUIC processes ran `desert_I01` with contact,
seed 683, alternating teams and one spectator. No loss or delay was injected.
The box was at (539.3, 30.2, −638.59) for eight karts and X = 535.3 for two.
The host also ran other tests. These are individual runs.

| Karts | Steps | Host P50/P95/P99/max (µs) | >16 ms / late | Queue P50/P95/max | TX/RX (B/s) |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 2 | 2947 | 212/359/549/1343 | 0/0 | 0/1/3 | 54808/7903 |
| 8 | 2983 | 553/851/1180/2511 | 0/0 | 0/2/9 | 308371/33271 |

| Seat | TX/RX (B/s) |
| --- | ---: |
| 1 | 35053/4173 |
| 2 | 34835/3990 |
| 3 | 34863/4012 |
| 4 | 34845/3993 |
| 5 | 34840/3986 |
| 6 | 34854/3996 |
| 7 | 34847/3995 |
| 8 | 34849/4001 |
| Spectator | 29385/1126 |

The seat breakdown is for eight karts. Rates divide Quinn UDP bytes, including
replaced connections, by simulated seconds. The step includes polling, simulation,
snapshot construction and enqueueing. Async serialization, I/O, sleeping and
final WAL sync are outside it. Late counts steps ending past their scheduled
16 ms deadline. Queue depth samples the largest pending reliable channel at
step end (64 messages per link). It excludes in-flight writes and Quinn buffers.

The eight-kart run finished with all eight ranked. Driver 1 was killed and
rejoined. The spectator joined mid-race and reconnected. Shared snapshots,
RaceId, ranks, team scores and recovery from both complete and pending WALs
agreed. Altered scores were rejected. Other runs saw bots miss the 600-step
finish window with inputs still arriving. The test checks the deadline and
recent input for such DNFs. Bot finish order varies with timing. In two repeats, driver 1
missed the finish window. Host P99 was 1,238 and 1,263 µs, with aggregate
TX/RX of 317071/32716 and 316860/32764 B/s. Neither run missed a step deadline.

| Two-kart M6 fixture RTT | UDP loss | Contact IDs per run | Casts per run | Ranked per run |
| --- | --- | ---: | ---: | ---: |
| 50 ms | 0%, 5% | 21 | 1 | 2 |
| 100 ms | 0%, 5% | 23 | 1 | 2 |
| 200 ms | 0%, 5% | 26 | 1 | 2 |

The TCP/UDP fixture delays input datagrams and ordered route feedback on the
simulation clock, with ±24 ms jitter rounded to 16 ms steps. Only input
datagrams are dropped. All six runs verified reordering, duplicates, a 28-step
disconnect and rejoin, drift exit, key release, one swap and cast, contact and
item deduplication and identical race, rank and team receipts within each run.
This does not measure impaired QUIC congestion, two-machine latency or display
response. Extended races have no client replay correction distance.

The macOS lifecycle test ran 50 consecutive real-time rooms in one process
(about six minutes). Each rebuilt Quinn endpoints, credentials, a two-kart
`village_R01` room, spectator, runtimes and WAL. Both drivers stopped at DNF
after 439 steps without inputs. Each reopened WAL held one verified receipt.
The idle samples include the descriptor used to enumerate `/dev/fd`.

| Round | RSS KiB | FD | Threads | Rooms | Karts | Queued | Receipts to date |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 10 | 88032 | 4 | 2 | 0 | 0 | 0 | 10 |
| 20 | 88032 | 4 | 2 | 0 | 0 | 0 | 20 |
| 30 | 88032 | 4 | 2 | 0 | 0 | 0 | 30 |
| 40 | 88032 | 4 | 2 | 0 | 0 | 0 | 40 |
| 50 | 88032 | 4 | 2 | 0 | 0 | 0 | 50 |

Room and car counts returned to zero after each join. Peer reliable queues
drained. Counts and RSS showed no sustained growth over this interval.
The separate M5 in-memory test still covers 100 races. Run serially because
RSS includes other tests in the same process. Neither workload establishes
a production room limit or tests recovery of a live world after a host crash.
