# Development Guide

This guide covers building OpenKart from source, running the workspace test
suite, passing the source cleanliness gate, and understanding the three-platform
CI and release workflows. OpenKart uses a Rust workspace with Bevy 0.17.3 and wgpu 26.0.1.
The bundled compression code and Linux server allocator require a C compiler.

## Prerequisites

Install Rust 1.95 or newer with Cargo (the workspace pins `rust-version = "1.95"`
and dependencies in `Cargo.toml` and `Cargo.lock`). Platform build requirements:

- **macOS**: Xcode command-line tools. Metal is used at runtime.
- **Windows**: Rust MSVC toolchain, Visual Studio C++ Build Tools, and a
  Direct3D 12 / Vulkan capable GPU driver. The `cc` build dependency compiles a
  small C helper, so a working MSVC C toolchain is required.
- **Linux**: `pkg-config`, X11, xkbcommon, and ALSA development headers, and a
  Vulkan driver or software fallback for desktop rendering. On Debian/Ubuntu:

```sh
sudo apt-get update
sudo apt-get install -y build-essential pkg-config libasound2-dev libx11-dev libxkbcommon-dev libxkbcommon-x11-dev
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

See [downstream compatibility checks](testing/compatibility.md) for isolated CPU builds,
external callers and PGO. Use the [desktop retest guide](desktop/desktop-timing.md)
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
[equipment and tuning reference](gameplay/race-equipment.md) and [track sweep guide](testing/track-sweep.md);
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

## CLI development with clap

Use the [clap derive API](https://docs.rs/clap/latest/clap/_derive/) in
`crates/cli` as the source for public command names, help and parser rules.

1. Give each public subcommand, option and positional argument an English
   `///` summary. Put the purpose in the first paragraph. State units, file
   format, input source and write effects where they matter. Document shared
   arguments once on their `Args` type. Check the help on each flattened command.
2. Express static constraints with typed fields, `ValueEnum`, `value_parser`,
   `requires`, `conflicts_with` and argument groups. Keep pack capabilities,
   saved settings and other runtime checks in the implementation. Test valid
   inputs and rejected combinations. Verify the matching schema, including
   conditional defaults and dependencies that clap cannot expose directly.
3. Use the shared command tree for discovery. Public leaf summaries appear in
   `openkart schema` and the generated Skill index. Argument help appears in
   `openkart schema --command PATH`. Never maintain a second list of leaves.
4. Route new command groups in `crates/cli/src/skills.rs`. In the corresponding
   workflow under `crates/cli/skills/openkart/references/`, add a complete
   inline command example or an exact `openkart schema --command PATH` lookup.
   Explain when to use it and when to stop. Keep flag inventories out of
   `SKILL.md`. The installer generates `references/index.md` from the binary.
5. Regenerate [the CLI command reference](cli/commands.md) with
   `cargo run --locked -p openkart-cli --example cli-docs`. Commit the result
   with the parser changes. The generator uses clap-markdown as a development
   dependency. CI passes `-- --check` to compare without writing. Put examples,
   runtime decisions and side effects in the [CLI guide](cli/reference.md).
6. Run `cargo test --locked -p openkart-cli`. The suite checks clap assertions,
   command and argument help, per-command workflow coverage, example parsing
   and installed pages. Inspect the affected command's `--help` and
   `openkart skills get --topic index`. Exercise the changed workflow with
   local fixtures and document any device or pack requirements.

## Before pushing

1. Give each race rule one owner. Add a participant, control source or
   objective to the existing race lifecycle. Keep rendering and transport
   free of independent scoring, timers and physics. Test solo behavior
   before and after changes to shared code.
2. Use English for identifiers, production comments and developer references.
   Explain invariants and exceptional behavior. Keep translated player text
   in the existing localization resources. Update paired English and
   Simplified Chinese pages together. Document defaults, incompatible flags,
   output changes, migration steps and a runnable example.
3. Verify behavior against a reference for the same version and scenario.
   Record missing coverage explicitly. Keep private evidence, capture files,
   credentials, local paths and debugging output outside this repository.
   A regression comparison establishes compatibility with a revision only.
4. Review the entire diff, including untracked files. Check formatting, run
   the affected suites and [compatibility checks](testing/compatibility.md), then check
   links, examples and the help text of the binary being shipped. Report
   skipped or unverified scenarios separately. Before a push, check the
   staged files, commit identities, remote and destination branch.

When the [workspace graph](architecture.md#workspace-layering) changes, compare
its edges with `cargo metadata --locked --no-deps --format-version 1`.
Count direct workspace dependencies, excluding dev dependencies.
`tools/check-docs.py` checks the package list but cannot detect a missing
edge. Follow the [compatibility checks](testing/compatibility.md) for downstream callers
and inspect CPU packages separately before combining desktop features.

The solo comparison runs one headless lap in the CN region. Choose a course
the test driver can finish using throttle and steering. Supply exact selectors
for a local pack and a trusted baseline revision. The script builds both
revisions in separate `base` and `current` directories under `target/solo-build`
(or `CARGO_TARGET_DIR`), compares native inputs and observations through
results, and checks training positions, velocities and phases at each step.
To compare several courses in one build, append their IDs after the baseline
revision. The documentation check requires Python 3.11 or later.

```sh
PACK=/path/to/Data TRACK=YOUR_TRACK KART=YOUR_KART RIDER=YOUR_CHARACTER \
  bash tools/compat/compare-solo.sh BASELINE_REVISION
git diff --check
python3 tools/check-docs.py target/debug/openkart
python3 tools/audit-cleanliness.py --strict
```

Run `rustfmt --edition 2021 --config skip_children=true --check` with the
changed Rust paths. Review pre-existing differences separately and keep
formatting unrelated to the change out of the patch. For new Python tools
use Ruff with Python 3.11, sorted imports and a line length of 100.

### Race regressions

**Shared items.** Review [the direction of calls](architecture.md#shared-items-and-story-missions)
inside `race-host`. Cargo's package graph cannot show these imports.

```sh
git grep -n -w story -- 'crates/race-host/src/item_*' \
  crates/race-host/src/world_session crates/race-host/src/session/feed.rs \
  crates/race-host/src/host/audio.rs
```

Trace aliases, re-exports and parent `#[cfg(test)]` guards. Room items, feed
projection and `load_item_cues` must work without `story::items`. Tests can
compare both paths. The feed may reject an active mission, and
`load_story_cues` may call the shared audio loader.

**Rules and replay.** These default library tests need no game pack. Check
that each named test runs. They cover seat order, missing presentation
assets, the rule digest and rejection of an inconsistent recording even
when the file checksum matches.

```sh
cargo test --locked -p openkart-race-host --lib -- \
  independent_grid_digest_includes_the_driver_and_preserves_seat_order \
  rider_model_absence_preserves_defenses_hits_and_digest
cargo test --locked -p openkart-direct --lib -- \
  direct_rule_vector_and_admission_errors \
  recording_checks_rules_independently_of_file_checksum
```

On Unix, run the [synthetic room test](../crates/direct/tests/content_process.py)
separately from CI. It starts local processes for two and eight drivers.

```sh
cargo build --locked -p openkart-direct -p openkart-content-tools --bins
python3 crates/direct/tests/content_process.py
```

In both races the disconnected driver must rejoin and all drivers must finish.
Each remaining client, including the returning driver and spectator, must
receive the same result once. New processes replay `race.okr` with loose
and packed content. Recovering `results.wal` checks the stored settlement
separately. All results must agree.

**Pack and desktop checks.** Use an isolated records directory. The story
and field tests use different environment variables for the same local data
directory. The ignored motion test checks that gameplay timing affects
admission while scene IDs do not.

```sh
export OPENKART_GHOST_DIR="$(mktemp -d)"
export OPENKART_TEST_P3563_DATA=/path/to/Data
export OPENKART_P3563_DATA="$OPENKART_TEST_P3563_DATA"
cargo test --locked -p openkart-race-host --lib -- \
  --ignored motion_changes_reject_admission_but_scene_ids_do_not
cargo test --locked -p openkart-race-engine --features desktop --lib -- projected_ selected_minimap_pose roster
cargo test --locked -p openkart-race-host --features desktop --lib -- projected_ session::feed::
cargo test --locked -p openkart-race-host --features desktop --lib -- \
  local_keyboard_and_pause_share_the_field story_p3563_ --ignored --test-threads=1
```

The story probes supply scripted observations. Check actual steering and
audio separately. For room changes, run the [isolated room suite](../tools/verify-direct.sh)
on Linux with Python 3.11+, `pygame-ce==2.5.6` and NumPy for the SDL pixel checks.
Use an idle host when measuring deadlines and capacity. Run
`bash tools/verify-direct.sh --capacity` to isolate the [room capacity tests](../crates/direct/README.md#room-capacity-on-linux).
Run both courses three times with the default host settings. Report the
lowest qualifying tier for each course, peak RSS and worst room counts.
Keep tuned results separate. For full races use `--check-deadlines` with
the release process tests to enforce the same deadline budget.

**Two human drivers.** Record the [two-machine checklist (Chinese)](../crates/direct/README.zh-CN.md#双机真人验收未验证)
separately from local automation. Use the same build, rules and content on
both machines. In each [native window](../crates/direct/README.md#quick-start),
check the selected kart, grid slot, countdown, camera, map markers, focus
loss and resets. Have one driver [reconnect](../crates/direct/README.md#invitations-and-reconnects)
while the other keeps driving. Confirm that input resumes in the same seat.
After both finish, compare ranks, DNF entries and team scores on both
screens with the server result. [Replay the recording](../crates/direct/README.md#recording-and-replay)
in a fresh process and compare the result again.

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

Run CI manually from **Actions → CI → Run workflow** or with
`gh workflow run ci.yml --ref main`. Branch pushes and pull requests do not
start CI. Pushing a `v*` tag starts CI and the separate Release workflow
independently. CI permissions remain limited to `contents: read`.

The test job builds the synthetic preview producer and each platform's
receiver. Linux uses Xvfb and software Vulkan. Windows checks DX12 texture
exchange. Both jobs expect six releases. macOS compiles the Metal receiver.
All three run `cargo test --workspace`, including the Python session handshake.
See the [hardware validation matrix](archive/v5-alpha.md#platform-checks--验证矩阵)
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
   The [direct race guides](../crates/direct/README.md) ship in the archive.
   Build `direct-server` and `direct-client` separately from the tagged source.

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
sudo apt-get install -y build-essential pkg-config libasound2-dev libx11-dev libxkbcommon-dev libxkbcommon-x11-dev mesa-vulkan-drivers libvulkan-dev libsdl2-dev xvfb xauth

# Cross-target release build example (add the target first)
rustup target add x86_64-unknown-linux-gnu
cargo build --release --locked -p openkart-cli --target x86_64-unknown-linux-gnu
cargo build --release --locked -p openkart-rl-ffi --target x86_64-unknown-linux-gnu
```

### Cutting a release

1. Run CI manually on the intended `main` commit and verify that all three
   platforms and the cleanliness job pass before tagging it.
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
│   ├── race-core/           frame validation and CPU scene compilation
│   ├── race-engine/         race world, simulation and rendering
│   ├── race-host/           sessions, windows, input and audio
│   ├── renderer/            renderer API and preview example
│   ├── runtime/             desktop and headless compatibility API
│   ├── direct/              QUIC rooms, clients, recording and verification
│   ├── rl/                  headless training environments
│   ├── rl-ffi/              C and Python training interfaces
│   └── cli/                 `openkart` binary and config management
├── tutorial/                user-facing guides (English + 简体中文)
├── docs/                    task index, reference, design and testing
└── tools/audit-cleanliness.py
```

## Documentation workflow

- User-facing guides are bilingual pairs: `tutorial/<name>.md` and
  `tutorial/<name>.zh-CN.md`, each with the top language switcher
  `English | 简体中文`. Update both languages together.
- Start at the [documentation index](README.md). Reserve the top level for
  the index, architecture, roadmap and development guide. Put command
  behavior in `cli/`, external contracts in `integration/`, and content
  specifications in `content-v1/`. Use `gameplay/` for player-facing rules,
  `engine/` for implementation and `desktop/` for presentation.
- Put validation procedures in `testing/` and retired designs and migration
  records in `archive/`. Link new pages from both indexes or a reachable
  topic page. Run `python3 tools/check-docs.py target/debug/openkart` to
  catch broken links and unreachable pages.
- Write developer references in English. Use the `.zh-CN.md` suffix for
  Chinese pages. Keep configuration examples aligned with the tutorial.
- Commands in docs use placeholder selectors (`YOUR_TRACK`, `YOUR_KART`,
  `YOUR_CHARACTER`, `your_track_id`, and so on). Do not paste real third-party
  asset names or tables into examples or fixtures.
- Check generated Markdown renders cleanly and run
  `python3 tools/audit-cleanliness.py --strict` after documentation edits.

## License

OpenKart is dual-licensed under `MIT OR Apache-2.0`. By contributing, you agree
that your contributions are licensed under the same terms. See
[LICENSE-MIT](../LICENSE-MIT) and [LICENSE-APACHE](../LICENSE-APACHE).
