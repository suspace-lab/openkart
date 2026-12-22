# Content commands and library entry points

[Content v1](README.md) · [Diagnostics](#diagnostics) · [Implementation stages](tests.md)

The commands and signatures below are proposed interfaces. Expose a leaf
in help and schema discovery only when its stage passes. Preserve all
existing [player commands](../cli-reference.md) and [public APIs](../public-api.md)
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
openkart check --content DIR [SELECTION]
openkart run --content DIR [SELECTION] [--local-player | --headless --ticks N]
SELECTION = [--track ID] [--kart ID] [--character ID] [--laps N]
```

Route `run` and its existing top-level shorthand through the same
`RunArgs` parser. Add `content: Option<PathBuf>` to `RunArgs` and
`ListArgs`. Update all struct literals, preflight filters, flattened
arguments and help. Keep default construction working. Callers explicitly
constructing every field must add `content: None`. Dispatch in
[run_list and launch_race](../../crates/cli/src/lib.rs) before existing
YAML, room overrides and legacy selection code. With no `--content` use
the current path unchanged. Never infer a new source from `--client`.

- The explicit `--content` and `--client` flags conflict, even if the
  paths coincide. Ignore implicit YAML and profiles in content mode.
  Reject an explicit `--config`, profile, equipment or legacy stock file.
  Use built-in controls, audio and video defaults. No persistent
  configuration changes. Display locale mapping is `cn → zh-CN`,
  `tw → zh-TW`, `kr → ko-KR` and `auto/en/zz → en`.
- Reuse the current list text renderer, search filter and JSON array
  of `{id,name}`. Emit qualified IDs. Selection accepts exact keys from
  [the resolver](package.md#resolve-a-collection), never keywords or
  remembered aliases. If a selector is absent choose the first qualified
  ID of that kind in byte order. An empty kind is `missing_asset`.
- `check` runs gameplay preparation and checks slot 0, without starting a
  clock, opening a window or reading records. Print one text line
  `track=ID kart=ID character=ID laps=N records=off` with resolved IDs.
  Refuse execution options. `check` does not replace full validation.
- `run` accepts `--speed standard`, `--mode time-attack`, `--era auto`,
  `--records off` and `--ghost off` as the only supported values and
  defaults. No PB reads, writes, ghost playback or KSV recording.
  Use track laps unless overridden. Headless runs use the existing fixed
  throttle and 300-tick default. `--ticks` must be positive and requires
  `--headless`. Use the existing [summary](../cli-reference.md#headless-json-output-schema)
  with qualified IDs, no PB and `new_record=false`. Reaching the tick cap
  is a successful run, independent of lap completion.
- Desktop `run` accepts the existing window size, fullscreen,
  windowed and vsync options and `--local-player` for a second keyboard
  driver. See [direct rooms](#direct-rooms-and-recording) for online play. Reject unlisted content flags,
  including `--story`, `--record`, `--records-dir` and `--rules`.
  Refuse content on `session`, `share`, `replay`, `list equipment`,
  `tune` and existing `api` commands even when a struct is shared.
  Hide unsupported flags on those leaves. No change to share tokens.
- Before its enablement, return `unsupported_feature` for a recognized
  yet unavailable execution path. Reject use of unsupported option
  combinations before opening the source. Player commands retain exit 2
  for argument parsing and exit 1 for load or runtime failure. Prefix
  runtime diagnostics with `openkart: `. Success exits 0.

## Worked CLI sequence

Generate [the synthetic tree](example.md#generate-the-loose-tree) with
the default output first. Use a new pack output directory. These expected
commands are integration tests after C3. The 300-tick run is a smoke check.
[Test C1](tests.md#c1-static-race) covers a complete lap with steering.

```sh
openkart content validate target/content-example
openkart list tracks --content target/content-example --json
openkart check --content target/content-example --track ring
openkart run --content target/content-example --headless --ticks 300
openkart content pack target/content-example --output target/content-release
openkart content verify target/content-release
openkart run --content target/content-release --track example.ring/ring --kart box --character pilot
```

Expected list and check output, one line per command in that order.

```text
[{"id":"example.ring/ring","name":"Ring"}]
track=example.ring/ring kart=example.ring/box character=example.ring/pilot laps=1 records=off
```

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

Use one content room per invocation. Build the matching binaries with
`cargo build --locked -p openkart-cli -p openkart-direct -p openkart-content-tools --bins`.
The [direct guide](../../crates/direct/README.md) covers private invitations,
fingerprint verification, reconnects and settlement recovery.

```text
direct-server --content DIR --kart ID --character ID IP:PORT COUNT TRACK NEW_INVITE_DIR
direct-client [--drive|--display] --content DIR --kart ID --character ID IP:PORT TRACK INVITE_JSON SHA256
direct-server --verify FILE --content DIR --kart ID --character ID
openkart run --content DIR --track ID --kart ID --character ID --connect IP:PORT --invite FILE --pin HEX
```

Use authored laps and require explicit selectors. The server and all
clients resolve local packages independently. Require a room count of
2–8, at least that many slots, one shared kart and no contact, teams or
items. Forbid lap overrides, headless execution and a second local driver
on connected runs. Standalone `--local-player` uses slots 0 and 1, one
desktop window with two chase views and the existing local kart contact
policy. Both views project the same committed race step. Each has its
own driving instruments and finish time. Show ranks once both finish.
Local play takes no invitation. Content mode keeps solo records and
ghosts disabled in both cases. Keep the existing invitation,
authentication, receipt and WAL behavior.
No client-supplied file, asset path or model bytes cross the network.

Use `watch.json` to follow the first car. On each machine, use a loose
tree or a packed release with all pinned leaves. A changed appearance or
music can pass. A missing dependency, invalid pin or different gameplay
digest prevents admission and leaves the invitation usable.

[Room preparation](../../crates/direct/src/room.rs) and
[record verification](../../crates/direct/src/room/record.rs) use
`PreparedRace::load_content` and the [same agreement](runtime.md#race-identity).
[NativeClient::with_content](../../crates/direct/src/room/native.rs)
checks the desktop selection against the worker before authentication.
The existing `race.okr` version 2 envelope carries the qualified track.
Supply the kart and rider locally. Verification checks agreement before
step zero and compares every accepted input batch, state and event digest
and final result. For client data keep using `direct-server --verify FILE DATA`.

Run `python3 crates/direct/tests/content_process.py` for two and eight
drivers over QUIC loopback, mixed formats, stdin input, spectator,
reconnect, rejection cases, independent verification and WAL recovery.

## Diagnostics

Tool failures use the existing [machine error envelope](../cli-reference.md#offline-machine-protocol).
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
