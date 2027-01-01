# Shared Race World Architecture

**English** | [简体中文](multiplayer.zh-CN.md)

This document describes the proposed architecture and acceptance criteria for
multi-participant races. See [architecture](../architecture.md) for current
implementation and the [project roadmap](../roadmap.md) for technical priorities.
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

[NativeSession](../../crates/race-host/src/host/session.rs) exposes driving inputs
and observations. [PreparedRace](../../crates/race-host/src/lib.rs) reuses parsed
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
[local session protocol](../integration/session.md) for tools on the same machine.

## Simulation step

1. Map keyboard, controller, AI, replay and remote commands to a common input.
   Record target tick, sequence, held state, and ordered press and release
   edges. Preserve a tap when both edges occur within one tick.
2. Freeze accepted inputs at the step boundary. Bind drivers to connections
   and validate race ID, sequence, tick window and control ranges. On loss,
   retain held state briefly, then return to neutral. Discard expired commands
   and deduplicate one-shot actions by event ID.
3. Advance with the existing 16 ms step. Sample course mechanisms once and
   capture all active kart trails before moving any car. Apply each follower's
   own draft multiplier, advance vehicles, then resolve contacts and rules
   in stable order. Validate
   checkpoints and finishes against the same route history. Sort finishes by
   crossing time within the step; break exact ties by published starting slot.
4. Commit once and emit events keyed by race, tick and event ID. Record applied
   inputs, missing-input decisions and random seeds for replay. Retransmission
   and redraw do not advance the race again.

### Slipstream

Individual and team races share the [same draft rules](../../crates/rules/src/slipstream.rs)
in both speed and item rooms. A kart can follow a teammate or opponent.
A leader needs no draft ability. Each follower uses its own duration and
acceleration factor. The race checkpoint retains trail history and timers.
Resetting a car clears its slot. Restarting the race clears all slots.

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

In a direct race, the server normally allows 250 consecutive missing inputs.
An authenticated preparation request can protect a seat for up to 750 steps
from the first request, with a separate cap of 750 consecutive misses.
Each step is 16 ms. Loading, validation and transit all use this budget.
A repeated request cannot extend it. Admission alone does not reset the
missing count. The server must apply a new input. To check a gap in an
`.okr` recording, use the step numbers of the last and next `Received`
entries for that seat and subtract one from their difference.

A returning desktop driver validates the bound grid again while the GPU
loads the scene. The first live poll after the initial frame lets the client
connect. It can still send released controls before the driver accelerates.
For a recovery test, measure from the same last pre-disconnect input to
the first applied accelerator input, again subtracting one. Check movement
in the following frames.

## Delivery and acceptance

Run the [compatibility checks](../testing/compatibility.md) throughout, covering offline,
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

### Match agreement

Direct streams and datagrams use `[4,race_id,payload]`. Version 4 adds the
host countdown and optional settlement details. `Applied` retains the per-step
reconnect mask introduced in version 3. All peers must upgrade together. The `.okr`
recording format and in-memory input log stay at version 2. Use the current
verifier for recordings containing reconnect masks. Use the matching older
build to read version 1 recordings or settlement journals. No migration runs
when opening a file. Local best records and imported ghosts are separate.

The prepared race supplies [MatchRules](../../crates/race-host/src/match_rules.rs)
to logs, checkpoints, load acknowledgments, recordings and settlement.
For another client, serialize the entire typed `rules` object in declaration
order as compact UTF-8 JSON. Use decimal integers, explicit nulls for
disabled features, and arrays of 32 unsigned bytes for digests. Team IDs
follow sorted grid slots. Each team uses the same rank-to-points array.
Legacy equipment includes the resolved `pet_id` and `flying_pet_id` in that
order. Both keys are required, even when null. The vehicle digest covers the
resulting driving packet. Use a matching older build for recordings without
the flying pet field. Advance the relevant
component revision when changing algorithm behavior without changing data.
Package versions, UI, sound and rendering options are outside the rules.

For per-seat rooms, serialize `peers` first in `rules`. The primary seat
still uses the top-level kart, source, era and vehicle digest. Each entry
after the primary is an object in grid order with fields `kart`, `source`,
`era`, `vehicle` in that order. The source uses the same tagged encoding as
the primary and the vehicle is the resolved 32-byte driving digest for
that seat. A shared selection omits `peers` entirely. A per-seat list
always includes every secondary seat, even for identical loadouts.
Recompute each entry locally before admission and use full-grid baselines
for these rooms, including individual speed races.

All rooms with item rules use [revision 51](item-authority.md).
Revision 50 changed the start window. Only ordinary P3563 individual
and team item rooms change how the start boost works. Releasing Forward
during the start window no longer triggers a boost. Other rooms keep their
start behavior. Drivers, spectators, reconnects, checkpoints, OKR recordings
and settlement journals with item rules reject revisions 0–50. Races without
items keep their existing encoding.

Item revision 49 added [driver actions](item-authority.md) to the item view
on reliable baselines. The table fingerprint includes the boolean
`ordinary_p3563` (formerly `explicit_fly_actions`) immediately after the siren roll flag.

Item revision 48 included the ordinary siren resistance roll in the item
fingerprint. In P1141, P1243, P1616 and P2626 solo and team races, an
unprotected hit by siren 24 skips that roll. P872 and P3563 keep the roll for
nonzero kart IDs even when the receiver has no resistance row. Shielded siren
106 is unchanged.

In P872, P1141, P1243 and P1616 story races, NPCs cast cloud 0 through level
2 and cloud 1 above level 2. The first eligible crossing clears the cloud
without a screen effect. Level 0 disables NPC casts. P3563 uses 114 and 115.
These five packs match mission prize keys exactly, so only `Shield` grants a
shield. P2626 keeps its single Cloud2 profile.

Since item revision 47, opponents who have finished ahead of the caster have stayed
on the lightning target list while they remain in the standings. They receive
no warning or hit. If they are the only targets, the event is still `Cast`.

Since item revision 46, automatic targeting and the live grid HUD have used
the same ordering. The sources of the two integer progress keys
remain UNKNOWN. With only continuous distance, both keys tie and distance is
compared at single precision. The higher vehicle ID wins equal progress or
equal finish times. Verified results take precedence on the final board.
Lightning hits and blocks keep their original deadlines even if
an update skips the start of the effect.

Drivers, spectators and recordings must use matching rules.
Recordings and settlement journals with an item section must match
`rules.items.revision` even before a local race manifest is available.

Item revision 45 updated course placement, blast timing, slot locks, protection
expiry and item boost eligibility. It added barrier lookahead to the item
table fingerprint.

Item revision 44 changed automatic target selection, held locks, paired
launches and the timing of team effects. Automatic targeting uses vehicle IDs
to break ties in grid races. Physics revision 5 changes map mine rearming and the last
eligible landing recovery update.

Physics revision 8 uses the input time at launch, checks booster eligibility,
restarts the team slot lock on repeated upgrades and applies the catch-up
multiplier when the charger activates.

Physics revision 7 skips disabled slots when awarding a booster, uses the
fixed reverse boost duration with swapped controls and samples charging
surface contact once per frame. Prior records remain in separate directories.

Physics revision 6 changes launch input handling, drift and reverse rounding,
rail landing events, reverse lap crossings and course recovery. Revision 5
personal bests and tagged ghosts remain on disk and do not compete with
revision 6 runs.

Physics revision 3 adds multiplayer drafting. The required boolean
`kart_draft` follows `physics` and records the primary kart's draft capability.
Drivers and spectators must match the host's physics revision. Use a matching
earlier build for older recordings and settlement journals. Local bests and tagged ghosts use the same physics revision in
their competition identity. Earlier files remain in their own directories.

Compute `rules_digest = SHA256("openkart.match/1\0" || JSON(rules))` with
one trailing zero byte in the prefix. The [test vector](../../crates/direct/src/agreement_tests.rs)
has digest `f5d8ff5668eb6262f47bbbb48fcd6b4677ff708eb3009b4d44d8a5c810b6479f`.
Keep IDs as unsigned 64-bit integers throughout parsing and encoding.
The Python round trip uses race ID 9007199254740993 and participant ID
18446744073709551615. A JSON parser that converts numbers to binary64
will lose precision. Race and participant IDs are outside the rules digest.

For item races, concatenate the following bytes in order. Each domain
prefix includes one trailing zero. Nested SHA-256 values are 32 raw bytes.

- `layout = SHA256("openkart.layout/1\0" || xyz...)` uses the resolved
  boxes in index order. Encode each coordinate as little-endian binary64,
  preserving signed zero.
- `digest = SHA256("openkart.items/1\0" || layout || duration_ms || forward_accel || params || SHA256(tables))`.
  The two binary64 values are the effective **item** launch settings in
  little-endian order. `params` is compact JSON with integer values in field
  order `capacity`, `boost_ms`, `animal_ms`.
  `tables` is the exact UTF-8 output of
  [rules_fingerprint](../../crates/race-host/src/item_digest.rs), including
  draw, gear and motion data. Preserve the encoded float bytes.
  The [local P3563 test](../../crates/race-host/src/item_motion/tests.rs)
  recomputes both hashes in Python from the loaded data.

For per-seat item rooms, call the above digest `base`. Use seat 1 for
the launch values, parameters and scalar balloon in `base`. The tables
include every seat's kart bonuses (including its opening pool) and gear
in grid order. The transmitted item digest is
`SHA256("openkart.items.grid/1\0" || base || row_1 || ... || row_n)`.
Include the primary seat again. Each row is the two little-endian
binary64 launch values followed by compact UTF-8 JSON
`[params,balloon]` without separators between rows. Use the parameter
object in the order above. The balloon is either null or the integer
pair `[probability,effect]`. Use grid order throughout, even on a client
that projects its own seat first for display.

Reconstruct typed fields before hashing. Compare the full agreement against
local preparation, including roster, track, dynamic features, collision,
checkpoints, vehicle and room deadlines. A matching digest alone cannot
admit a client. Only holders of valid seat or spectator credentials get
field-level diagnostics. A malformed handshake or invalid invitation gets a
generic rejection. A rejected agreement does not rotate the token.

Native feeds expose the admitted manifest before delivering frames. The
renderer checks the track, loadout, team assignments and resolved box
coordinates. Solo input logs bind to a freshly prepared session even when
empty. Direct QUIC rooms support both local client data and open content.
Before connecting, the desktop checks each vehicle, course and rules against
the worker's local preparation in starting order, including spectator mode.

Item rooms require item tables. For karts with a supported starting skill,
the CN shop must declare the verified choices in order, the kart table must
identify one model, and its body must declare `defaultExceedType=1`.
Missing or inconsistent data fails preparation with the kart ID. A different
archive index by itself does not disable a verified opening skill. The v1
content format has no item tables.

### Implementation through M6

M0–M2 cover fixed-step inputs, a shared world for up to eight karts, gate order,
checkpoints and authoritative settlement. M3 and M5 add direct rooms, rotating
seat credentials, a read-only spectator, isolated room threads and a settlement
journal. The WAL can complete an intact pending result after restart. It cannot
restore a live race or its connections. Its SHA-256 detects corruption. Anyone
able to rewrite the whole journal can also replace the checksum.

M4 adds dynamic tracks and optional interactions. The `rules.contact = 3`
policy tests oriented boxes at the end of each step. For nonclassic physics,
even a separating overlap clears the drift tail. Use a matching older build
for revision 2 recordings and settlement journals. Only closing contacts
produce impulses and events. The grid accumulates linear and angular velocity
changes in slot order, leaving positions unchanged. A reset takes priority. Each pair emits
at most one contact per step. Item boxes resolve by box index, distance at the
end of the step and grid slot. The host reads box size and respawn time from
the pack, and slot capacity from the kart. An empty box list selects the
course markers. Press Ctrl to use an item. In ordinary P3563 rooms the
swap binding requires a card and cannot fire an item.
Story AI races and direct rooms share targeting, flight, defense and hit
rules. Direct rooms use the individual or team draw table. Reset, teleport,
finish and DNF exclude new hits. Teams score 10/8/6/5/4/3/2/1 in
finish order, zero for DNF. In item rooms the first finisher decides the
winning team regardless of points.

M6 carries these rules through [direct rooms](../../crates/direct/README.md),
spectating and settlement recovery. Peers compare dynamic and contact flags,
grid and team assignments, shared kart, character, protective gear, pet,
seed and ordered box digest. The standalone client uses version 4
datagrams, prediction and replay for a static individual race without
interactions or draft capability. Multiplayer rooms with a shared draft-capable
kart use full-grid baselines because local inputs cannot reconstruct other
cars' trails. Native windows request full ordered frames even in a default
room. Use matching builds for native windows and for optional rules. In these
cases drivers and spectators receive full ordered display baselines on the
first step, every third step, on admission and at settlement. A pair that
produces a contact event after a step without one also triggers a baseline.
All pairs share a single publication after the step's events. Regular updates
stay on schedule. The native view skips interpolation across an impact for
the involved karts and clears the local correction offset when hit. The event
itself never applies another impulse. Baselines include
DNF flags, ranks, scores, contacts, inventories, cooldowns, protection, live item stages, flight transforms
and recent sounds. Drivers also get input acknowledgments, their own held
controls and route samples. Drivers using grid prediction can receive the
whole grid's accepted commands. Spectators receive no input tape, held mask,
acknowledgments or prediction commands. Physical checkpoints stay on the host.
Default extended bots replace display state from baselines.

Individual and team races in both speed and item rooms use the same slipstream
output. The focus state and each native vehicle frame carry the force multiplier,
charging flag and burst indicator. Idle frames omit the field. On the trigger
step the multiplier rises before the indicator lights. At expiry the multiplier
returns to one while the indicator stays on for that step.

Drivers predicting from the start replay accepted inputs for the full grid.
Only the local car uses provisional speed and slipstream feedback. A new
baseline replaces that forecast. A gap in accepted inputs or a mismatch in
committed draft outputs disables prediction for the rest of the connection.
Rejoining drivers and spectators use the latest baseline directly. No trail
samples or timers cross the network.

In a desktop race with pack assets, each live kart has independent charge
and burst effects. The dashboard follows the burst indicator. The charge
sound loops and the burst starts a single clip. Direct clients take both
audio cues from the confirmed focus car to avoid retriggering a sound when
a prediction is corrected.

Gate, contact and item events precede each baseline in that order. IDs combine
the zero-based step and the within-step index in two 32-bit halves. A per-race
cursor suppresses duplicates and skips history covered by a reconnect baseline.
Final ranks, scores and step count must match the result and receipt.

### R0 input redundancy and first finish deadline

Direct rooms publish `first_finish_steps` in the agreement. The authority
processes gates before checking the deadline of 12,000 committed steps including
countdown. With no winner it settles all drivers as DNF through the usual WAL
path. A first finish on step 12,000 still opens the full 600-step window.
Use matching client and host builds. Read old WALs with the build that wrote them.

By default, extended drivers send inputs every 16 ms between baselines,
extrapolating at most two extra ticks. With interaction prediction enabled,
local pacing allows up to 64 steps beyond the latest baseline. The host still
rejects inputs more than 20 steps ahead of its own clock. Each datagram carries up to four recent steps. A redundant
copy must arrive before input freeze to recover a tap. The
[R0 checks](../../crates/direct/README.md#r0-regression-checks) deliberately drop the
first packet containing the tap. M7 measurements below predate this change.

### R1–R4 implementation boundaries

Ordinary solo, training and grid sessions share clock sampling, countdown,
gate collection and a single simulation revision per step. Direct rooms export
committed inputs and state digests for fresh-process verification separately
from settlement recovery.

The [native client](../../crates/direct/README.md) forwards controls and manual
resets to the room. The window draws all cars from one field update. Local
keyboard drivers collide with each other. Replay ghosts remain non-colliding.
Local multiplayer leaves solo bests and best ghosts untouched. The race waits
for both drivers or an explicit exit. Only direct rooms enforce the finish deadline.

Extended drivers present at the start can subscribe to all applied inputs.
A local replica confirms those steps in order, forecasts interactions using
pending local commands and held remote controls, then restores a checkpoint.
Speculative events stay local. Late joins and divergent replicas use
authoritative snapshots. Cross-platform determinism remains unverified.
See the [desktop and verification commands](../../crates/direct/README.md#keyboard-and-prediction).
See the [current Linux measurements](multiplayer.zh-CN.md#本轮收敛实测) for
the impaired QUIC matrix, virtual keyboard response and capacity limits.

### Eight-driver room capacity

The [Linux capacity check](../../crates/direct/README.md#room-capacity-on-linux)
starts a fresh process for each of three static and three dynamic trials.
It checks every room and the entire tier, including peak process RSS.
The first failing tier ends qualification. The lowest result across all
six trials sets the limit for this workload. Full dynamic races also
check the same time budgets, receipts and replay in separate processes.

An earlier static test with CPU affinity and a preloaded allocator
qualified one room. A two-driver dynamic race missed the work budget
on 4 of 2,876 steps. Neither result establishes capacity with defaults.
Before the memory layout changes, the default release qualified 16, 0
and 4 rooms on the static course and 0, 0 and 8 on the dynamic course.
Both minima were zero. See the [timings](multiplayer.zh-CN.md#八车房间容量).

The Linux server and capacity tests now use mimalloc. This increases
peak memory per room. The server also reserves input history, recording
and timing buffers for the configured race duration. With no overrides,
the initial static trials qualified 8, 8 and 8 rooms. Dynamic trials qualified
8, 8 and 2. That run qualified two eight-driver rooms on both courses. Counting
only tiers up to each course's three-trial minimum, there were no steps
over 16 ms of work and three late completions. In the last dynamic trial two of four rooms exceeded 16 ms
once each. A pooled count would have missed both failures.

Both full dynamic races finished with matching results and replays. The
two-driver race met both deadlines on all 2,920 steps. In 3,110 steps the
eight-driver race had one step over 16 ms (17.611 ms, 0.032%) and two late
completions (0.064%). Both rates meet the original 0.1% and 1% budgets.
Solo traces matched `c2c4a63` across 5,816 static and 3,304 dynamic frames.

The results apply to this host and loopback workload. Performance with
eight native windows and human play across machines remains unverified.
The M7 measurements below are historical.

### Pre-release regression checks

Against `d1c2879`, all 5,816 static and 3,304 dynamic solo frames matched.
For each course we alternated build order over 30 pairs. Median process CPU
time per loop rose from 19.42 to 20.71 µs on the static course and from
57.30 to 57.61 µs on the dynamic course. Each loop advances both a native
and a training session and reads observations. Timing excludes loading,
output and the first 256 steps. Median peak RSS rose by 58 and 36 KiB,
respectively. This test does not measure rendering.

The earlier two-room result varied on the same shared host. Two dynamic
two-driver runs exceeded 16 ms on 16 of 2,890 and 27 of 2,881 steps.
Delaying memory purges did not eliminate the misses. An independent
process once took 29.135 ms to read 128 scattered pages without running
the game. These observations cannot isolate the cause on the underlying host.

Release builds of `openkart-direct` use one code generation unit and
`opt-level = "s"`. This reduced the server's text size reported by `size`
from 11,056,603 to 10,839,507 bytes here. Physics and rendering retain
their previous compiler settings. Course columns give the qualifying room
counts in trial order. Full dynamic races show work misses, late completions
and total steps.

| Direct build | Static | Dynamic | Two drivers | Eight drivers |
| --- | --- | --- | --- | --- |
| Previous settings | 0, 1, 2 | 8, 4, 8 | 3 / 12 / 2,861 | 17 / 25 / 2,993 |
| Compact build | 4, 2, 8 | 4, 4, 8 | 3 / 4 / 2,856 | 2 / 4 / 3,207 |
| Same build, separate run | 4, 8, 8 | 2, 2, 4 | 0 / 0 / 2,862 | 0 / 0 / 2,965 |

The first compact two-driver race missed the work budget by one step.
Before the separate run we advised Linux that it could reclaim unused
debug and comparison build file caches. Both runs used all available CPUs
and default allocator settings. All drivers finished the separate races.
Replays matched and peak steps took 6.621 and 11.752 ms. We cannot attribute
the improvement to the build or cache state alone.

Across the 12 capacity trials of the compact build, the minima were
2 static and 2 dynamic rooms. **Plan for 2 eight-driver rooms on this
loopback host.** Tiers up to that common limit recorded 23,436 steps,
0 work misses and 5 late completions, at most 2 late in any one room.
Peak RSS reached 256,176 KiB. The 100-race test returned 100 receipts
and cleared all rooms, cars and queues. Eight-car physics P99 was 0.178 ms.
Retest on the deployment host because shared-machine latency varies.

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
| 50 ms | 0%, 5% | 33 | 1 | 2 |
| 100 ms | 0%, 5% | 33 | 1 | 2 |
| 200 ms | 0%, 5% | 37 | 1 | 2 |

The test driver uses the velocity in the received snapshot to adjust its
steering lookahead for the round trip. The TCP/UDP fixture delays input datagrams and ordered route feedback on the
simulation clock, with ±24 ms jitter rounded to 16 ms steps. Only input
datagrams are dropped. All six runs verified reordering, duplicates, a 28-step
disconnect and rejoin, drift exit, key release, one use and cast, contact and
item deduplication and identical race, rank and team receipts within each run.
This does not measure impaired QUIC congestion, two-machine latency or display
response. The M7 fixture did not enable client prediction for extended
races, so it recorded no correction distances.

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
