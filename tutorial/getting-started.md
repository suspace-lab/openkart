# Getting Started

**English** | [简体中文](getting-started.zh-CN.md)

This guide takes you from a clean machine to a running OpenKart race using your
own local asset directory. OpenKart is **Bring Your Own Assets (BYOA)**: the
repository ships engine code and synthetic test fixtures only, never game
content. You need a local `Data` directory containing `aaa.pk` and its archives,
and you must have the right to use the assets in it.

Save your loadout in a [player profile](player-profiles.md) and use it with `openkart run --profile player.json`. Press **C** after the results music ends to copy the race command.

## 1. What you need

- **A supported desktop platform**:
  - macOS with Metal (Apple Silicon or Intel).
  - Windows with Direct3D 12 or Vulkan and an up-to-date GPU driver.
  - Linux with an X11 or XWayland session and a Vulkan capable GPU driver.
- **Rust 1.95 or newer** if you build from source.
- **Your local `Data` directory**: the folder that contains `aaa.pk` and the
  pack's archive files. OpenKart reads it in place and read-only; it never
  writes into or modifies your pack.

If you already have a release archive, skip to
[step 3: discover your assets](#3-discover-your-local-pack).

## 2. Install or build

### Prebuilt binary

Every `v*` tag publishes native archives on GitHub Releases. Pick the archive
for your platform and Rust target:

| Platform | Rust target | Archive |
| --- | --- | --- |
| macOS (Apple Silicon) | `aarch64-apple-darwin` | `.tar.gz` |
| macOS (Intel) | `x86_64-apple-darwin` | `.tar.gz` |
| Windows (x86_64) | `x86_64-pc-windows-msvc` | `.zip` |
| Linux (x86_64) | `x86_64-unknown-linux-gnu` | `.tar.gz` |

Download the archive and `SHA256SUMS.txt`, verify the checksum, extract
`openkart` (`openkart.exe` on Windows), and put it on your `PATH`:

```sh
# macOS / Linux example
shasum -a 256 -c SHA256SUMS.txt --ignore-missing
tar -xzf openkart-<version>-<target>.tar.gz
export PATH="$PWD/openkart-<version>-<target>:$PATH"
openkart --version
```

### Build from source

Install Rust 1.95 or newer with Cargo, then install the platform prerequisites:

- **macOS**: Xcode command-line tools.
- **Windows**: Rust MSVC toolchain and Visual Studio C++ Build Tools.
- **Linux**: `pkg-config`, ALSA, X11 and xkbcommon development packages (on
  Debian/Ubuntu: `sudo apt-get install -y pkg-config libasound2-dev libx11-dev libxkbcommon-dev libxkbcommon-x11-dev`).

```sh
cargo test --workspace
cargo build --release -p openkart-cli
```

The release binary is `target/release/openkart`
(`target\release\openkart.exe` on Windows). Add it to your `PATH` or call it by
path.

## 3. Discover your local pack

### Check the pack before saving anything

Replace the quoted path with the folder that directly contains `aaa.pk`.
These checks work before you have a configuration file.

```sh
openkart list tracks --client "/path/to/Data" --region auto --json
openkart run --dry-run --one-shot --client "/path/to/Data"
```

The first command lists tracks. The second loads a race and reports
`dryRun: true`. Check the track, kart and character in `race`. No window
opens and no personal record is saved. To play just this once, remove
`--dry-run` from the second command.

### Reuse this folder

The remaining examples use a saved path so you can omit `--client`.
If you already have a configuration, inspect it with `openkart config show`.
For a first setup, run the following commands.

```sh
openkart config init --client "/path/to/Data"
openkart config show
```

Verify that `client` points to the absolute pack path. Creation protects
existing files. See [configuration and controls](configuration.md) to use
a separate file.

Next, inspect what your pack actually contains. Nothing is hardcoded: OpenKart
scans the local pack live each time you run these commands:

```sh
openkart list tracks
openkart list karts
openkart list characters
```

Useful listing options:

```sh
# List directly from a pack without reading the config file
openkart list tracks --client /path/to/Data --region auto

# Filter by asset ID or localized display name (case-insensitive)
openkart list karts --search YOUR_QUERY

# Machine-readable output
openkart list characters --json
```

Human-readable output prints one asset per line: the asset ID, followed by its
localized display name when your pack provides one. When a pack has no localized
name for an asset, the row shows the ID only and the JSON `name` field is
`null`. Both asset IDs and localized display names work as selectors in
`openkart run`.

## 4. Launch a race

Replace the three uppercase placeholders with full IDs from your lists.
Quote any name that contains spaces.

```sh
openkart run --track YOUR_TRACK --kart YOUR_KART --character YOUR_CHARACTER
```

`openkart --track ... --kart ...` without the `run` subcommand is shorthand for
`openkart run ...`. Without an active profile, omitted selectors use the value saved in
`~/.openkart/config.yaml`; if that is also unset, it uses the first usable asset
of that kind in your pack.

### Keyword selection

`list --search` and `run` search IDs and localized names in character order.
For example, `城镇高速公路` and `城高路` both match `城镇 高速公路`.
Search ignores case, spaces, punctuation and full-width ASCII differences.
`run` keeps existing substring matches before trying compact and skipped-character matches.

If the pack gives one kart ID several names, you can search for any of them.
Each ID appears once, so the displayed name may differ from your search term.

For example, try these with a pack that includes Chinese names.

```sh
openkart list tracks --search 森林
openkart list equipment --category partsCoating --search 蓝
openkart run --track 森林 --wrap 蓝
```

On `run`, pass the keyword directly to `--track`, `--kart`, `--character`,
`--skid-mark`, `--exhaust`, `--tail-light` or `--wrap`. Exact IDs need no
confirmation. A full display name takes priority over partial matches.
The CLI prints the resolved IDs to stderr. After a successful keyword selection
and any required confirmation, it also prints a command you can copy to rerun
with those IDs and the same options (PowerShell on Windows, POSIX shell elsewhere).

If several entries match, enter a number or `q` to cancel. Press `y` to
[remember the choice](configuration.md#saved-keywords) or Enter to skip saving.
At the final `[Y/n]`, press Enter to run or `n` to cancel. Add
`--bypass-param-confirm` to skip this last question. You still choose among
multiple matches unless a saved choice applies.

With `--headless`, `--screenshot`, `CI` set or any standard stream redirected,
OpenKart never prompts. Unique and saved matches work. An unresolved tie
prints the candidates and exits with an error. Use exact IDs in scripts.

### Tune the run

| Flag | Values | Default |
| --- | --- | --- |
| `--track <ID_OR_NAME>` | Asset ID (case-insensitive) or localized display name from your pack | Config or first local track |
| `--kart <ID_OR_NAME>` | Asset ID or localized display name | Config or first local kart |
| `--character <ID_OR_NAME>` | Asset ID or localized display name | Config or first local character |
| `--speed <GRADE>` | `standard`, `s0`–`s5`, `infinite`, `s8` (modern `cn`), `rookie`, `beginner`, `l3`, `l2`, `l1`, `pro` (classic `cn-retro`/`kr-retro`) | Config or auto-selected from the pack |
| `--mode <MODE>` | `time-attack`, `infinite-boost` (team/item/speed-solo/RP/bokbulbok modes are currently rejected as unimplemented) | Config or `time-attack` |
| `--ghost <VALUE>` | `off`, `best` (local best ghost store), or a `.ksv` file path | Config or `off` |
| `--controls <PROFILE>` | Named profile from `controls.profiles` | Config `controls.active` or `default` |
| `--laps <N>` | Integer, 1 or more | Auto-read from the track asset (fallback `3`) |
| `--client <PATH>` | Local `Data` directory | Config `client` |

`--laps` is a one-off command-line override. Laps are intentionally not stored
in the YAML config because each track asset already declares its own race
length; OpenKart reads that value from the track file unless you override it on
the command line. See the [configuration guide](configuration.md) for the full
speed grade, mode, ghost, and key-binding reference.

```sh
# Choose a speed grade, mode, ghost policy, and lap count for one run
openkart run --track YOUR_TRACK --kart YOUR_KART --character YOUR_CHARACTER \
  --speed s2 --mode time-attack --ghost off --laps 5
```

### Default desktop controls

The default control profile uses the arrow keys, Shift, Ctrl, and R:

| Action | Default keys |
| --- | --- |
| Accelerate | `Up` (`ArrowUp`) |
| Brake / reverse | `Down` (`ArrowDown`) |
| Steer left | `Left` (`ArrowLeft`) |
| Steer right | `Right` (`ArrowRight`) |
| Drift | `Shift` (`ShiftLeft` or `ShiftRight`) |
| Boost | `Ctrl` (`ControlLeft` or `ControlRight`) |
| Restart race | `R` (`KeyR`) |
| Quit desktop window | `Escape` |

Every action except quit is configurable in `controls.profiles`; the
configuration guide includes arrow-key, WASD, and multi-profile templates.

## 5. Headless deterministic runs

For automation, regression checks, or benchmarks, run without a window or GPU:

```sh
openkart run --track YOUR_TRACK --kart YOUR_KART --character YOUR_CHARACTER \
  --headless --ticks 300
```

In headless mode OpenKart applies full throttle after the countdown, advances
the fixed-tick simulation without creating a window or GPU device, and stops
when the race finishes or the tick limit is reached. `--ticks` defaults to
`300` and counts every tick, including the countdown; it requires `--headless`.
Each driving tick advances the simulation clock by 16 ms. The final JSON summary
is printed as one line on stdout, and the same summary shape is produced by the
desktop runner.

```json
{"outcome":"tick_limit","track":"YOUR_TRACK","kart":"YOUR_KART","character":"YOUR_CHARACTER","laps":3,"completed_laps":0,"section":0,"ticks":300,"elapsed_ms":1808,"position":[0.0,0.0,0.0],"velocity":[0.0,0.0,0.0],"distance":0.0}
```

See the [CLI reference](../docs/cli-reference.md) for every output field and exit
code. To capture a single desktop frame instead, use `--screenshot <PATH>`; it
saves the first native GPU frame as PNG, prints render diagnostics to stderr,
and exits.

## 6. Troubleshooting missing assets

OpenKart prints actionable errors on stderr and exits with a non-zero status.

| Message or symptom | Cause and fix |
| --- | --- |
| `no client pack configured: pass --client <PATH> or run \`openkart config init --client <PATH>\`` | No `client` is set in the config file and `--client` was not passed. Pass `--client /path/to/Data` or run `openkart config init --client /path/to/Data`. |
| `cannot read local pack <PATH>: <PATH>/aaa.pk: No such file or directory` | The path is not your `Data` directory, or `aaa.pk` is missing. Point `--client` at the directory that directly contains `aaa.pk`, not its parent or a subfolder. |
| `no track asset matched "<QUERY>"; examples from the local pack: ...` | The selector does not match any local ID or localized display name. Run `openkart list tracks --client /path/to/Data --search <QUERY>` and copy an ID from that list. |
| `no track assets were found in <PATH>; run \`openkart list tracks --client <PATH>\` ...` | The pack was opened but contains no assets of that kind under the expected layout. Verify the pack is complete and that you pointed at the right region/data directory. |
| `--ticks requires --headless` | Add `--headless` when passing `--ticks`, or remove `--ticks` for a desktop run. |
| `config already exists at <PATH>` | `config init` protects an existing config file. Use `--config <PATH>` for a separate file. |
| `defaults.laps` / invalid config error | `config.yaml` is malformed or contains an invalid value. Run `openkart config show` to inspect resolved values, and check the YAML syntax. |
| GPU or surface error such as `No unorm surface format` or `Surface cannot present the production render attachment` | The window surface or GPU driver is unavailable. Update your GPU driver; on Linux make sure an X11/XWayland session and a Vulkan driver are present. Try `--headless` to confirm the pack and simulation work without a window. |
| Display names show IDs only | Your pack has no localized string/item table for that asset, or the table lacks that entry. IDs always work as selectors; names come from your pack, not from OpenKart. |

If `openkart list` works but `openkart run` fails on a specific asset, compare
the selector with the exact ID printed by `openkart list`, and check that the
asset contains the expected files (`track.1s` or localized track resources under
`track/` / `track_/`, and `model.1s` under `kart/` / `kart_/` or `character/` /
`character_/`).

## Next steps

- [Configuration and controls](configuration.md): full YAML reference, key names,
  speed grades, modes, ghosts, and copy-paste templates.
- [Command reference](../docs/cli-commands.md) for flags and [race results](../docs/cli-reference.md#headless-json-output-schema) for JSON fields.
- [Architecture](../docs/architecture.md): how the crates and native renderer
  fit together.
