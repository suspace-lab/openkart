# OpenKart

**English** | [简体中文](README.zh-CN.md)

OpenKart is an open-source, cross-platform kart racing engine and command-line
tool written in Rust. It simulates driving physics, loads tracks and vehicles,
runs races and plays replays. It also supports headless simulation and provides
interfaces for external programs.

The desktop runner and CLI share one executable. Rendering uses Metal on macOS,
Direct3D 12 (DX12) or Vulkan on Windows, and Vulkan on Linux.

The repository does not include a race resource pack. To run a race, point
`--client` at a local `Data` directory you have the right to use.

**Multiplayer upgrades** — Hosts, drivers and spectators should upgrade together.
[Physics revision 7](docs/engine/multiplayer.md) keeps previous personal bests
and tagged ghosts in separate directories. Use a matching older build for
earlier direct-room recordings and settlement journals.

Upgrading from v4.0? See [v5.0 Alpha changes and platform checks](docs/archive/v5-alpha.md).

## Quickstart

Install or upgrade the CLI with one command:

```sh
curl -fsSL https://raw.githubusercontent.com/suspace-lab/openkart/main/install.sh | sh
```

```powershell
irm https://raw.githubusercontent.com/suspace-lab/openkart/main/install.ps1 | iex
```

After installation, run `openkart play`. Enter your Data directory and choose
whether to save it after the preflight. The [terminal menu](docs/cli/reference.md#terminal-menu)
prints every generated command before running it.

Run `openkart update` to install the latest stable GitHub release and refresh
installed OpenKart skills. Use `openkart update --check` to check versions only.
For older builds without this command, repeat the installer above.

Set `OPENKART_VERSION` and
`OPENKART_INSTALL_DIR`, or use `--version <tag>` / `--install-dir <dir>` in
`install.sh` and `-Version <tag>` / `-InstallDir <dir>` in `install.ps1`, to
choose a release and destination. Once you save the Data path, you can omit `--client`.

To build the latest `main` with Git and Cargo, use `curl -fsSL https://raw.githubusercontent.com/suspace-lab/openkart/main/install.sh | sh -s -- --from-source` or `.\install.ps1 -FromSource`.

Check the Data directory containing `aaa.pk` before saving it. If you already have a configuration, use `openkart config set --client "/path/to/Data"` to correct its path.

```sh
openkart run --dry-run --one-shot --client "/path/to/Data"

# Save the pack path to ~/.openkart/config.yaml on first use
openkart config init --client "/path/to/Data"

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

Add `--local-player` to a desktop time trial for a second local driver. Each driver has a chase camera and instruments on their half of the window. On the numeric keypad, use 8/5/4/6 for throttle, brake, left and right, 7 to drift, 9 to boost, 1 for instant boost, 3 to swap slots and 0 to reset. The two local karts collide. This offline multiplayer race never updates solo personal bests or best ghosts. While either driver is still racing, Esc pauses both drivers. Press Esc again to resume, or choose Retry or Leave from the pause menu. Once both finish, use Enter to retry or Esc to exit at the results screen.

On a trusted LAN, run `openkart play` and press `4` → `1`. Confirm your LAN address, pick a track and send the `OK1-` code privately to your friend. They press `4` → `3` and paste it. The client loads the track and rules and verifies the certificate automatically. Allow TCP and UDP on the same host port. Loopback works only on one computer. For manual file joins, verify the PIN and use matching `--rules FILE` for item rooms.

To drive or watch online, use the same window with `--connect`, `--invite` and `--pin`. New release builds include `direct-server` alongside `openkart`. For an older archive or the automatic driver `direct-client`, [build the matching direct tools](crates/direct/README.md).

Desktop windows use vertical sync by default. Run `openkart run --vsync off`
to request immediate presentation. This may cause tearing. The terminal reports
the selected mode and any fallback. Omit the flag or use `--vsync on` to restore
the default.

To cap a native window at 120 FPS, use `openkart run --fps-limit 120`.
Omit the cap or pass `--fps-limit unlimited` to remove it. With vsync on,
the terminal warns only when a numeric cap exceeds the detected display
refresh rate rounded to the nearest Hz.

**For lower input latency on a 60 Hz display**, try
`openkart run --vsync off --fps-limit 120`. If your system sustains 120 FPS,
each refresh may show a more recent steering or drift input. The display
still refreshes at 60 Hz. The cap can reduce GPU load compared with uncapped
rendering. If tearing is distracting, switch back to `--vsync on`.

On Windows, set `OPENKART_PRECISE_WAKE=1` before starting an uncapped race
to try shorter frame-time spikes on light tracks. The event loop polls during
the final 800 microseconds before a simulation boundary. This uses more CPU
and can reduce throughput on demanding tracks. Leave the variable unset for
the default timer behavior. The simulation step and FPS cap stay unchanged.

## Driving eras

Choose a speed and the default `auto` selects the driving rules. Standard,
infinite and extended speeds use the current pack's stock settings. S1–S3
keep each kart family's peak handling, and classic speeds use original
controls. See [speed defaults, records and advanced comparisons](docs/gameplay/driving-eras.md).

## License exams, lessons and story progress

Use `openkart lesson` to list courses and completion times in the current pack.
Use `openkart lesson play` to choose a row number or course ID in the terminal. Enter `q` to quit.
For example, use `openkart lesson exam-25` for the P872 L3 exam or
`openkart lesson school-1` for the first P3563 lesson. Add `--check` to prepare
without opening a window. Use `openkart run --story play` to choose a playable
mission or `openkart run --story resume` to restart the last desktop mission.
See [local progress](docs/cli/reference.md#local-course-progress).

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

## Launcher integration

Query the pack before populating speed, mode and era controls. Substitute the local path and region.

```sh
openkart api catalog pack --client "/path/to/Data" --region cn --json
```

Read the choices from `speeds` and the pack default from `defaultSpeed`.
See the [launcher guide](docs/integration/public-api.md#launcher-integration)
for asset lookup, PNG previews, interactive showrooms and race validation.

## Documentation

| Goal | Start here |
| --- | --- |
| Drive your first race | [Getting started](tutorial/getting-started.md) |
| Set up graphics, controls or defaults | [Configuration and controls](tutorial/configuration.md) |
| Keep a driver and tuning setup | [Player profiles](tutorial/player-profiles.md) |
| Look up a flag | [Generated command reference](docs/cli/commands.md) or `openkart run --help` |
| Understand results and persistence | [CLI workflows and behavior](docs/cli/reference.md) |
| Connect an agent | [Install the skill](docs/cli/reference.md#agent-skill) and find a workflow with `openkart skills get --topic index` |

[Browse all documentation](docs/README.md) · [Public interfaces](docs/integration/public-api.md) · [Architecture](docs/architecture.md) · [Development](docs/development.md) · [Roadmap](docs/roadmap.md)

## Install

Every `v*` tag publishes native `openkart` builds to [GitHub Releases](https://github.com/suspace-lab/openkart/releases):

| Platform | Rust target | Archive |
| --- | --- | --- |
| macOS (Apple Silicon) | `aarch64-apple-darwin` | `.tar.gz` |
| macOS (Intel) | `x86_64-apple-darwin` | `.tar.gz` |
| Windows (x86_64) | `x86_64-pc-windows-msvc` | `.zip` |
| Linux (x86_64) | `x86_64-unknown-linux-gnu` | `.tar.gz` |

Download the archive for your platform plus `SHA256SUMS.txt`, verify the
checksum and put the extracted folder on your `PATH`. Keep `direct-server` beside
`openkart` (both have a `.exe` suffix on Windows) for [LAN hosting](crates/direct/README.md).

Run `openkart skills install` in a terminal and choose one or more agents
by number. For scripts, specify a target such as `--harness claude`.
With redirected streams or `CI` set, the default is only `~/.agents/skills`
(Codex, Pi and DeepSeek Harness with default settings). For WorkBuddy, check the installed
skills list and enable or upload the skill if needed. See [targets and
project installs](docs/cli/reference.md#agent-skill).

The installer writes `SKILL.md` and topic pages under `references/`. Keep
them together. Use `openkart skills get --topic race` for one page or
`openkart skills get` for the full guide without installing the skill.
For existing copies, see [skill upgrades](docs/cli/reference.md#skill-upgrades).
The 5.2.0 release requires
an explicit directory, e.g. `openkart skills install .agents/skills` from
the project root.

Building from source requires Rust 1.95 or newer:

```sh
cargo build --release --locked -p openkart-cli -p openkart-direct --bin openkart --bin direct-server
```

The release binary is `target/release/openkart`
(`target\release\openkart.exe` on Windows). See the
[getting started guide](tutorial/getting-started.md) for platform prerequisites
and troubleshooting.

## Workspace

The [architecture guide](docs/architecture.md) describes how these crates fit together.

| Crate | Responsibility |
| --- | --- |
| `openkart-archive` | Read-only `aaa.pk` pack index, mounts, and compressed archive decoding. |
| `openkart-content` | [Content v1](docs/content-v1/README.md) loading and static race inputs. |
| `openkart-content-tools` | Offline packing and verification. |
| `openkart-resources` | Raw resource decoding, XML and binary-XML parsing, asset graphs, track admission, and vehicle parameter tables. |
| `openkart-native-ui` | Native UI tree, layout, text, widget, and paint compute. |
| `openkart-race-hud` | Race HUD layout and state, including gauges, item slots, and the minimap. |
| `openkart-simulation` | Fixed-tick kart dynamics, course geometry, cameras, collisions, and simulation state. |
| `openkart-rules` | Race modes, items, abilities, ghosts, lessons, and rule authority. |
| `openkart-replay` | KSV replay encoding and decoding, ghost trajectories, timelines, and sampling. |
| `openkart-race-core` | Frame validation, delivery and CPU scene compilation. |
| `openkart-race-engine` | Race lifecycle, simulation, animation and optional Bevy rendering. |
| `openkart-race-host` | Pack loading, race sessions, training, windows, input and audio. |
| `openkart-direct` | QUIC rooms, invitations, client updates, results and independent replay. |
| `openkart-renderer` | Renderer API and preview example. |
| `openkart-runtime` | Compatibility API for desktop and headless sessions. |
| `openkart-cli` | The `openkart` binary: config management, local-pack listing, selector resolution, and race execution. |
| `openkart-rl` | Headless training environments, batch stepping and snapshots. |
| `openkart-rl-ffi` | C interface and Python bindings for training environments. |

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
