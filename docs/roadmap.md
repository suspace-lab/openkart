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
  and Python bindings.
- Running a race requires a local `Data` directory containing resources the
  user is authorized to use. Specify it with `--client`.

## Technical priorities

| Area | Work |
| --- | --- |
| Content | Define an open content format and verify that an independently authored track can be loaded. |
| Input and replay | Record inputs with stable tick and event order, reproduce races from those records, and verify replay results. Sampled telemetry may aggregate steps and is not a race record. |
| Shared race world | Advance multiple participants in one world and clock. Define deterministic event ordering and a single result authority. |
| Interfaces | Preserve documented CLI, session, Rust, C and Python contracts. |

## Compatibility

Desktop, headless and training sessions use the same race progression. Training
and FFI builds omit desktop dependencies. Changes to public interfaces should
preserve supported calls, data layouts and existing configuration, profile,
recording and replay formats.
