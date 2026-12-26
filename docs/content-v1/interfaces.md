# Content commands and library entry points

[Content v1](README.md) · [Diagnostics](#diagnostics) · [Implementation stages](tests.md)

The commands and signatures below are proposed interfaces. Expose a leaf
in help and schema discovery only when its stage passes. Preserve all
existing [player commands](../cli/reference.md) and [public APIs](../integration/public-api.md)
when content selection is absent.

## Tool commands

```text
openkart content validate DIR
openkart content pack DIR --output NEW_DIR
openkart content verify DIR
```

Implement the leaves under the machine transport in
[cli/src/machine.rs](../../crates/cli/src/machine.rs). Register `content`
in `protocol_path` and `schema`. Adopt `openkart.cli/1`, including parser
errors, `--json`, `--non-interactive` and existing help conventions.
Reject `--config` and stdin for these leaves. Resolve directory arguments
relative to the process working directory. Never consult environment-specific
client paths, user profiles, credentials, record directories or saved choices.

| Verb | Input | Successful result |
| --- | --- | --- |
| `validate` | Loose collection | Full source validation and inventory, with no output tree |
| `pack` | Loose collection and fresh output path | Full validation, [atomic publication](storage.md#publication) and verified inventory |
| `verify` | Packed collection | Full physical, logical and semantic verification, with no writes |

Each success prints one compact `openkart.content-report/1` object plus LF
to stdout, exit 0. No progress text on either stream. Use these exact keys
for all three commands. `operation` is the verb. `id` and `version` describe
the root. `packageSha256` is the root package digest. `manifestSha256` is
null for loose validation and a hex digest otherwise. Counts include
dependencies and exclude generated metadata. `packlets` counts physical
OKPK files and is zero for loose validation.

```json
{"schema":"openkart.content-report/1","operation":"validate","id":"example.ring","version":"1.0.0","packageSha256":"427bdb102d258e2d33b41a4516ae9ace2618cbac97e06bef10140052a96383c2","manifestSha256":null,"files":11,"packlets":0,"tracks":1,"karts":1,"characters":1}
```

## Player commands

```text
openkart list tracks|karts|characters --content DIR [--region REGION] [--search QUERY] [--json]
openkart run --dry-run --content DIR [SELECTION]
openkart run --content DIR [SELECTION] [--local-player | --headless --ticks N]
SELECTION = [--track ID] [--kart ID] [--character ID] [--laps N]
```

Choose exactly one local resource directory with `--content`, `--client` or
the corresponding YAML key. An explicit binding overrides the configured
directory. Player commands share profile resolution, video, audio, controls,
record policy, telemetry, share tokens and the [race launcher](../../crates/cli/src/lib.rs).

- List and select by qualified ID or a unique short name. Unset selectors
  use the first qualified ID in byte order. Laps default to the track.
- `run --dry-run` prints the race, record eligibility and execution options as JSON.
  It admits the numerical grid without requiring a GPU. Use `content validate`
  to inspect the whole tree.
- Standard speed uses modern parameters. Time attack and infinite boost
  use the shared lifecycle. A solo desktop race can export a KSV and save
  or load a best ghost. Multiplayer results never replace solo bests.
- `session`, `share make` and `run --share` use the same selection.
  `api race plan` requires exact qualified IDs. Bind the same local data
  at `simulate`, `capture` and `run --plan`. Plans omit local paths.
- Equipment, tuning, paint palettes, story scripts, animated actors and
  item tables require data absent from v1. Requests for them fail during
  preparation. Both [replay viewers](../integration/viewers.md) accept content scenes.
  Overview needs a unique track match. Chase also requires the recorded
  driver and matching competition metadata.

## Worked CLI sequence

Generate [the synthetic tree](example.md#generate-the-loose-tree) with
the default output first. Use a new pack output directory. These expected
commands are integration tests after C3. The 300-tick run is a smoke check.
[Test C1](tests.md#c1-static-race) covers a complete lap with steering.

```sh
openkart content validate target/content-example
openkart list tracks --content target/content-example --json
openkart run --dry-run --content target/content-example --track ring
openkart run --content target/content-example --headless --ticks 300
openkart-content-tools pack target/content-example --output target/content-release
openkart-content-tools verify target/content-release
openkart run --content target/content-release --track example.ring/ring --kart box --character pilot
```

The list contains `[{"id":"example.ring/ring","name":"Ring"}]`.
Check that `race.track` equals `example.ring/ring` and `race.laps` equals 1.

## Rust and training

Add these methods in `openkart-race-host`. Keep the existing
`openkart-runtime` and `openkart-rl` re-exports of the corresponding
owners. Do not change `RaceOptions`, `PreparedRace::load`, the training
row layout, the C ABI or Python bindings.

```rust
impl Race {
    pub fn load_content(
        root: &Path, track: &str, kart: &str, character: &str, laps: Option<u32>,
    ) -> Result<Self, String>;
}

impl PreparedRace {
    pub fn load_content(
        root: &Path, track: &str, kart: &str, character: &str, laps: Option<u32>,
    ) -> Result<Self, String>;
}
```

All three selectors are required by these constructors. Use `None` for
authored laps. A CLI internal overload accepts a pre-resolved collection
and optional selectors, avoiding a second scan and a source change between
listing and load. Preserve prepared-session reuse across
[Env::new](../../crates/rl/src/lib.rs), batch, rollout and world creation.
Typed errors convert to strings only at the public boundary.

## Direct rooms and recording

Each room has its own invitation directory. Build the matching binaries with
`cargo build --locked -p openkart-cli -p openkart-direct -p openkart-content-tools --bins`.
The [direct guide](../../crates/direct/README.md) covers private invitations,
fingerprint verification, reconnects and settlement recovery.

```text
direct-server [--rules FILE] --content DIR --kart ID --character ID IP:PORT COUNT TRACK NEW_INVITE_DIR
direct-client [--rules FILE] [--drive|--display] --content DIR --kart ID --character ID IP:PORT TRACK INVITE_JSON SHA256
direct-server --verify FILE --content DIR --kart ID --character ID
openkart run --content DIR --track ID [--kart ID --character ID] [--rules FILE] --connect IP:PORT --invite FILE --pin HEX
```

The direct tools require explicit selectors. The native window also accepts
catalog defaults when they match the host. Each machine resolves local
packages independently and uses the authored lap count. Require a room count of
2–8 with enough non-overlapping grid slots for the selected vehicles.
Use identical rules files to specify `rider` or `riders`, `contact` and
`teams`. Explicit per-seat selections override the default pair. Item play
requires pickup, effect and vehicle item data. Forbid lap overrides, headless execution and a second local driver
on connected runs. Standalone `--local-player` uses two free slots, one
desktop window with two chase views and the existing local kart contact
policy. Both views project the same committed race step. Each has its
own driving instruments and finish time. Show ranks once both finish.
Local play takes no invitation. Neither multiplayer mode writes solo records. Keep the existing invitation,
authentication, receipt and WAL behavior.
No client-supplied file, asset path or model bytes cross the network.

Use `watch.json` to follow the first car. On each machine, use a loose
tree or a packed release with all pinned leaves. A changed appearance or
music can pass. A missing dependency, invalid pin or different gameplay
digest prevents admission and leaves the invitation usable.

[Room preparation](../../crates/direct/src/room.rs) and
[record verification](../../crates/direct/src/room/record.rs) use the same per-seat driver loader and the [same agreement](runtime.md#race-identity).
[NativeClient::bind_display](../../crates/direct/src/room/native.rs)
checks the desktop selection against the worker before authentication.
The existing `race.okr` version 2 envelope carries the qualified track.
Supply the kart and rider locally. Verification checks agreement before
step zero and compares every accepted input batch, state and event digest
and final result. For client data keep using `direct-server --verify FILE DATA`.

Run `python3 crates/direct/tests/content_process.py` for two and eight
drivers over QUIC loopback, mixed formats, stdin input, spectator,
reconnect, rejection cases, independent verification and WAL recovery.

## Diagnostics

Tool failures use the existing [machine error envelope](../cli/reference.md#offline-machine-protocol).
Emit one JSON object and LF to stderr with empty stdout. `field` is the
offending flag or `logical/path#/json/pointer` using RFC 6901 escapes,
a logical path alone for a binary error, or null if no location exists.
Keep raw OS paths and file contents out of reports. Include the named
invariant and observed value or safe bound in `message`. No prompts.
Use the listed code, never parse prose to decide an exit.

| Exit | Codes |
| ---: | --- |
| 1 | `internal_error` |
| 2 | `usage` |
| 3 | `not_found` for a missing root, `missing_asset` for a missing required reference |
| 4 | `invalid_document`, `unsupported_schema`, `unsupported_feature`, `unsafe_path`, `duplicate_id`, `dependency_mismatch`, `invalid_glb`, `invalid_media`, `invalid_route`, `invalid_vehicle`, `limit`, `invalid_archive`, `digest_mismatch` |
| 5 | `already_exists`, `unsafe_target`, `stale_revision`, `busy` |
| 6 | `io_error` |

Check arguments, output safety, root marker, archive structure, index,
manifest and dependency identity, descriptor schema, referenced file
existence and integrity, format semantics, then cross-asset checks in that
order. Check the integrity of a packed document before parsing it.
Break ties by logical path, then JSON pointer in byte order. Report the
first failing stage and location. Required-but-absent fields use the
missing field's pointer. A present but unknown `schema` tag uses
`unsupported_schema`. A recognized tag in the wrong slot uses
`invalid_document`. During structural checks classify unsafe path spelling
as `unsafe_path`, repeated asset or dependency IDs in the same list as
`duplicate_id`, and resource ceilings as `limit`. Other shape failures
including duplicate JSON member names use `invalid_document`.
`retryable=false`. Set `committed=true` only if publication already
occurred before a later error. Reopen and verify that destination before
another attempt.

```json
{"schema":"openkart.error/1","command":["content","validate"],"code":"invalid_route","exitCode":4,"field":"tracks/ring/route.json#/sections/0/frames/0/forward","message":"Expected a horizontal unit vector","retryable":false,"committed":false}
```
