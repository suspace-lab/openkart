# Direct races

**English** | [简体中文](README.zh-CN.md)

Use `openkart run --connect` to drive or watch in the native 3D window.
`direct-server` runs the race and settles the results. The separate
`direct-client` command drives automatically by default, which lets you test
a two-car room on one machine.

Use a trusted LAN. The loopback address `127.0.0.1` only works on one machine.
For an item room, every player and spectator needs the same `--rules FILE`
as the host. Check this file and the seed if admission rejects `rules.items`.
Run `direct-server --help` and `direct-client --help` for argument order.
When using `--rounds`, close the previous window and join again with a fresh
invitation and verified PIN within the new round's 120-second loading period.

## Content v1 rooms

On Unix, host 2–8 drivers and one spectator using local loose or packed
collections. See the [content room commands](../../docs/content-v1/interfaces.md#direct-rooms-and-recording).
Use explicit track, kart and character IDs. The track supplies laps and
starting slots. Put `--rules FILE` before the source arguments on each
machine to choose per-seat karts and characters, contact or teams. The v1
schema has no item tables or equipment catalog.
The private invitations and server fingerprint below work the same way.

After a drift, `MINI READY` signals that you can release and press the
throttle again for a small boost. The native window predicts this cue
for your kart during live play. A rejoining driver and a spectator see
the latest authoritative cue for the car they follow. Use the same build
on each machine. Older servers omit this cue.

## Quick start

Use the same build, track and locally installed P3563 data on every machine.
The native window requires a server that supports full driver frames. Rooms
use the CN region, standard speed, one lap and the host’s race rules.
Replace `YOUR_TRACK` with an exact track ID. Leave vehicle, equipment, local record, ghost, story and
lap options unset. Two-machine testing with human drivers is still pending.

New release builds put `direct-server` beside the native runner. Keep both
files together. Run `openkart play` and press `4` for LAN.

- **1 · Quick speed** and **2 · Quick items** open two-driver rooms with kart
  contact enabled. Confirm the host's LAN
  address and pick a track. You join seat 1 automatically. Send the entire
  `OK1-` line privately to the second driver. Closing the window in the
  lobby cancels the room. After the start, the server saves the result and replay.
- **3 · Join by code** takes one paste. The client gets the address, track,
  rules and seat invitation and verifies the server certificate automatically.
- **4 · Repeat** repeats the last successful action. Each race gets fresh codes.
- **5 · Custom server** sets rules, driver count, rounds and an optional
  directory. Set `"contact": true` in the rules file to enable kart contact in
  speed or item races. Set it to `false` or omit it to disable contact.
  Share one code per driver. To drive, use your own code in a second terminal.
- **6 · Join by file** keeps the manual file and PIN workflow for spectators
  and hosts that only issue files.

Menu rooms use each driver's active local profile for the kart, character,
tuning, pets and cosmetics. A Free Race preset is optional and has no effect
on the room. Explicit room fields take precedence. The race window loads
after all drivers join. A reconnect keeps the agreed equipment. Only the race
selection is shared with peers, spectators and replays. Profile files and
paths stay local. Use matching builds. Players can select a profile with
`--profile FILE` or skip it with `--no-profile`.

For manual hosting, add `--player-defaults` after any
`--rules FILE` and before the room code options to enable this behavior.

Use a trusted LAN. Check the suggested private IP, especially with a VPN or
multiple network adapters. Loopback is local only. Allow TCP for encrypted
invitations and UDP for gameplay on the same port. A code grants access to
one seat. Never publish it. The server stops distributing invitations at
race start. The guest uses a private temporary directory for ticket rotation.

With `direct-server`, put `--room-codes` after any `--rules FILE` and before
seat profiles or rounds. For two drivers, `--guest-code` issues only seat 2.
The manual file distribution and PIN instructions below apply to file joins.

The menu and server accept `~/` and `\~/` for the invitation directory.
Missing parents are created. Existing rooms are never overwritten.
For a single room, omit the last directory argument to generate a fresh
path under `~/.openkart/rooms/`. The server prints it as `invites=`.
Remove or change an explicit directory before reusing a host command.
Keep printed commands and invitations private.

Older releases may only have the runner. Build missing programs and the
automatic driver `direct-client` from the matching source revision.
The following commands also build the native runner from the repository root.
Set the data path and use an isolated record directory in each terminal.

```sh
cargo build --locked -p openkart-direct -p openkart-cli --bins
export OPENKART_TEST_P3563_DATA=/path/to/original/Data
export OPENKART_GHOST_DIR="$(mktemp -d)"
```

Start the server in one terminal. Use a fresh path for the invitation directory
on each run. The server creates it and waits up to 120 seconds for all drivers.

```sh
umask 077
target/debug/direct-server 127.0.0.1:4555 2 YOUR_TRACK "$OPENKART_TEST_P3563_DATA" /tmp/kart-room
```

Verify the server's printed SHA-256 certificate fingerprint over a trusted
channel. Set `PIN` to the 64 hexadecimal characters following `pin=` in
each client terminal. Start the first driver in a second terminal.

```sh
export PIN='replace-with-verified-fingerprint'
target/debug/openkart run --client "$OPENKART_TEST_P3563_DATA" --track YOUR_TRACK \
  --connect 127.0.0.1:4555 --invite /tmp/kart-room/1.json --pin "$PIN"
```

Start another native window using `2.json`, or fill that seat with the
automatic driver in a third terminal.

```sh
target/debug/direct-client 127.0.0.1:4555 YOUR_TRACK "$OPENKART_TEST_P3563_DATA" /tmp/kart-room/2.json "$PIN"
```

A spectator can join with `watch.json` and the same native command.
With P3563, spectators start at a fixed camera overlooking the grid and cannot drive.
Press 1–8 to follow a race position, or numpad +/− for the next or previous
position. By default the camera follows that place through overtakes. Press
Space to stay with the same driver or return to following the place.
Hold Shift while selecting to cut immediately. Press 0 to return to the grid
camera. A room admits 2–8 drivers
and one spectator. With the default native controls, press Ctrl to use a held item.
In P3563 item races and team speed races, S and right Alt request a swap.
Local profiles have no swap cards. Losing focus releases
the controls while the race continues. The driver window title reports that
driver’s team, held item and final team scores when applicable.

In ordinary P3563 speed races, drivers can press I during the race to cycle
between full, compact and hidden instruments when the pack enables this option.
A driving binding on I takes priority. In team races the board also shows
instant acceleration gauges for teammates whose karts support this display.

With P3563, the native window lists drivers in race order on the left.
The host sets `riders[].nickname` in grid order or `rider.nickname` for
a shared name. When that name is missing or blank, the host can supply a
profile for the seat. Without a nickname from either source the display uses
`Player 1`, `Player 2`, etc. Overtaking never changes that number. Drivers with
the same name keep separate rows. Driver and spectator invitations carry
the roster across reconnects. Retired drivers drop out of the list.
Use the backquote key to toggle overhead names. Team markers stay visible.
The server receipt determines final places.

### Results and leaving a room

In team races the rank badges show team 1 in red and team 2 in blue.
Riders play their finish gesture when they cross the line. On receipt of the
final results, P3563 shows the race-over banner followed by two pages
over the 3D podium. The top three finishers or the winning team appear
with their karts.
The first lists places, names and times. Retired drivers have an `x` in
the rank column. Drivers see their own row highlighted. Spectators have
no personal row. Red vs. blue speed races show individual points and
rolling team totals, blue on the left and red on the right. The other
modes show kart names when available. The second
page lists riders individually or by team and shows the winning team
when there is one. In team item races the first finisher decides the win.
An unfinished teammate of the last live leader also plays the finish
gesture in that mode and keeps their DNF.

Use matching protocol v4 clients and servers. The host may set a `guild` per
rider and add `"awards":[{"rp":35,"lucci":100},{"rp":20,"lucci":75}]` to
the room rules to specify base RP and Lucci by final place. Both values are optional.
Each rider’s card scales the supplied values once at settlement, rounding down
and capping each amount at 4294967295.
These labels do not credit accounts. The direct server leaves perfect wins
unspecified.

The window closes after the second page. The sequence takes about 18
seconds and can take longer at low frame rates. Press Esc to leave once
the results arrive. Use the next invitation to join another round.

P3563 shows a waiting message in the game and the ready count in the
title bar. After nine seconds the message shows the remaining lobby time.
Spectators can leave the ready screen directly with Esc. During a race,
press Esc or close the window to ask to leave. Click a button
or use Enter to confirm and Esc to cancel. Driving inputs are released
while the room keeps running. If the connection ends without a receipt,
click OK or press Esc to dismiss the notice. Rerun with the latest invitation
within the reconnect window below.

### Nicknames from profiles

The host can give `direct-server` one local profile per seat. Use a seat
number starting at 1. Put each `--seat-profile SEAT FILE` after `--rules FILE`
if present and before `--rounds` or the room arguments. Every room in the
command uses the same assignments, so each selected seat must exist in all
of them.

A remote driver can send just the desired nickname. For example, save this
as `guest.json` on the host and keep the driver's full profile private.

```json
{"format":"openkart.profile/1","nickname":"Nova"}
```

To use your own existing profile for seat 1 and the guest name for seat 2,
start the server with a fresh invitation directory.

```sh
target/debug/direct-server --seat-profile 1 my-profile.json --seat-profile 2 guest.json \
  127.0.0.1:4555 2 desert_I01 "$OPENKART_TEST_P3563_DATA" /tmp/kart-named-room
```

The host reads the nickname once at startup. All invited drivers and
spectators can see the resulting names. Vehicle and equipment selections
still come from room rules. Profile paths and imported nicknames stay out
of the recording and settlement journal. Clients do not upload profiles.

### Lobby readiness and consecutive races

The host and clients report `ready=1/2` when one of two invited drivers has
finished loading and joined. The native title bar shows the count while waiting
for the others. Spectators can watch the count. Countdown starts when all
driving seats are ready.

Run several races in succession on the same track and address with `--rounds`.
Use a fresh series directory. Place `--rounds` after any `--rules` and
`--seat-profile` options.

```sh
target/debug/direct-server --rounds 2 127.0.0.1:4555 2 YOUR_TRACK "$OPENKART_TEST_P3563_DATA" /tmp/kart-series
```

The host announces the first invitations in `round-1`. After settlement and
recording, it opens `round-2` at the same address and prints the new `pin=` and
invitation directory. Each round has its own `results.wal` and `race.okr`.
To move to the next round, close the previous race window, obtain your new
invitation privately, verify the new fingerprint on a trusted channel and
rerun the join command with those two values. Joining the fresh room is the
ready action. A loading timeout ends the series and preserves completed rounds.

`python3 crates/direct/tests/content_process.py --series` checks two rounds with
automatic drivers and a spectator, separate credentials and recordings.

### Invitations and reconnects

Use a trusted LAN only. For LAN play, bind the server to the host's LAN
address, permit the selected UDP port on the trusted network and use that
address on each client. Send only the assigned invitation file privately.
Invitations grant access to a seat. Never publish the directory or commit
its contents. A predicting driver can receive other drivers' accepted inputs.
Spectators see the race, inventories and effects. They receive no driver input
history, held mask, input acknowledgments or prediction commands.
A valid invitation allows [field-specific mismatch reports](../../docs/engine/multiplayer.md#match-agreement).
A failed rules check leaves the invitation unchanged.

Each successful connection rotates the secret in the invitation. Keep the
file in a writable directory. Reconnect with the same command and updated
file. Restart promptly. A racing driver normally retires after more than
250 consecutive missing inputs (about four seconds). A client restarting
with its current driver invitation contacts the pinned host before loading.
The request must reach the host before retirement. Once acknowledged,
the seat can miss up to 750 consecutive inputs (about 12 seconds total),
also capped at 750 steps from the first request. Repeating the request
cannot extend it. If you see `Reconnect preparation window expired`,
the client still tries normal admission. The host may still accept it
if the previous connection kept sending inputs until recently.
The host keeps simulating, releases held controls as
usual and keeps the race deadlines. The client still needs to pass the
full agreement check and resume input before the window closes.

A returning native driver prepares the bound grid independently during
graphics loading. The first live poll after the initial frame allows the
connection handshake. Closing during preparation leaves the invitation
unchanged. When testing recovery, count from the last input used by the
server to the first applied driving command. A released mask alone only
establishes that the input stream resumed.

Preparation neither takes over the seat nor rotates the invitation.
Spectator credentials and old secrets cannot request it. If the server
replies `Driver marked DNF` to the current invitation, that seat cannot
resume this race. The invitation stays unchanged. If a connection
failed before the new secret was saved, the server can accept
the previous one once within a short recovery window. Invitations expire
when the server exits.

### Optional rules

Use the same `--rules FILE` on the server and **every** client, including
spectators. For the server and automatic driver this option must come first.
For the native runner, append it to `openkart run`. An example for two
drivers follows. It uses the course’s own item boxes.

```json
{"contact":true,"teams":[1,2],"items":{"seed":683}}
```

The fields are optional. A default room runs individual scoring without
car contact or items. Teams follow grid order. Setting `items.seed` turns on
pickups with the individual or team draw table. Omit `items.boxes` or pass
`[]` to use the course markers. To override them, pass an array of up to
4096 world coordinates `[x,y,z]`. Courses without markers need an override.
All participants must agree on the rules and use a build supporting the same
item simulation. Native players and spectators receive active effects, recent
cues and slot contents with each authoritative snapshot. See [the full rules example](README.zh-CN.md#动态赛道接触道具和组队).

| Four-driver rules | Race | How to win |
| --- | --- | --- |
| `{}` | Individual speed | Finish first |
| `{"teams":[1,1,2,2]}` | Team speed | Score the most points. Best finish breaks ties. |
| `{"items":{"seed":683}}` | Individual item | Finish first |
| `{"teams":[1,1,2,2],"items":{"seed":683}}` | Team item | The first finisher wins for their team. |

Both speed modes adjust drag and steering based on the gap to the leader.
In team speed, drifting fills a shared gauge. When it fills, normal boosts
already held by teammates turn into team boosts after a brief slot lock.
When nobody finishes, no team wins. All multiplayer rooms use full-field snapshots.

### Karts and equipment

A room can select a different kart, character, goggles, headband, balloon, pet and flying pet by adding
`rider` to the same rules file. For example, this individual item race gives
everyone a `waveX`, whose P3563 CN item table converts water bombs into snow bombs.

```json
{"items":{"seed":938},"rider":{"kart":"waveX","character":"brodi","goggleId":251,"headBandId":55,"balloonId":1,"petId":87,"flyingPetId":1}}
```

To assign different loadouts, replace `rider` with `riders`. List one object
per driving seat in invitation order, starting with seat 1. Spectators need no entry. Supply the same ordered list to every participant.
For example, these two drivers have different pets and only seat 1 has a flying pet.

```json
{"teams":[1,2],"items":{"seed":42},"riders":[{"nickname":"Snow","kart":"DolphintubeXUN","petId":87,"flyingPetId":1},{"nickname":"Nova","kart":"waveX","character":"brodi","petId":178}]}
```

All seven fields are optional in each entry. Use `{}` for a default seat. The defaults are `dragonSaberX`, `bazzi` and no
equipment. Use exact asset IDs for `kart` and `character`, and
numeric ItemTable IDs for the equipment. To find them, run `openkart list karts`,
`openkart list characters`, `openkart list equipment --category goggle`, `--category headBand`,
`--category balloon`, `--category pet` or `--category flyingPet` with the same client and CN region. Each seat uses
the room selection, including after reconnects and during recording verification.
The native window ignores saved loadouts and rejects individual overrides.
A different selection fails the room agreement check.

With `petId`, drivers and spectators see an ordinary pet on each equipped rider.
Each pet jumps onto its own rider's head during the countdown. Rejoining
after the start places it directly on the head. Simultaneous jumps use
the focused rider’s sound only.

`flyingPetId` selects a flying pet for the specified rider. Each peer loads its
performance adjustments from the pack. All participants, including spectators,
must agree on the pet ID and the resulting vehicle parameters. Update all
participants together. The pack's `inGameFlyingPetVisible` switch controls
rendering for every driver in solo races, rooms and spectator views. If the entry
is absent, flying pets are hidden by default. Only in that case, set
`OPENKART_SHOW_FLYING_PET=1` to show them locally or `0` to hide them.
Visibility has no effect on equipment or vehicle performance.

## Keyboard and prediction

Native drivers receive the complete field at the start, every three
committed steps, on reconnect and at settlement. A new kart impact also
sends the field on that step. Simultaneous impacts share one update.
Consecutive impacts between the same pair keep the regular cadence.
A driver present from the start can forecast local motion from accepted
commands and pending controls. After a history gap, the client can use
the latest authoritative frames. The window uses the same car poses, camera and HUD as local driving.
Forecasts cannot award a finish or change the room's results. Frame updates
use additional bandwidth. Diagnostic client measurements do not establish
capacity for a room full of native windows.

The optional [Python/SDL overhead view](../../examples/direct_desktop.py)
is a diagnostic tool. It reads `direct-client --drive` output and forwards
key masks. The keyboard diagnostic reports `key=` for local changes and
`accepted=` when the server accepts a command with key edges. This catches taps
between display samples. `--display` exposes the same observations for an automatic driver.
Install Python 3.11+ and `pygame-ce==2.5.6` to use this tool. Native play
requires neither. See [diagnostic commands](README.zh-CN.md#键盘驾驶和预测).

## Recording and replay

After settlement, the server saves the accepted inputs, missing-input
decisions, agreed settings, step digests and final results in `race.okr`.
Share that file only if permitted. It contains driver inputs. The SHA-256
checksum detects corruption and does not establish authorship.
Use matching resources and binaries to verify the recording independently.
The current recording format is 2. Use the corresponding older build for
version 1 recordings and journals lacking structured rules.

Protocol v4 and recording format v2 have independent versions. Verification and
journal recovery also check the physics revision (8) and the revisions of enabled
rules for contact (3), items (51) and teams (2). Keep the original files and use
the matching build and assets for older revisions. Recovery checks finishes in
step order, then by crossing time within a step, retaining published ranks on
exact ties. Invalid crossing intervals prevent recovery from appending a commit marker.

```sh
target/debug/direct-server --verify /tmp/kart-room/race.okr "$OPENKART_TEST_P3563_DATA"
target/debug/direct-server --recover /tmp/kart-room/results.wal
```

If either command reports `Incompatible rules.items.revision`, use the build
that wrote the file. Recovery checks all entries before adding any missing
commit marker, so one older item record also blocks a mixed journal. For an
isolated check with saved single-race P3563 rooms, run
`python3 crates/direct/tests/item_revision.py ROOM_50 ROOM_49` from the repository
root using the data environment variable above. It works on temporary copies.

The second command recovers completed and pending settlement records,
including writing valid missing commit markers. Recovery does not resume
simulation or network connections. A crash may leave only the journal.

## Four-mode pack checks

Use the P3563 environment variables above and run from the repository root.
Each loopback race starts a server, four automatic drivers and a spectator.
Team rooms pair seats 1 and 3 against 2 and 4. The checks cover contact,
shared snapshots, places, winners, receipts, replay and journal recovery.
Item races also check WaterFly pickup, cast, warning, hit and recovery.
The test script uses `--mode` to generate the room rules.

```sh
cargo build --locked -p openkart-direct --bins
for mode in speed-solo speed-team item-solo item-team
do
  python3 crates/direct/tests/process.py 4 --mode "$mode" || exit 1
done
```

## R0 regression checks

The room allows 12,000 steps including countdown for a first finish.
A winner on the last allowed step still opens the full 600-step window
(9.6 seconds) for other drivers. Unfinished drivers are marked DNF.

```sh
cargo test --locked -p openkart-direct --lib r0_follow
cargo test --release --locked -p openkart-direct --lib -- room::native:: --include-ignored --test-threads=1
cargo build --release --locked -p openkart-direct --bins
python3 crates/direct/tests/process.py 2 --release --m6
python3 crates/direct/tests/process.py 8 --release --slow-rejoin --dnf
```

The first test uses synthetic input. The other checks require the local
data and isolated paths above and permission to use loopback UDP. The
native tests use the Rust client interface without opening a window.
The process test runs separate clients, reconnects a driver, checks
spectating, and verifies the recording and journal. On POSIX,
`--slow-rejoin` suspends the restarting client for 5.2 seconds after
acknowledgment and checks the replay for protected neutral steps.
`--dnf` interrupts a different driver without preparation. The test removes
temporary invites during cleanup. Treat a forcibly interrupted run's directory as
private. For the broader test matrix, see [verification details](README.zh-CN.md#隔离验收).

## Room capacity on Linux

Set the local data path as in [Quick start](#quick-start). On an idle
host, run `bash tools/verify-direct.sh --capacity` with the default
allocator, scheduler and release profile. Leave CPU affinity unchanged.
The Linux server and its test process use mimalloc. It can request
transparent huge pages when available. The client and desktop executable
keep the system allocator. No kernel changes or environment overrides are
required. The script runs each course three times in fresh processes.

| Course | Clients and rules |
| --- | --- |
| `village_R01` | Eight drivers in an individual speed race with ordered world snapshots. |
| `desert_I01` | Eight drivers with contact, items and two teams. Each receives ordered world snapshots, route samples and the final standings. |

Each trial starts with one room and doubles up to 32. Clients send inputs
over QUIC on loopback and stop before step 400. The test checks input
acknowledgements and all eight settlement receipts. These short races end
by timeout. Run `bash tools/verify-direct.sh` for the full suite, including
separate processes through the finish and recording verification. It requires
Python 3.11+, `pygame-ce==2.5.6`, NumPy and the
[Linux desktop build dependencies](../../docs/development.md#prerequisites)
for the item layout test. The two- and eight-driver
`process.py` runs use `--release --m6 --check-deadlines` to enforce the same
timing budgets on full dynamic races. Without `--check-deadlines`, the
process script reports timing without enforcing the budgets.

Peak RSS must stay at or below 1 GiB. At most 0.1% of steps may take over
16 ms of work and at most 1% may finish past their scheduled deadline.
Both time limits apply to every room as well as the whole tier. A failure
blocks qualification at higher tiers. If peak RSS exceeds 512 MiB the
test stops before doubling. The Linux peak includes loading, clients and
settlement. `max_room_over` and `max_room_late` show the worst room counts.
The CPU estimate from `ps` can round to zero on short runs.

At settlement, `peak_step` identifies the slowest step (zero-based).
The four timings in microseconds cover connections and input, authority
advance, world capture and recording, then preparing and queuing messages.
Phase timings round independently. The budget uses the full step duration.

For each course the lowest qualifying count across three runs is reported
as `minimum_rooms`. Both must meet `OPENKART_MIN_ROOMS`, which defaults to
one. A zero target runs diagnostics only. Treat changes to the allocator,
CPU affinity or build settings as separate experiments.
See [measurements and scope](../../docs/engine/multiplayer.zh-CN.md#八车房间容量).
