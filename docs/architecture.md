# Architecture

OpenKart is a Cargo workspace with 18 crates that separate archive
decoding, resource parsing, simulation, game rules, replay, native UI, GPU
rendering, runtime orchestration, and the command-line front end. Every crate is
Rust; the native application does not embed a browser engine, script runtime, or
web server. `race-engine` also contains experimental wasm Canvas, WebGL, and
Web GPU backend branches. The dependency direction is deliberately one-way so
pure compute layers stay testable without a window, GPU, or external game assets.

## Workspace layering

Direct internal dependencies from Cargo manifests, excluding dev dependencies.
Names omit the common `openkart-` prefix. See the [compatibility checks](testing/compatibility.md)
for build isolation and the [roadmap](roadmap.md) for proposed changes.

```text
cli          -> runtime, direct, content
content-tools -> content, archive
content      -> archive
direct       -> race-host, content
rl-ffi       -> rl
rl           -> race-host
runtime      -> race-host (desktop)
renderer     -> race-engine (desktop)
race-host    -> race-core, rules, archive, content, native-ui, race-hud, resources, race-engine, replay, simulation
race-engine  -> race-core, replay, archive, resources, race-hud, native-ui, rules, simulation
race-core    -> resources, rules, simulation
race-hud     -> native-ui
rules        -> replay, resources, simulation
replay       -> archive, resources, simulation
resources    -> archive
simulation   -> (none)
native-ui    -> (none)
archive      -> (none)
```

### Crate responsibilities

| Crate | Package | Responsibility | Key dependencies |
| --- | --- | --- | --- |
| `crates/archive` | `openkart-archive` | Read-only `aaa.pk` pack index, mount table, RHO/RHO5 archive decoding, hashing, compression, and virtual file system ownership. | `serde`, `flate2`, `ruzstd`, `md5`, `sha2` |
| `crates/content` | `openkart-content` | Bounded loose and packed loading, course and vehicle compilation, gameplay identity. | `openkart-archive`, `sha2` |
| `crates/content-tools` | `openkart-content-tools` | Offline content packing and verification. | `openkart-content`, `openkart-archive` |
| `crates/resources` | `openkart-resources` | Raw resource decoding, XML and binary-XML parsers, asset graphs, image codecs, track admission/summary, road geometry, and vehicle parameter tables. | `openkart-archive` |
| `crates/native-ui` | `openkart-native-ui` | Native UI tree, layout solver, text layout, CSS color parsing, quad encoding, authored bitmap-font rasterization, widget bindings, paint compute, dialog/dialect presentation. | `bevy_ecs`, `serde`, `serde_json` |
| `crates/race-hud` | `openkart-race-hud` | Race HUD layout, gauges, item slots and minimap. | `openkart-native-ui` |
| `crates/simulation` | `openkart-simulation` | Fixed-step kart dynamics (2 ms substeps), road/collision queries, driving camera, scene math, practice/infinite-drift state. | `bevy_ecs` (optional), `serde_json` (optional) |
| `crates/rules` | `openkart-rules` | Pure compute race-rule, item-authority, special-slot, ability, AI, ghost, and lesson modules (the standard CLI race selector enables `time-attack` and `infinite-boost` and rejects team/item/speed-solo/bokbulbok modes as unimplemented; story and direct-room item flows are separate). | `openkart-replay`, `openkart-resources`, `openkart-simulation`, `bevy_ecs` |
| `crates/replay` | `openkart-replay` | KSV replay decoding, ghost trajectories, timelines, scale handling, and presentation sampling. | `openkart-archive`, `openkart-resources`, `openkart-simulation` |
| `crates/race-core` | `openkart-race-core` | Frame validation, delivery, resource registry and CPU scene compilation. | ECS, resources, rules, simulation |
| `crates/race-engine` | `openkart-race-engine` | Race world, lifecycle, animation callbacks and headless driver. Desktop adds Bevy rendering, actor preparation, capture and recovery. | Race core, Bevy, optional wgpu |
| `crates/race-host` | `openkart-race-host` | Pack loading, race sessions, observations and rollout. Desktop adds windows, audio devices and preview. | Race engine, optional winit and rodio |
| `crates/renderer` | `openkart-renderer` | Existing renderer API and preview example. | Race engine with desktop enabled |
| `crates/runtime` | `openkart-runtime` | Existing desktop and headless API. | Race host with desktop enabled |
| `crates/direct` | `openkart-direct` | QUIC rooms, content loading, native client feeds, automated drivers, spectators and durable result receipts. | `openkart-race-host`, `openkart-content`, Quinn, Tokio |
| `crates/cli` | `openkart-cli` | The `openkart` binary: argument parsing, YAML config lifecycle, local-pack listing, selector resolution, and starting desktop or headless runs. | `openkart-runtime`, `openkart-direct`, `clap`, `serde_yaml`, `serde_json` |
| `crates/rl` | `openkart-rl` | Training environments, snapshots and batch stepping. | `openkart-race-host` |
| `crates/rl-ffi` | `openkart-rl-ffi` | C ABI and Python bindings for training. | `openkart-rl` |

The crates form four layers:

1. **Pack and resource foundation**: `archive` reads the user's local `Data`
   directory without modifying it; `resources` turns raw archive entries into
   typed asset graphs and parameters.
2. **Pure compute**: `simulation` advances physics with fixed-step math,
   `rules` owns race and item authority, `replay` samples timelines and ghosts,
   and `native-ui` and `race-hud` compute layout and paint data. These crates need no GPU and
   run on synthetic fixtures.
3. **Race execution and rendering** — `race-core` validates frames and compiles
   scenes. `race-engine` owns the running world. Its desktop feature adds Bevy
   rendering and GPU resources.
4. **Orchestration and front ends** — `race-host` loads races and manages
   sessions. Training uses it directly. The CLI uses `runtime`, which enables
   desktop support. The FFI exposes training to C and Python.

### Race preparation and authority

For a desktop race, the CLI resolves the drivers and grid before opening
the window. For example, `--local-player` needs a second starting slot.
On reconnect, the CLI checks the roster and invitation seat before asking
the room to hold that seat during loading. The host uses `RaceBuild`
internally to assemble a race. A `PreparedRace` pairs the loaded race with
its shared course.

In a room, `Roster` fixes participant order and teams. Per-seat selections
remain independent even when all drivers choose the same kart. Without
per-seat rows the room uses one shared selection. `MatchRules` describes the
effective rules, including the item seed when items are enabled. Admission
checks the `Manifest` against the loaded course, vehicles, roster, rules and
limits. A successful selector check alone cannot establish agreement.

[Direct rooms](../crates/direct/README.md) load a `PreparedRace` and drive an
`Authority` over a `WorldSession` backed by the engine's `StaticGrid`. The
authority accepts finishes, applies deadlines and freezes results. The room
persists them before sending receipts. After settlement it exports an input
recording for independent verification with `direct-server --verify`.

The existing ECS race owner holds a `RaceField`. Ordinary solo driving
uses the primary driver alone. Additional drivers own their input state and
vehicle bindings in the same field. The desktop adapter supplies timed edges,
while the authority adapter freezes a batch in roster order. Both call
`RaceField::advance`. A training checkpoint captures the field progress and
frame revision and rejects multiple active drivers. Grid checkpoints cover
the whole roster. Replay trajectories do not enter the driving batch.
Native sessions, training and multi-car grids sample `WorldStep` once per
step, collect gates in the resident driver and seal one simulation revision
through `Frame::seal_step`. Native projection may reserve that revision before
encoding the reply. CPU sessions commit at sealing. Presentation and delivery
remain adapter responsibilities. Story objectives consume the same
driving steps. The legacy multiplayer protocol still exposes a separate
`advance_multiplayer` entry point for older peer updates. It shares the
input timeline. Current CLI races and direct rooms do not call it.

The native window draws [one race](roadmap.md#r1-acceptance-scenarios-for-a-single-race-lifecycle).
A local keyboard adds a driver to the field. A replay reserves its recorded
start slot and samples the race clock without participating in contacts,
item use or official ranks. Personal timing ends independently of the field.

For direct play, the CLI attaches a `RaceFeed` to the loaded race. The room
advances the field. The desktop projects frames into its existing scene,
camera and HUD. Slot order stays stable in the result even when the camera
follows a different driver. A spectator cannot submit input. Prediction
may change the displayed pose. Only an authoritative receipt settles the
race. The optional [SDL client](../examples/direct_desktop.py) displays
protocol diagnostics. See the [acceptance criteria](roadmap.md#architecture-convergence).

### Shared items and story missions

Inside `race-host`, `item_tables` loads equipment and kart properties,
`item_motion` adapts hit reactions, `item_digest` fingerprints gameplay inputs
and `item_media` binds models, effects and sounds. Room simulation, network
display and shared audio use these modules independently of `story::items`.
Story missions consume the same adapters and own their objectives, scripts,
special attack slots and progress. The `rules` crate decides draws, hits and
resistance in `race_items`.

### Restart and reconnect

| Operation | What carries over | What changes |
| --- | --- | --- |
| Room rematch | Seats, teams and rules | A new race ID starts a fresh world. `Authority::rematch` handles a shared kart. Independent selections require the full lineup via `PreparedRace::authority_with_peers`. A rejected rematch preserves the settled result. |
| Story retry | Mission definition and race selection | Restart the session and reset objectives, timers and rival state. |
| Training reset | Course and environment settings | Reset the selected episode, clear held controls and rebuild its initial observation. |
| Driver reconnect | The same race, seat, simulation clock and deadlines | The driver resumes from an authoritative snapshot while the room keeps advancing. |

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
                    └── openkart run
                          └── resolve selectors and load race assets
                                ├── headless → NativeSession<HeadlessRaceHost>
                                └── desktop  → NativeSession<BevyRenderer>
```

Both paths return a `Summary`. Training enters through `PreparedRace` and
`RolloutSession` without invoking the CLI. The host manages personal records
and ghosts separately. The CLI disables both when joining a direct room.

- **Discovery reads the local pack.** There is no bundled complete static asset
  catalog. For a confirmed exact P3563 track, kart, and character ID triple,
  `RacePack::discover_for_race` uses an on-demand shortcut that still queries
  the mounted pack. If the triple is unconfirmed, malformed, ambiguous, or
  missing, discovery falls back to the full catalog scan. Localized string and
  item tables are read from that same pack when present; otherwise names fall
  back to IDs.
- **Laps come from the track asset.** `Race::load` receives an optional CLI
  override; otherwise the lap count is taken from the track data (fallback `3`).
- **Headless and desktop share one simulation.** Headless mode advances
  deterministically in 16 ms driving ticks, while desktop mode drives the same
  session via a wall-clock accumulator draining fixed 2 ms physics substeps
  (capped at 100 ms per frame while retaining backlog). Both paths emit the same
  `Summary` fields as JSON.
- **Desktop input** is translated from W3C `KeyboardEvent.code` names through
  the configured control profile in `crates/race-host`, with built-in defaults for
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

The standard CLI race selector currently supports `time-attack` and
`infinite-boost` modes,
`--ghost off`, `--ghost best` (local best store under
`~/.openkart/ghosts/<pack-layout>/<track>/<speed>/<laps>/<mode>/best.ksv`, overridable with
`--records-dir` or `OPENKART_GHOST_DIR`), explicit `--ghost <PATH.ksv>` playback,
`video.antialiasing` set to `off`, `fxaa` (single-pass FXAA), or `smaa` (SMAA 1x Medium
with luma edges, analytic crossing-edge coverage, and dominant-axis blending), and
native desktop audio configured through `audio.*`. Unimplemented features
(`speed-solo`, `speed-team`, `item-solo`, `item-team`, bokbulbok/item rules) are
explicitly rejected by that selector at configuration and launch time. Story
and direct rooms have separate item-rule paths, so this list does not describe
their mode support.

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
- The static collision grid maps X and −Z by rounding to binary32 and
  truncating the scaled coordinate toward zero. Cell zero spans both sides
  of the origin. Physics revision 2 indexes every cell in the triangle's
  projected bounding box. Only the ray and body tests decide contact,
  using the original vertices. The first 250,000 occupied cells in key
  order use a hash table. Remaining cells use sorted offsets into the
  same ID array. The build limit is 2,000,000 cell visits across all faces.
- Multi-cell queries visit rows in increasing −Z cell order, then increasing
  X within each row. Each cell lists faces in authored order. Only the first
  visit to each face counts, and the last equal-distance ray hit wins.
  Enlarging coverage can therefore change which face wins a shared edge.
- Ordinary wheel rays accept an absolute normal Y of at least `0.65_f32`.
  The ordinary body response uses a strict signed comparison above that
  cutoff, with separate contact flags. These tests serve different purposes.
- Collision, road query, and vehicle code keep typed wire inputs and explicit
  call frames; no wall-clock time or host scheduler enters the simulation step.
- Tests compare synthetic fixture vectors instead of running against an external
  game pack. Renderer and rules fixtures use neutral profile names
  (`classic-*`, `standard-*`, `modern-*`) rather than legacy patch numbers.

## Native wgpu rendering pipeline

The native desktop pipeline renders directly through Bevy 0.17.3 and wgpu
26.0.1. It has no canvas, browser compositor, or JavaScript bridge. Experimental
wasm Canvas, WebGL, and Web GPU branches also exist in `race-engine`; they are not
part of this native desktop pipeline.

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
  `crates/race-host`'s HUD host stays a thin resource-marshaling layer, and the
  renderer encodes the resulting quads into HUD/view passes.
- **Audio**: `crates/race-host/src/host/audio.rs` resolves track BGM and authored
  race cues from the local pack (`sound_/bgm`, `sound_/fx/kart`,
  `sound_/fx/etc`, `sound_/fx/road`) and drives BGM, engine pitch/gain,
  drift, boost activation, collision, countdown, lap/finish, and
  speed-modulated road loops through `rodio` on the default OS output device.
  `--headless` runs, `--screenshot` captures, muted configurations, and systems
  without an output device degrade cleanly to an inert engine. Shared audio
  presentation math stays in `crates/race-engine/src/race/{audio,spatial_audio}.rs`.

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
[docs/cli/reference.md](cli/reference.md) for the user-facing interface.
