# OpenKart

**English** | [简体中文](README.zh-CN.md)

OpenKart is a pure-Rust, cross-platform kart racing engine and CLI. The desktop
runner and CLI are built as a single native executable (Metal on macOS,
Direct3D 12 or Vulkan on Windows, Vulkan on Linux).

This repository contains only engine source code, synthetic test fixtures, and
documentation. OpenKart uses a **Bring Your Own Assets (BYOA)** model: it never
ships game content, and reads your own local `Data` directory read-only.

## Player Quick Start

> **Important:** OpenKart is currently a CLI-launched desktop app without a
> built-in GUI menu. Double-clicking `openkart.exe` or `openkart` directly only
> prints CLI help and exits—follow the steps below to configure once and launch
> cleanly.

### 1. Download

- **Current status:** No prebuilt release has been published on GitHub Releases
  yet (the first `v*` release is pending).
- **Available right now:** [Build from source](#build-from-source) with Rust
  1.89+, which produces `target\release\openkart.exe` (Windows) or
  `target/release/openkart` (macOS / Linux).
- **Once the first `v*` release is published:** Open the repository's **GitHub
  Releases** page (see [`.github/workflows/release.yml`](.github/workflows/release.yml))
  and download the archive for your platform plus `SHA256SUMS.txt`:

| Platform | Archive name | Executable inside |
| --- | --- | --- |
| Windows (`x86_64`) | `openkart-<version>-x86_64-pc-windows-msvc.zip` | `openkart.exe` (zip root) |
| macOS (Apple Silicon) | `openkart-<version>-aarch64-apple-darwin.tar.gz` | `openkart-<version>-aarch64-apple-darwin/openkart` |
| macOS (Intel) | `openkart-<version>-x86_64-apple-darwin.tar.gz` | `openkart-<version>-x86_64-apple-darwin/openkart` |
| Linux (`x86_64`) | `openkart-<version>-x86_64-unknown-linux-gnu.tar.gz` | `openkart-<version>-x86_64-unknown-linux-gnu/openkart` |

### 2. Extract

- **Windows:** Right-click the `.zip` and choose **Extract All...**, or extract
  in PowerShell (paths with spaces must be quoted):

  ```powershell
  Expand-Archive "openkart-<version>-x86_64-pc-windows-msvc.zip" -DestinationPath "C:\Games\My OpenKart"
  cd "C:\Games\My OpenKart"
  ```

- **macOS:** Double-click the `.tar.gz` in Finder, or extract in Terminal (use
  `x86_64-apple-darwin` on Intel Macs):

  ```zsh
  tar -xzf openkart-<version>-aarch64-apple-darwin.tar.gz
  cd "openkart-<version>-aarch64-apple-darwin"
  ```

  *(Prebuilt macOS binaries are unsigned; if Gatekeeper blocks the first run,
  allow `openkart` in **System Settings → Privacy & Security**.)*

- **Linux:**

  ```sh
  tar -xzf openkart-<version>-x86_64-unknown-linux-gnu.tar.gz
  cd "openkart-<version>-x86_64-unknown-linux-gnu"
  ```

*(If you built from source, run the commands below using
`.\target\release\openkart.exe` on Windows or `./target/release/openkart` on
macOS / Linux, or copy the binary into a folder of your choice.)*

### 3. Choose your own `Data` directory

Locate the local `Data` folder that **directly contains `aaa.pk`** and its
archive files (not its parent folder and not a subfolder). OpenKart opens this
folder read-only and never modifies your files.

Always wrap paths containing spaces in double quotes `"..."`:

- **Windows example:** `"C:\Program Files (x86)\My Kart Client\Data"`
- **macOS example:** `"/Users/Shared/My Kart Client/Data"`
- **Linux example:** `"$HOME/Games/My Kart Client/Data"`

### 4. First-time setup

Save your `Data` path once to the default config file
(`%USERPROFILE%\.openkart\config.yaml` on Windows, `~/.openkart/config.yaml` on
macOS / Linux), then inspect the tracks, karts, and characters in your pack:

**Windows (PowerShell):**

```powershell
# 1) Save your local Data directory
.\openkart.exe config init --client "C:\Program Files (x86)\My Kart Client\Data"

# 2) List available tracks, karts, and characters in your pack
.\openkart.exe list tracks
.\openkart.exe list karts
.\openkart.exe list characters

# 3) (Optional) Save your preferred defaults (wrap names with spaces in quotes)
.\openkart.exe config init --force --client "C:\Program Files (x86)\My Kart Client\Data" --track "YOUR_TRACK" --kart "YOUR_KART" --character "YOUR_CHARACTER"
```

**macOS (Terminal / zsh):**

```zsh
# 1) Save your local Data directory
./openkart config init --client "/Users/Shared/My Kart Client/Data"

# 2) List available tracks, karts, and characters in your pack
./openkart list tracks
./openkart list karts
./openkart list characters

# 3) (Optional) Save your preferred defaults (wrap names with spaces in quotes)
./openkart config init --force --client "/Users/Shared/My Kart Client/Data" --track "YOUR_TRACK" --kart "YOUR_KART" --character "YOUR_CHARACTER"
```

**Linux:** Replace the `--client` path in the macOS example above with your own
path (for example `"$HOME/Games/My Kart Client/Data"`).

Both asset IDs and localized display names from `list` work as selectors. If you
skip step 3, `openkart run` automatically picks the first available track, kart,
and character in your pack.

### 5. Launch next time (shortest command or one-click shortcut)

Once configured, start a race with a single command:

- **Windows:** `.\openkart.exe run` (or `openkart run` if added to `PATH`)
- **macOS / Linux:** `./openkart run` (or `openkart run` if added to `PATH`)

To switch track, kart, or character for one race without changing your saved
config:

```sh
openkart run --track "YOUR_TRACK" --kart "YOUR_KART" --character "YOUR_CHARACTER"
```

**Optional one-click launcher (since double-clicking the binary alone only
prints help):**

- **Windows:** Save a file named `Play OpenKart.bat` in the same folder as
  `openkart.exe`, then double-click it:

  ```bat
  @echo off
  "%~dp0openkart.exe" run
  if errorlevel 1 pause
  ```

- **macOS:** Save a file named `Play OpenKart.command` in the same folder as
  `openkart`, run `chmod +x "Play OpenKart.command"` once in Terminal, then
  double-click it in Finder:

  ```sh
  #!/bin/zsh
  "$(dirname "$0")/openkart" run
  ```

**Default in-race controls:** Arrow keys to drive, `Shift` to drift, `Ctrl` to
boost, `R` to restart, `Esc` to quit. See
[Configuration and controls](tutorial/configuration.md) for WASD and custom
keybindings.

## Runtime features

- Desktop audio plays track background music (BGM) and race sound effects from
  the local pack through the system audio output.
- Set `video.antialiasing` to `smaa` for three-pass SMAA or `fxaa` for FXAA
  (or pass `--antialiasing smaa` to `config init`).
- Use `--ghost PATH.ksv` to play a ghost replay. With `--ghost best`, the
  desktop runner loads the matching local best and saves faster completed
  recordings within the recording time limit under `~/.openkart/ghosts/`.
- The engine reads local packs from multiple generations. It opens `aaa.pk` and
  its archives read-only, discovers asset IDs at runtime, and displays localized
  names when available.
- Deterministic, windowless simulation with scripted throttle prints a JSON
  summary:

  ```sh
  openkart run --headless --ticks 300
  ```

- P872 classic stock grades can use an authorized local stock JSON file. Without
  a matching entry, runs use the client baseline and cannot read or save best
  records. See the [P872 input guide](docs/p872-stock.md).

## Documentation

| Guide | English | 简体中文 |
| --- | --- | --- |
| Getting started | [tutorial/getting-started.md](tutorial/getting-started.md) | [tutorial/getting-started.zh-CN.md](tutorial/getting-started.zh-CN.md) |
| Configuration and controls | [tutorial/configuration.md](tutorial/configuration.md) | [tutorial/configuration.zh-CN.md](tutorial/configuration.zh-CN.md) |

Developer and technical reference:

- [Architecture](docs/architecture.md): crate layering and the native wgpu
  rendering pipeline.
- [CLI reference](docs/cli-reference.md): subcommands, flags, exit codes, and
  headless JSON output.
- [Development](docs/development.md): building, testing, the cleanliness gate,
  and the three-platform CI and release workflow.

## Build from source

Building from source requires Rust 1.89 or newer (see the
[getting started guide](tutorial/getting-started.md) or
[development guide](docs/development.md) for platform prerequisites):

```sh
cargo build --release -p openkart-cli
```

The release binary is `target/release/openkart`
(`target\release\openkart.exe` on Windows).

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
