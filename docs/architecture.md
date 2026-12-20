# Architecture

OpenKart is a Cargo workspace containing ten crates that separate archive
decoding, resource parsing, simulation, game rules, replay, native UI, GPU
rendering, runtime orchestration, and the command-line front end. Every crate is
Rust; there is no browser engine, script runtime, or web server. The dependency
direction is deliberately one-way so pure compute layers stay testable without a
window, GPU, or external game assets.

## Workspace layering

```text
applications        openkart-cli
                          │
runtime             openkart-runtime
                    ├── openkart-renderer ──┬── openkart-native-ui
                    │                       ├── openkart-rules
                    │                       ├── openkart-simulation
                    │                       ├── openkart-replay
                    │                       ├── openkart-resources
                    │                       └── openkart-archive
                    ├── openkart-resources
                    ├── openkart-simulation
                    └── openkart-archive

pure compute        openkart-native-ui
                    openkart-simulation
                    openkart-rules ── openkart-replay ── openkart-simulation
                                      └── openkart-resources
                                          └── openkart-archive
                    openkart-replay   ── openkart-archive
                                      └── openkart-resources
                    openkart-resources ── openkart-archive
                    openkart-archive  (no internal dependencies)
```

### Crate responsibilities

| Crate | Package | Responsibility | Key dependencies |
| --- | --- | --- | --- |
| `crates/archive` | `openkart-archive` | Read-only `aaa.pk` pack index, mount table, RHO/RHO5 archive decoding, hashing, compression, and virtual file system ownership. | `serde`, `flate2`, `ruzstd`, `md5`, `sha2` |
| `crates/resources` | `openkart-resources` | Raw resource decoding, XML and binary-XML parsers, asset graphs, image codecs, track admission/summary, road geometry, and vehicle parameter tables. | `openkart-archive` |
| `crates/native-ui` | `openkart-native-ui` | Native UI tree, layout solver, text layout, CSS color parsing, quad encoding, authored bitmap-font rasterization, widget bindings, paint compute, dialog/dialect presentation. | `bevy_ecs`, `serde`, `serde_json` |
| `crates/simulation` | `openkart-simulation` | Fixed-step kart dynamics (2 ms substeps), road/collision queries, driving camera, scene math, practice/infinite-drift state. | `bevy_ecs` (optional), `serde_json` (optional) |
| `crates/rules` | `openkart-rules` | Pure compute race-rule, item-authority, special-slot, ability, AI, ghost, and lesson modules (note: the native runtime currently enables `time-attack` and `infinite-boost` and rejects team/item/speed-solo/bokbulbok modes as unimplemented). | `openkart-replay`, `openkart-resources`, `openkart-simulation`, `bevy_ecs` |
| `crates/replay` | `openkart-replay` | KSV replay decoding, ghost trajectories, timelines, scale handling, and presentation sampling. | `openkart-archive`, `openkart-resources`, `openkart-simulation` |
| `crates/renderer` | `openkart-renderer` | Bevy 0.17.3 application, native wgpu 26 render graph, track/actor bake, texture residency, skinning, HUD/UI composition, frame capture, device recovery. | all compute crates, `bevy`, `wgpu`, `naga`, `bytemuck`, `png` |
| `crates/runtime` | `openkart-runtime` | Fixed-step race session, local-pack discovery and selector resolution, native winit window/input loop, deterministic headless runner, screenshot capture, local best-ghost store and KSV ghost playback. | `openkart-archive`, `openkart-resources`, `openkart-simulation`, `openkart-renderer`, `openkart-replay`, `winit`, `pollster` |
| `crates/cli` | `openkart-cli` | The `openkart` binary: argument parsing, YAML config lifecycle, local-pack listing, selector resolution, and starting desktop or headless runs. | `openkart-runtime`, `clap`, `serde_yaml`, `serde_json` |

The crates form four layers:

1. **Pack and resource foundation**: `archive` reads the user's local `Data`
   directory without modifying it; `resources` turns raw archive entries into
   typed asset graphs and parameters.
2. **Pure compute**: `simulation` advances physics with fixed-step math,
   `rules` owns race and item authority, `replay` samples timelines and ghosts,
   and `native-ui` computes layout/paint trees. These crates need no GPU and
   run on synthetic fixtures.
3. **Render composition**: `renderer` binds compute state to a Bevy App and a
   native wgpu render graph, including asset residency, shader compilation, and
   frame capture.
4. **Orchestration and front end**: `runtime` owns the race lifecycle and host
   services; `cli` is the process entry point and configuration layer.

### Feature flags

- `openkart-simulation` exposes `bevy-ecs`, `app-world`, and `test-fixtures`
  features. Production runs use explicit ECS owners through `app-world`;
  fixture builds use `test-fixtures`.
- `openkart-rules` exposes `test-fixtures` for fixture-driven tests.
- `openkart-renderer` exposes an optional `diagnostics` feature that enables
  Bevy trace spans and `tracing`. Normal release artifacts carry no subscriber.

## Race execution flow

```text
openkart process
  └── clap parses CLI args
        └── config resolution (--config / OPENKART_CONFIG / ~/.openkart/config.yaml)
              └── CLI > config.yaml > built-in defaults
                    ├── openkart list:
                    │     Catalog::load(client)  (scan aaa.pk + mounts, read-only)
                    │     live ID + localized display-name discovery
                    └── openkart run:
                          Catalog::load(client)
                          resolve track / kart / character selectors
                          Race::load(client, track, kart, character, laps)
                            ├── parse track + model resources
                            ├── compile course geometry (laps)
                            └── SimSession::new(...)
                          ├── --headless → run_headless(ticks)
                          └── desktop → winit window + BevyRenderer
                                └── print JSON Summary to stdout
```

- **Discovery is always live.** No asset IDs or localized names are stored in
  the repository. `Catalog::load` scans the local pack and reads localized
  string/item tables from that same pack when present; otherwise names fall back
  to IDs.
- **Laps come from the track asset.** `Race::load` receives an optional CLI
  override; otherwise the lap count is taken from the track data (fallback `3`).
- **Headless and desktop share one simulation.** Headless mode advances
  deterministically in 16 ms driving ticks, while desktop mode drives the same
  session via a wall-clock accumulator draining fixed 2 ms physics substeps
  (capped at 100 ms per frame while retaining backlog). Both paths emit the same
  `Summary` fields as JSON.
- **Desktop input** is translated from W3C `KeyboardEvent.code` names through
  the configured control profile in `crates/runtime`, with built-in defaults for
  arrow keys, Shift, Ctrl, and R.

## Simulation model

The physics simulation advances in fixed 2 ms substeps. Headless runs step
deterministically at 16 ms per driving tick after a 187-tick countdown (with
`--ticks` counting all ticks including the countdown), applying full throttle
and exiting on route finish or tick limit. Desktop runs drive the same engine
from a real wall-clock accumulator (`SimulationClock`) that drains whole 2 ms
substeps up to 100 ms per frame while retaining catch-up backlog and exposing a
continuous render clock for animation interpolation. The desktop presents the finish motion, audio cue, and
results for five seconds after the first finish frame. Escape, Enter, or Space
dismisses the presentation earlier.

The native runtime currently supports `time-attack` and `infinite-boost` modes,
`--ghost off`, `--ghost best` (local best store under
`~/.openkart/ghosts/<pack-layout>/<track>/<speed>/<laps>/<mode>/best.ksv`, overridable with
`--records-dir` or `OPENKART_GHOST_DIR`), explicit `--ghost <PATH.ksv>` playback,
`video.antialiasing` set to `off`, `fxaa` (single-pass FXAA), or `smaa` (SMAA 1x Medium
with luma edges, analytic crossing-edge coverage, and dominant-axis blending), and
native desktop audio configured through `audio.*`. Unimplemented features
(`speed-solo`, `speed-team`, `item-solo`, `item-team`, bokbulbok/item rules) are
explicitly rejected at configuration and launch time.

Race bootstrap passes the resolved vehicle's collision balances and supported
draft parameters to the native driving owners. The legacy Web kart-pair
consumer uses the ordinary balance when the charger value is 1, even during
charger activation. Draft stays at 1 until a true peer trail triggers a burst.
P2626 and P3563 each have a follow classifier, timer, and force calculation.
P2626 also checks the vehicle's `draftTick` independently when charging the
speed gauge. The desktop time trial still uses playback-only
KSV ghosts. Live peer supply for contact and tailwind is part of multiplayer.

Determinism is treated as an invariant rather than an implementation detail:

- Numeric intermediates round explicitly at the f32 boundary where the wire
  format and collision thresholds require it, so contact ordering and
  trajectories stay stable across platforms.
- Collision, road query, and vehicle code keep typed wire inputs and explicit
  call frames; no wall-clock time or host scheduler enters the simulation step.
- Tests compare synthetic fixture vectors instead of running against an external
  game pack. Renderer and rules fixtures use neutral profile names
  (`classic-*`, `standard-*`, `modern-*`) rather than legacy patch numbers.

## Native wgpu rendering pipeline

OpenKart renders directly through Bevy 0.17.3 and wgpu 26.0.1. There is no
canvas, browser compositor, or JavaScript bridge in the pipeline.

### Device and surface bootstrap

1. **Backend selection**: the desktop device creates a wgpu `Instance` with
   `wgpu::Backends::METAL | wgpu::Backends::DX12 | wgpu::Backends::VULKAN`.
   This produces Metal on macOS, Direct3D 12 (or Vulkan) on Windows, and Vulkan
   on Linux.
2. **Adapter and surface**: the runtime owns a native winit window and passes a
   `wgpu::SurfaceTarget`; the renderer requests a high-performance adapter
   compatible with that surface.
3. **Surface configuration**: the surface must expose an `Rgba8Unorm` or
   `Bgra8Unorm` format, render-attachment usage, and `Fifo` presentation. Extents
   must be non-zero and at most 4096 pixels per axis. With `desired_maximum_frame_latency`
   set to 1, the renderer validates the configured surface inside a wgpu error
   scope before use.
4. **Device health**: `DeviceHealth` records device-loss callbacks and the first
   uncaptured error (bounded to 2048 characters). Errors are fatal across
   preparation and submission stages; a lost device is replaced and old
   callbacks cannot poison the replacement generation.

### Bevy / RenderApp integration

`BevyRenderer` owns the Bevy `App` with its Main World and `RenderApp`.
`ManualRenderPlugin` installs Bevy's `RenderPlugin` with the production
device/queue, then releases the manual bootstrap copy during cleanup so the
initial device, queue, adapter, and instance are not retained after context
loss. One process owns one module lifetime; a second concurrent Bevy App is
rejected before Bevy's process-global bind-group-layout initialization can
conflict.

### Render graph and single submission owner

- Bevy's `RenderGraph` runner is the single submission owner. The production
  native scene graph observes execution and validates receipts; it never
  submits a second command buffer or uploads a duplicate scene.
- The graph encodes **world** passes, **HUD** passes, **special** effect passes,
  and per-view **offscreen** passes. Views are tracked with typed acceptance
  tokens so a frame cannot acknowledge stale or duplicate work.
- Optional FXAA and UI composition nodes operate on shared render targets. The
  surface copy/blit is a graph node, not a separate submission path.
- GPU resource publication uses a journal and retirement protocol:
  textures, meshes, and scene assets are created in a resource arena, published
  under a generation, and retired only after the frame that last used them is
  accepted.
- Shader sources are WGSL and GLSL; GLSL is converted/validated through `naga`,
  and runtime shader compilation diagnostics are retained with the device
  health record. A small canonical zlib C helper is built via `cc` for
  deterministic compressed-resource output.

### Scene, actors, and HUD

- **Track/scene**: decoded track resources are compiled into simulation course
  geometry and a renderable scene graph; textures are uploaded once and leased
  by resident scene assets.
- **Actors**: kart and character models support rigid meshes and skinned
  meshes, morph targets, wheel/animation owners, item outlines, and particle
  effects. Animation state is advanced from simulation time, not wall clock.
- **HUD and native UI**: `openkart-native-ui` owns dialect/template include
  expansion, CSS color parsing, quad encoding, authored bitmap-font
  rasterization, layout, text rows, widget presentation, and paint trees.
  `crates/runtime`'s HUD host stays a thin resource-marshaling layer, and the
  renderer encodes the resulting quads into HUD/view passes.
- **Audio**: `crates/runtime/src/host/audio.rs` resolves track BGM and authored
  race cues from the local pack (`sound_/bgm`, `sound_/fx/kart`,
  `sound_/fx/etc`, `sound_/fx/road`) and drives BGM, engine pitch/gain,
  drift, boost activation, collision, countdown, lap/finish, and
  speed-modulated road loops through `rodio` on the default OS output device.
  `--headless` runs, `--screenshot` captures, muted configurations, and systems
  without an output device degrade cleanly to an inert engine. Shared audio
  presentation math stays in `crates/renderer/src/race/{audio,spatial_audio}.rs`.

### Frame capture and diagnostics

`openkart run ... --screenshot <PATH>` captures the first native GPU frame to a
new PNG in an existing directory, prints diagnostics to stderr, and exits.
The public capture path ignores fixture scripts. To run the opt-in motion and
effects tests, enable the CLI's `capture-fixtures` Cargo feature. Those tests use
a dedicated fixture entry with records disabled. The optional
`diagnostics` Cargo feature compiles trace spans for debugging only; release
builds remain free of a tracing subscriber.

## Configuration and input architecture

- The CLI resolves the config path (`--config` > `OPENKART_CONFIG` >
  `~/.openkart/config.yaml`) and merges values as CLI > YAML > defaults.
- `ConfigFile` is deserialized with serde and defaults applied per field, so
  partial YAML files remain valid.
- Control profiles map the seven racing actions (`accelerate`, `brake`, `left`,
  `right`, `drift`, `boost`, `reset`) to one or more key names. Key names accept
  W3C UI Events `KeyboardEvent.code` values plus case-insensitive short aliases
  and side-agnostic modifiers (`Shift`, `Ctrl`, `Alt`). The runtime translates
  pressed physical keys into simulation control inputs each tick.

## Testing and cleanliness boundaries

- Unit and integration tests live beside the crates and run on synthetic
  fixtures; no game pack is required for `cargo test --workspace`.
- Renderer and rules fixtures are neutral, self-describing JSON profiles.
  Fixture names avoid legacy patch numbers so documentation and test assets stay
  neutral.
- `tools/audit-cleanliness.py` scans repository text for offset chains, stale
  rewrite vocabulary, private identifiers, and CJK characters in non-test
  production Rust. `--strict` makes any finding fail the gate.
- By design, the repository contains no third-party game titles, publishers,
  official download links, or hardcoded asset-name tables. Documentation refers
  to a user-supplied local asset directory (`--client <Data>`) under the BYOA
  boundary.

See [docs/development.md](development.md) for build, test, and CI commands, and
[docs/cli-reference.md](cli-reference.md) for the user-facing interface.
