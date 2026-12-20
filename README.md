# OpenKart

**English** | [简体中文](README.zh-CN.md)

OpenKart is a pure-Rust, cross-platform kart racing engine and CLI. The
desktop runner and CLI are built as a single native executable. Rendering uses
Metal on macOS, Direct3D 12 (DX12) or Vulkan on Windows, and Vulkan on Linux.

This repository contains only engine source code, synthetic test fixtures, and
documentation. To run a race, point `--client` at an existing local `Data`
directory you have the right to use.

## Quickstart

After installing the executable, save your local pack path, list the available
assets, and select a track, kart, and character.

```sh
# Save the pack path to ~/.openkart/config.yaml
openkart config init --client /path/to/Data

# List assets in the pack
openkart list tracks
openkart list karts
openkart list characters

# Use IDs or localized display names from the lists
openkart run --track YOUR_TRACK --kart YOUR_KART --character YOUR_CHARACTER
```

Use `openkart list tracks --search 森林` to find IDs or names containing
`森林` in a pack with Chinese names. You can also run `openkart run --track 森林`
and confirm the match in the terminal. Exact IDs skip the prompt.
See [keyword selection](tutorial/getting-started.md#keyword-selection) for
ambiguous matches and `--bypass-param-confirm`.

`openkart run` with no selectors uses the defaults saved in your config file and
falls back to the first available asset of each kind when no default is set.
This command runs a deterministic, windowless simulation with scripted
throttle and prints a JSON summary.

```sh
openkart run --headless --ticks 300
```

## Driving eras

`openkart run --era modern` uses the pack's stock body and speed settings with
modern handling and the extended driving camera. The default, `peak`, keeps
the per-kart driving rules and existing personal bests. Each explicit era has
its own bests and ghosts. Share codes retain the selection. Use
`openkart profile check --era classic` to preview a race.

| Era | Handling and camera | Stock overrides |
| --- | --- | --- |
| `origin` | Original controls, standard camera | Matching beginner and L3–L1 rows on classic packs |
| `classic` | Opposite-key restoration, standard camera | Matching S1–S3 rows |
| `evolution` | Animation-linked transformation, wide camera | Pack body |
| `evolution-plus` | Same controls and camera as evolution | Matching S1–S3 rows |
| `adaptive` | Later controls, adaptive camera | Matching S1–S3 rows |
| `modern` | Later controls, extended camera | Pack body |

Missing historical rows use the pack body and speed baseline. The pack still
determines available assets and speeds. The kart must support features such as
dual boost. Changing eras does not install another client or replace equipment.

## Runtime features

- Desktop audio plays track background music (BGM) and race sound effects from
  the local pack through the system audio output.
- Set `video.antialiasing` to `smaa` for three-pass SMAA or `fxaa` for FXAA.
- Use `--ghost PATH.ksv` to play a ghost replay. With `--ghost best`, the
  desktop runner loads the matching local best and saves faster completed
  recordings within the recording time limit under `~/.openkart/ghosts/`.
- The engine reads local packs from multiple generations. It opens `aaa.pk`
  and its archives read-only, discovers asset IDs at runtime, and displays
  localized names when available.

## Documentation

| Guide | English | 简体中文 |
| --- | --- | --- |
| Getting started | [tutorial/getting-started.md](tutorial/getting-started.md) | [tutorial/getting-started.zh-CN.md](tutorial/getting-started.zh-CN.md) |
| Configuration and controls | [tutorial/configuration.md](tutorial/configuration.md) | [tutorial/configuration.zh-CN.md](tutorial/configuration.zh-CN.md) |

Developer and technical reference:

- [Architecture](docs/architecture.md): crate layering and the native wgpu
  rendering pipeline.
- [Local race events](docs/session.md) and [GPU preview](docs/preview.md) for launchers and dashboards.
- [RL environment](docs/rl-env.md): the `openkart-rl` API, observation layout,
  batch semantics, and local performance procedure.
- [CLI reference](docs/cli-reference.md): subcommands, flags, exit codes, and
  headless JSON output.
- [Player profiles](tutorial/player-profiles.md) combine drivers, karts, equipment and tuning. Press **C** after a race to copy a launch command.
- [Race equipment](docs/race-equipment.md): loadouts, cosmetics, physical
  tuning, and pack-backed equipment scans.
- [P872 stock input](docs/p872-stock.md): the optional local stock JSON format.
- [Track scan](docs/track-sweep.md): pack-backed course coverage and reruns.
- [Vehicle sweep findings](docs/vehicle-sweep-gaps.md): P3563/P872 diagnostic
  counts and the scan findings behind the current baseline.
- [Parameter wiring guards](docs/PARAMETER_WIRING_GUARDS.md): the three checks
  that keep vehicle parameters connected to the solo runtime.
- [Race entry](docs/normal-race-entry.md), [HUD and finish](docs/normal-race-hud.md),
  and [classic rider portrait](docs/classic-rider-hud.md): desktop race display
  contracts and presentation details.
- [Development](docs/development.md): building, testing, the cleanliness gate,
  and the three-platform CI and release workflow.

## Install

Every `v*` tag publishes native `openkart` builds to [GitHub Releases](https://github.com/suspace-lab/openkart/releases):

| Platform | Rust target | Archive |
| --- | --- | --- |
| macOS (Apple Silicon) | `aarch64-apple-darwin` | `.tar.gz` |
| macOS (Intel) | `x86_64-apple-darwin` | `.tar.gz` |
| Windows (x86_64) | `x86_64-pc-windows-msvc` | `.zip` |
| Linux (x86_64) | `x86_64-unknown-linux-gnu` | `.tar.gz` |

Download the archive for your platform plus `SHA256SUMS.txt`, verify the
checksum, extract `openkart` (or `openkart.exe` on Windows), and put it on your
`PATH`.

Building from source requires Rust 1.89 or newer:

```sh
cargo build --release -p openkart-cli
```

The release binary is `target/release/openkart`
(`target\release\openkart.exe` on Windows). See the
[getting started guide](tutorial/getting-started.md) for platform prerequisites
and troubleshooting.

## Workspace

The Rust workspace has 10 crates.

| Crate | Responsibility |
| --- | --- |
| `openkart-archive` | Read-only `aaa.pk` pack index, mounts, and compressed archive decoding. |
| `openkart-resources` | Raw resource decoding, XML and binary-XML parsing, asset graphs, track admission, and vehicle parameter tables. |
| `openkart-native-ui` | Native UI tree, layout, text, widget, and paint compute. |
| `openkart-race-hud` | Race HUD layout and state, including gauges, item slots, and the minimap. |
| `openkart-simulation` | Fixed-tick kart dynamics, course geometry, cameras, collisions, and simulation state. |
| `openkart-rules` | Race modes, items, abilities, ghosts, lessons, and rule authority. |
| `openkart-replay` | KSV replay encoding and decoding, ghost trajectories, timelines, and sampling. |
| `openkart-renderer` | Bevy and wgpu render graph, track and actor bake, texture residency, skinning, and native frame capture. |
| `openkart-runtime` | Fixed-step race session, native window and input, deterministic headless runner, and local-pack discovery. |
| `openkart-cli` | The `openkart` binary: config management, local-pack listing, selector resolution, and race execution. |

See [docs/architecture.md](docs/architecture.md) for the layering and rendering
pipeline in detail.

## Development checks

The workspace tests use synthetic fixtures.

```sh
cargo test --workspace
python3 tools/audit-cleanliness.py --strict
```

CI runs `cargo test --workspace` on Ubuntu, macOS, and Windows, plus the
cleanliness scan on Ubuntu. Pushing a `v*` tag builds and publishes the native
release archives and SHA-256 checksums. See
[docs/development.md](docs/development.md) for the full workflow.

## License

Dual-licensed under `MIT OR Apache-2.0`, at your option: [MIT](LICENSE-MIT) or
[Apache-2.0](LICENSE-APACHE). Copyright (c) 2026 OpenKart contributors.
