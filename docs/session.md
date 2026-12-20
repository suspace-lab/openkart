# Local race events

[简体中文](session.zh-CN.md) · [Python example](../examples/session.py)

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
`observationComplete`, `observationReason` (null, `queueFull` or `engineRead`)
and cumulative `coalescedSteps` (ordinary samples skipped by timing or backlog).
`summaryWritten=false` with a successful race outcome indicates failed stdout
delivery. Check the exit code and records before retrying.

| Event | Meaning |
|---|---|
| `hello` | Pipe ready before pack loading. Includes the contract, selected `scope`, `capabilities`, `driveSchema` and `clock`. Headless uses `fixed` with `tickMs`, a window uses `desktop` |
| `started` | First advance of an episode, including countdown |
| `paused`, `resumed` | Pause transitions clear held controls |
| `reset` | Manual checkpoint reset accepted in the same episode |
| `retry` | Successful restart increments the episode before this event, clears state and allows another `started` |
| `step` | Driving data below, drive scope only |
| `finished` | Episode finished. The window can still show results or allow retry |
| `previewUnavailable` | Optional preview disconnected or failed. Event delivery continues |
| `unavailable` | Sampling failed or the queue overflowed. Observation stops and play continues |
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
