# Local race events

[简体中文](session.zh-CN.md) · [Python example](../../examples/session.py)

For a live image, use the separate [GPU preview](preview.md) with or without this event pipe.

A launcher can start the packaged executable with a dedicated pipe for one
race process. The game only writes to this pipe. There is no listener, attach
operation, in-process plugin or network service. Plain `run` creates no stream.

## Quick start

Probe the offline `eventStream` descriptor. Fall back to plain `run` if the
query fails, the field is missing or the version is incompatible. Substitute
your own environment variables. The example uses Python 3.9+ and its standard library.

```sh
openkart schema --command session --json
python3 examples/session.py "$OPENKART" --config "$CONFIG" --events-scope lifecycle
python3 examples/session.py "$OPENKART" --client "$PACK" --region "$REGION" \
  --track "$TRACK" --kart "$KART" --character "$CHARACTER" --headless --ticks 400
```

Remove `--headless --ticks 400` for a window. Import `watch(binary, args, on_event)`
to receive events in your own callback. The example concurrently drains both
standard streams and events, isolates the record directory, and defaults to
`--records off`. It uses a temporary config unless given `--config`. Pass
`--records local --records-dir DIR` for explicit storage. A callback or protocol
failure is reported separately from the child exit code. The default timeout
is six hours. Timeout leaves the game running. Lifecycle needs only the session
major version. Drive also requires a compatible driving schema.

| Use case | Interface | Scope |
|---|---|---|
| Catalog, config and profile operations | `api` | One JSON result per invocation, existing revision checks |
| Race state | `session --events-scope lifecycle` | Lifecycle only, skips driver and route queries |
| Dashboard or analysis | `session --events-scope drive` (default) | Also publishes controls, observations and interval counts |
| Exact stepping and parallel training | `openkart-rl` | Caller drives headless environments with batches and snapshots |

## Pipe contract

1. Create an anonymous pipe per child. Launch `openkart session --events-v1 PIPE [run options]`.
   Pass a decimal writable descriptor of at least 3 on Unix or the decimal inherited
   write HANDLE on Windows. Allowlist inheritance. Keep the endpoint separate from
   files, standard streams and their duplicates.
2. Close the parent's writer immediately. Drain UTF-8 JSON Lines and any redirected
   stdout and stderr concurrently. Race options, configuration, records, summary
   JSON, diagnostics and exit codes follow `run`. Use null stdin to disable prompts.
3. Verify the initial `hello`, versions, child PID and sequence. Ignore unknown
   events and fields within a supported major version. Missing `end`, partial lines
   or sequence gaps mean incomplete observation. Check the process exit status
   and summary for the race result.

Every record includes `schema=openkart.session/1`, `type`, `sessionId` (child PID
scoped to this launch), `seq` (consecutive from zero) and host-stamped `episode` (initially zero) and `simMs`.
Both retry paths reset the episode counters. `end.hostCalls` counts driving
calls, including the initial frame and same-time input. `episodeAdvances`
counts increases in simulation time after the initial frame. A one-tick
headless race reports one call and zero advances at 0 ms. Finish animations
do not count. The simulation clock may continue across retries.

`end` gets the last episode independently of the sample queue. Check
`observationComplete`, `observationReason` (null, `engineRead` or `lifecycleOverflow`)
and cumulative `coalescedSteps` (ordinary samples skipped by timing or backlog).
`summaryWritten=false` with a successful race outcome indicates failed stdout
delivery. Check the exit code and records before retrying.
The lifecycle queue holds 1,024 transitions independently of samples.
Overflow evicts the oldest queued transition and increments `end.lifecycleGaps`.
The final observation is marked incomplete. `settled.raceMetadata` includes
the current equipment and `performanceModified` even with records off.

| Event | Meaning |
|---|---|
| `hello` | Pipe ready before pack loading. Includes the contract, selected `scope`, `capabilities`, `driveSchema` and `clock`. Headless uses `fixed` with `tickMs`, a window uses `desktop` |
| `ready` | Loaded race, effective era, speed, mode, laps, record policy and capabilities |
| `started` | First advance of an episode, including countdown |
| `paused`, `resumed` | Pause transitions clear held controls |
| `reset` | Manual checkpoint reset accepted in the same episode |
| `retry` | Successful restart increments the episode before this event, clears state and allows another `started` |
| `step` | Driving data below, drive scope only |
| `finished` | Episode finished. The window can still show results or allow retry |
| `settled` | One save decision per finished episode, even with records disabled |
| `resultsReady` | Desktop presentation and music allow retry or dismissal |
| `previewUnavailable` | Optional preview disconnected or failed. Event delivery continues |
| `unavailable` | Drive sampling failed. Lifecycle events and play continue |
| `end` | Final `outcome` is `finished`, `quit`, `tickLimit` or `error` |

Invalid arguments or endpoints can fail before any event. Loading errors can go
directly from `hello` to `end`. Keep callbacks fast and move rendering off the
reader thread. A bounded queue coalesces ordinary samples under load, preserving
interval counts. The normal interval is 50 ms of simulation time. Final steps
and reset actions can arrive sooner. A separate writer has up to 200 ms to
drain on shutdown. Stalls, disconnects or crashes can lose the tail.

## Shared driving model

The runtime defines `openkart.drive/1`. Each `step` includes the following fields.

- `simMs` is the host simulation clock. Split retries by `episode`. Use
  `elapsedMs` and `finishMs` for race timing.
- `actionMask` reports held logical controls submitted to the host at sample
  time. Bits 0–7 represent forward, brake, left, right, drift, boost, instant
  boost and swap. A tap between samples can be missed.
- `observation` covers pose, velocity, body axes, speed, lap, section, distance,
  slots, gauge, boost state, contact, wrong way, finish, drift, cumulative crashes,
  phase, elapsed time and reset. Each `ahead` entry in `aheadDistances` order is
  a displacement along right, up and forward, or `null` for a route gap.
- `status` counts `advanced`, `collisions` and `driftStarts` since the previous
  delivered sample. `ticks` counts time-advancing calls in this episode with the
  first frame as origin. Desktop intervals can vary. `terminated` (finish)
  takes precedence over `truncated` (limit). `finishMs` is null until finish.

The example's `raw_row(hello, step)` uses the declared field order to recover
48 observation and 7 status floats in the raw RL layout. Use RL stepping for
exact traces. This stream accepts no commands and provides no pixels, shared
textures, asset exports or replay writes. Future extensions need their own
capability and version checks. Existing subscribers gain no new permissions.

## Settlement and optional telemetry

A successful launch reports `ready` before `started`. Group by episode.
`finished` precedes `settled`, whose `eligibility` reflects race rules.
Check `saveAttempted`, `recordSaved`, `ghostSaved`, `newRecord`, `reasonCode`
and `finishMs` separately. A ghost can fail after a successful PB write.
On desktop wait for `resultsReady: true` before a post-finish retry or
dismissal. A completed headless race sets this on `settled` itself.
A quit, restart before finish or tick limit has no new settlement.

```sh
python3 examples/session.py "$OPENKART" --config "$CONFIG" --events-scope lifecycle \
  --events-extra hud --events-extra edges --events-extra wheels --events-hz wheels=30
openkart schema --protocol openkart.wheels/1 --json
```

`hello.topics` lists actual subscriptions, versions, stability, simulation
timebase and Hz limits. The outer schema stays `openkart.session/1`. Extra
events carry `topicSchema`. Select each topic once. Only selected HUD and
wheels accept a rate, 1–60 Hz, default 20. Unknown or duplicate requests fail.
Lines include LF in the 16384 byte limit. Ignore unknown output fields.

- Stable `openkart.hud/1` uses the projected lifecycle and driver feedback.
  Phase, countdown step and small boost changes produce immediate snapshots.
  Interpolate `countdownRemainingMs` against `simMs` only while running.
  Unknown anchors, best lap or readiness are null. `gaugeFull` is a receipt.
- Stable `openkart.edges/1` batches applied logical changes by host advance.
  Each batch holds up to 32 edges. Read them in `edgeSeq` order, even at
  identical times. Clear entries carry `clearReason`. Use `inputSource`,
  final `heldMask` and cumulative lost edge count `gaps` to resynchronize.
- Experimental `openkart.wheels/1` uses driver-relative frontLeft, frontRight,
  rearLeft and rearRight. Missing samples are null. Airborne wheels have
  `contact: false` and null measurements. Compression is a 0–1 ratio, delta
  is per physics update and rate is ratio per second using `deltaTimeMs`.
  Normals and contact points use world axes and native units. Tilt is the
  normal's angle from +Y in degrees. Drift duration and remaining boost use ms.

Lifecycle has dedicated storage. Each ordinary HUD and wheels lane keeps the
latest value. HUD transitions and edge batches each retain 32 entries. The
writer budgets 512 KiB per wall second for ordinary extra samples. Read
`coalescedHud`, `coalescedWheels`, `edgeGaps` and `throttledSamples` at end.

## Desktop control and input

The [Unix example](../../examples/session_control.py) starts a window, taps the
throttle, pauses and exits. Run `python3 examples/session_control.py "$OPENKART" --config "$CONFIG"`.
The event pipe stays one-way. Pass `--control-v1 ENDPOINT` with events, then
optionally `--input-v1 ENDPOINT` for exclusive external driving. For [hosted races](viewers.md) both channels are mandatory. Viewers reject driving input. Use distinct inherited decimal descriptors for unnamed
blocking Unix stream socket pairs, or decimal client handles for private local
Windows duplex message pipes. On Windows restrict the ACL to the current
user, reject remote clients and send one line per message. Never reuse standard
streams, preview ACKs or event handles. Allowlist inherited handles and close
the child's endpoints in the parent.

Both experimental channels use UTF-8 JSONL up to 4096 bytes including LF.
Drain them independently. Match each channel's hello `launchId` to the
event hello and include the token in every request. Use integers through
2⁵³−1. Unknown input fields, operations and major versions are rejected.
Inspect `schema --protocol openkart.control/1` and `openkart.input/1` for
examples. Replace `fromHello` with the actual token.

```json
{"schema":"openkart.control/1","launchId":"fromHello","id":1,"episode":0,"op":"heartbeat"}
{"schema":"openkart.input/1","launchId":"fromHello","inputSeq":1,"episode":0,"focusEpoch":1,"timeMs":0,"event":{"kind":"focusGained","heldMask":0}}
```

Send a heartbeat every 250 ms from launch, including loading and pause. Use
increasing positive command IDs. The last 64 results replay for identical
requests, including a retry after the episode changed. An expired ID, ID
conflict or stale episode fails. Responses report `applied`, `code`, `id`,
`episode`, `state`, `simMs`, `generation` and `resultsReady`. The 32-command
queue returns `busy` before application. Pause and resume are target states.
Reset requests a checkpoint during racing, retry starts another episode,
leave quits an active race, dismiss accepts completed results and exit closes
the session. EOF on either channel or one second without control heartbeat
revokes ownership, clears input and pauses for local takeover. There is no
reconnect. Loss of the event reader alone leaves control intact.

Use consecutive positive `inputSeq` across episodes and nondecreasing relative
`timeMs`. Start a new focus epoch with an empty mask. Submit `logicalAction`
with a drive bit name or `keyCode` with a canonical bound key, each with a
boolean `down`. The game stamps changes on its own clock. Feedback covers
a batch through `appliedThrough` at `appliedSimMs`. Pointer events supply
normalized top-left `x`, `y`, `inside` and current preview `generation` (zero
without preview). Send `button: "left"` and `down` together for clicks.
Release outside the image too. A gap, stale generation, invalid input,
256-entry overflow, `focusLost`, `releaseAll`, pause or retry clears pending
and held input. Regain focus with a higher epoch and fresh presses.

Control defaults to `--records off`. Explicit `--records local` preserves race
eligibility checks and records `host`, `inputSource` and `controlUsed` in
results and saved metadata. Use `--records-dir` for separate storage.
