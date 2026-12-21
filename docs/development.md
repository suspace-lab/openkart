# Development Guide

This guide covers building OpenKart from source, running the workspace test
suite, passing the source cleanliness gate, and understanding the three-platform
CI and release workflows. OpenKart is a pure-Rust workspace with Bevy 0.17.3 and
wgpu 26.0.1 as its rendering stack.

## Prerequisites

Install Rust 1.89 or newer with Cargo (the workspace pins `rust-version = "1.89"`
and dependencies in `Cargo.toml` and `Cargo.lock`). Platform build requirements:

- **macOS**: Xcode command-line tools. Metal is used at runtime.
- **Windows**: Rust MSVC toolchain, Visual Studio C++ Build Tools, and a
  Direct3D 12 / Vulkan capable GPU driver. The `cc` build dependency compiles a
  small C helper, so a working MSVC C toolchain is required.
- **Linux**: `pkg-config`, X11, xkbcommon, and ALSA development headers, and a
  Vulkan driver or software fallback for desktop rendering. On Debian/Ubuntu:

```sh
sudo apt-get update
sudo apt-get install -y pkg-config libasound2-dev libx11-dev libxkbcommon-dev libxkbcommon-x11-dev
```

## Build from source

```sh
# Fast debug build of the CLI
cargo build -p openkart-cli

# Optimized release binary: target/release/openkart
cargo build --release -p openkart-cli

# Run the locally built binary
cargo run -p openkart-cli -- --help
```

The release workflow builds with `--locked` so `Cargo.lock` is honored. When
you intentionally change dependencies, update `Cargo.lock` and commit it with
the manifest change.

You can also build individual crates:

```sh
cargo build -p openkart-archive
cargo build -p openkart-resources
cargo build -p openkart-native-ui
cargo build -p openkart-simulation
cargo build -p openkart-rules
cargo build -p openkart-replay
cargo build -p openkart-renderer
cargo build -p openkart-runtime
```

## Workspace tests

```sh
cargo test --workspace
```

The default workspace test run uses synthetic fixtures and requires no local
pack or GPU. Tests cover archive decoding, resource parsing, simulation
determinism, rules and item authority, replay/ghost sampling, native UI layout
and paint, renderer asset/scene behavior, and runtime/CLI behavior. Focused runs
are useful while iterating:

```sh
cargo test -p openkart-rules
cargo test -p openkart-race-engine --features desktop
cargo test -p openkart-cli
```

Rules and renderer tests load JSON fixtures from `crates/rules/tests/fixtures/`
and `crates/race-engine/tests/fixtures/`. Their filenames use neutral profile names
(`classic-*`, `standard-*`, `modern-*`) instead of legacy patch numbers; keep
that convention when adding fixtures, and update `include_str!` / path
references in the same change when a fixture is renamed.

See [downstream compatibility checks](p00-checks.md) for isolated CPU builds,
external callers and PGO. Use the [desktop retest guide](desktop-timing.md)
to compare rendering costs.

The renderer also has an optional `diagnostics` feature for trace spans:

```sh
cargo test -p openkart-race-engine --features diagnostics
```

## Pack-backed resource sweeps

The equipment and tuning, track, and vehicle sweeps read local pack data. Set
one or more of `OPENKART_TEST_P3563_DATA`, `OPENKART_TEST_P872_DATA`,
`OPENKART_TEST_P1141_DATA`, `OPENKART_TEST_P1243_DATA`,
`OPENKART_TEST_P1616_DATA`, and `OPENKART_TEST_P2626_DATA` to the matching
local `Data` directories. The tuning scan requires `OPENKART_TEST_P3563_DATA`.
The detailed commands, report paths, and optional scan filters are in the
[equipment and tuning reference](race-equipment.md) and [track sweep guide](track-sweep.md);
the vehicle sweep command and report settings are in the equipment reference.

These scans are ignored tests when they require a pack. Without a configured
pack, the track and vehicle sweeps skip; the fixture-free equipment trigger
test can run separately with:

```sh
cargo test -p openkart-race-host --features desktop --lib equipment_trigger_handlers
```

Set only the pack variables for the scans you want to run. Sweep reports are
written to the system temporary directory by default and can be redirected
with the report environment variables documented in the scan guides.

## Source cleanliness gate

Repository text is checked by a neutral scanner at
`tools/audit-cleanliness.py`. Run it locally with details or in strict mode:

```sh
# Show each finding with file, line, and category
python3 tools/audit-cleanliness.py --details

# CI gate: exit non-zero if any finding remains
python3 tools/audit-cleanliness.py --strict
```

The script prints a finding count per crate bucket plus a workspace total and
exits `0` only when `--strict` sees a total of zero. The scanner covers `.rs`,
`.toml`, `.md`, `.yml`, `.yaml`, and `.json` repository files (skipping `.git`,
`target`, caches, and virtual environments). It reports:

- **hex-chain**: six-to-eight digit hexadecimal values immediately followed by a
  call-chain arrow.
- **struct-offset**: literal byte-offset expressions using the plus-hex form.
- **residue**: leftover browser/script-runtime rewrite vocabulary.
- **private-org**: private repository/organization identifiers.
- **cjk**: CJK characters in non-test production Rust files, with an allowlist
  for three format-required surface tokens in the road and collision modules.

Important details:

- CJK scanning applies to non-test production `.rs` files only. Test code,
  fixture paths, and documentation are not flagged for containing Chinese text,
  so legitimate bilingual documentation such as `*.zh-CN.md` passes
  `--strict` cleanly while production Rust code remains strictly checked.
- Write code comments and production identifiers in neutral English. Avoid
  literal offset chains or legacy runtime vocabulary in production source and in
  documentation.
- Documentation and fixtures must respect the BYOA compliance boundary: never
  include third-party game titles, publishers, proprietary brand names, official
  asset download links, or copyrighted asset/track/kart/character name tables.
  Refer to a user-supplied local asset directory (`--client <Data>`) instead.
- Existing fixture contents are synthetic/self-describing evidence data. Rename
  neutral fixture files carefully and update every `include_str!` and path
  reference in the same commit.

Run both gates before committing:

```sh
cargo test --workspace
python3 tools/audit-cleanliness.py --strict
```

## Three-platform CI and release workflow

### CI (`.github/workflows/ci.yml`)

Triggers: pushes to `main` and all pull requests. Permissions are limited to
`contents: read`.

The test job builds the synthetic preview producer and each platform's
receiver. Linux uses Xvfb and software Vulkan. Windows checks DX12 texture
exchange. Both jobs expect six releases. macOS compiles the Metal receiver.
All three run `cargo test --workspace`, including the Python session handshake.
See the [hardware validation matrix](v5-alpha.md#platform-checks--验证矩阵)
for checks outside CI.

The Ubuntu cleanliness job checks Python syntax for the examples and RL
bindings, tests the audit rules and runs the strict audit.

### Release (`.github/workflows/release.yml`)

Triggers: pushing a tag matching `v*`. Permissions: `contents: write` so the
publish job can create a GitHub Release.

Build matrix:

| Runner | Rust target | Archive |
| --- | --- | --- |
| `macos-latest` | `aarch64-apple-darwin` | `.tar.gz` |
| `macos-latest` | `x86_64-apple-darwin` | `.tar.gz` |
| `windows-latest` | `x86_64-pc-windows-msvc` | `.zip` |
| `ubuntu-latest` | `x86_64-unknown-linux-gnu` | `.tar.gz` |

The `build` job:

1. Checks out the repo, installs the Rust toolchain with the target triple,
   restores the Cargo cache, and installs the Linux GUI dependencies on the
   Ubuntu runner.
2. Builds the CLI and training library separately so Cargo keeps desktop features out of the library.
3. Packages the CLI, native preview receiver, guides, examples, licenses
   and notices. Each archive includes the C header, Python bindings and the
   platform's RL library under `target/release` for Python discovery.

The `publish` job waits for all build artifacts, downloads them, generates
`SHA256SUMS.txt` for all archives, and creates the GitHub Release for the tag
with generated notes. Tags containing a hyphen are marked as prereleases.

### Reproducing CI locally

```sh
# Tests (Unix shell)
export OPENKART_GHOST_DIR="$(mktemp -d)"
cargo test --workspace

# Cleanliness gate (Linux/macOS; Python 3)
python3 -m py_compile examples/*.py crates/rl-ffi/python/*.py
python3 -m unittest tools/test_audit_cleanliness.py
python3 tools/audit-cleanliness.py --strict

# Linux dependency install (Debian/Ubuntu)
sudo apt-get install -y pkg-config libasound2-dev libx11-dev libxkbcommon-dev libxkbcommon-x11-dev mesa-vulkan-drivers libvulkan-dev libsdl2-dev xvfb xauth

# Cross-target release build example (add the target first)
rustup target add x86_64-unknown-linux-gnu
cargo build --release --locked -p openkart-cli --target x86_64-unknown-linux-gnu
cargo build --release --locked -p openkart-rl-ffi --target x86_64-unknown-linux-gnu
```

### Cutting a release

1. Ensure `main` is green on all three CI platforms and the cleanliness job.
2. Check the workspace version and lockfile against the intended release.
3. Tag the verified commit with the matching `v*` tag and push that tag.
4. Wait for the release workflow; verify all four archives and
   `SHA256SUMS.txt` are attached to the release.
5. Download an archive, verify its checksum, and run `openkart --version`.

## Repository layout

```text
.
├── .github/workflows/       CI and release workflows
├── Cargo.toml               workspace members, pinned dependencies, lints
├── Cargo.lock               committed dependency lockfile
├── README.md                English overview
├── README.zh-CN.md          简体中文 overview
├── LICENSE-MIT / LICENSE-APACHE
├── crates/
│   ├── archive/             read-only pack/archive decoding
│   ├── resources/           resource parsing, track/vehicle tables
│   ├── native-ui/           native UI tree/layout/paint compute
│   ├── race-hud/            race HUD state and presentation
│   ├── simulation/          fixed-tick kart simulation
│   ├── rules/               race modes, items, abilities, ghosts
│   ├── replay/              KSV replay and ghost sampling
│   ├── renderer/            Bevy/wgpu render graph and asset residency
│   ├── runtime/             race session, window/input, headless runner
│   └── cli/                 `openkart` binary and config management
├── tutorial/                user-facing guides (English + 简体中文)
├── docs/                    architecture, CLI reference, development
└── tools/audit-cleanliness.py
```

## Documentation workflow

- User-facing guides are bilingual pairs: `tutorial/<name>.md` and
  `tutorial/<name>.zh-CN.md`, each with the top language switcher
  `English | 简体中文`. Update both languages together.
- Developer references in `docs/` are English; keep terminology and config/CLI
  examples in sync with `tutorial/configuration.md`.
- Commands in docs use placeholder selectors (`YOUR_TRACK`, `YOUR_KART`,
  `YOUR_CHARACTER`, `your_track_id`, and so on). Do not paste real third-party
  asset names or tables into examples or fixtures.
- Check generated Markdown renders cleanly and run
  `python3 tools/audit-cleanliness.py --strict` after documentation edits.

## License

OpenKart is dual-licensed under `MIT OR Apache-2.0`. By contributing, you agree
that your contributions are licensed under the same terms. See
[LICENSE-MIT](../LICENSE-MIT) and [LICENSE-APACHE](../LICENSE-APACHE).
