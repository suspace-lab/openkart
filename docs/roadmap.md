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
  and Python bindings. See [supported interfaces](public-api.md).
- Specify the local `Data` directory with `--client`; see the
  [README](../README.md).

## Technical priorities

| Area | Work |
| --- | --- |
| Input and replay | Record inputs with stable tick and event order, reproduce races from those records, and verify replay results. Sampled telemetry may aggregate steps and is not a race record. |
| Shared race world | Advance multiple participants in one world and clock. Define deterministic event ordering and a single result authority. See [Shared race world architecture](multiplayer.md). |
| Interfaces | Preserve documented CLI, session, Rust, C and Python contracts. See [compatibility checks](p00-checks.md). |

## Architecture convergence

M0–M7 document existing implementations and experiments. The following stages are ordered by dependency. Record the commands, revision, environment and results for each stage and run the [compatibility checks](p00-checks.md).

| Stage | Gap | Acceptance criteria |
| --- | --- | --- |
| R0 Input and settlement | Extended clients and fault tests resend differently. A host timeout can bypass settlement. | Share four steps of input history between the sender and fault tests. Drop the first tap packet. A redundant copy arriving before its step triggers exactly one cast despite duplicates, reordering and stale packets. Cover 50/100/200 ms RTT × 0/5% loss. The authority marks all DNF if nobody finishes in time and preserves the full finish window for a late winner. Retries and WAL reopen yield one receipt. |
| R1 Shared progression | Solo and grid commits use separate paths. | Run ordinary solo races as one-entry worlds. Compare countdown, taps, resets, gates, finishes and delivery retries step by step across desktop, headless and training through one commit path. Preserve existing calls and record formats. |
| R2 Authority replay | In-memory logs and settlement WAL cannot independently reconstruct a race. | Export a versioned manifest, seeds, effective inputs and missing-input decisions. Replay eight cars with contacts, items, teams and disconnects in a fresh process. Compare events, ranks and results step by step and reject mismatched resources or altered records. |
| R3 Desktop multiplayer | Snapshot following and loopback bots leave human response unverified. | Finish a two-machine QUIC race with keyboard or gamepad. Verify cars, camera, HUD, audio and receipts. Cover eight cars, reconnect, spectators and prediction correction with interactions. Repeat the R0 matrix on impaired QUIC links and report input-to-display latency, correction distance, bandwidth and queue depth. |
| R4 Continuous validation | Default tests skip key regressions and target capacity is unknown. | Run synthetic fixtures in default CI and real assets in an isolated job covering recording, eight cars, faults and recovery. Report skips. Run 100 races and scale concurrent rooms per the [capacity plan](multiplayer.md). Verify eight-car physics P99 < 8 ms and set a node limit from missed deadlines and memory budgets. |

**R0 passed local regression checks.** See [commands and coverage](../crates/direct/README.md#r0-回归检查). R1–R4 remain planned.

Open content formats and independently authored tracks are deferred to a separate project.

## Compatibility

Desktop, headless and training sessions use the same race progression. Training
and FFI builds omit desktop dependencies. Changes to public interfaces should
preserve supported calls, data layouts and existing configuration, profile,
recording and replay formats. See [interface compatibility](public-api.md) and
the [compatibility checks](p00-checks.md).
