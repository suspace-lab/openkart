# Integration and compatibility

[简体中文](public-api.zh-CN.md) · [Downstream checks](../testing/compatibility.md) · [Architecture](../architecture.md)

The table below maps common tasks to their entry points. For race execution,
specify the local `Data` directory with `--client`; see the [README](../../README.md).

## Choosing an interface

| Task | Entry point | Consumer responsibility |
|---|---|---|
| Launch a race, browse resources or manage profiles | [CLI](../cli/reference.md) commands `run`, `schema` and `api` | Discover each command. Re-read documents on revision conflicts |
| Show race progress or a dashboard | [Session](session.md) with `--events-v1` | Choose `lifecycle` for start and finish, `drive` for driving data. Subscribe to HUD and edges as needed |
| Drive from a controller | [RL](rl-env.md) actions for exact steps, session control and input for live driving | The live channels are experimental. Supply distinct event, control and input endpoints and respect episode and focus changes |
| Play or inspect a replay | `replay play`, `api replay inspect`, `api replay sample` | Sample at explicit times. Telemetry can coalesce steps and cannot reconstruct exact inputs |
| Receive live frames | [Preview](preview.md) via `--preview-v1` | Wait for the first frame to confirm support, release each lease and allow event-only fallback |
| Train or simulate batches | [Rust](../../crates/rl/README.md), [C](../../crates/rl-ffi/openkart_rl.h), [Python](rl-env.md) | Build `openkart-rl` or the FFI alone for CPU use. Static and dynamic tracks share the step API |

Check the installed binary without a pack.

```sh
openkart schema --json
openkart schema --command session --json
openkart schema --protocol openkart.hud/1 --json
```

Read the index's `protocol` per command. For `openkart.cli/1`, read success
JSON on stdout and use the exit code and structured stderr on failure.
Entries marked `legacy` retain their own output conventions. Use the machine
protocol for structured data; help text, translations and logs are display
output. An application can fall back to `run` when events are optional. When
external driving is required, return an error if a required channel is missing.

## Launcher integration

Use `schema` to inspect the installed binary and `api catalog pack` to inspect the selected pack.
Replace the path and region below. Other regions are `kr`, `tw`, `en` and `zz`.
For open content, replace `--client DIR` with `--content DIR`.

```sh
openkart schema --command api.catalog.pack --json
openkart api catalog pack --client "/path/to/Data" --region cn --json
```

| Task | Command or fields | How to use the result |
| --- | --- | --- |
| Populate a speed selector | `speeds`, `defaultSpeed` | Keep the returned order. An empty list has a null default. Disable the selector in that case. Pass `--speed auto` to request the pack default |
| Select a mode and era | `modes`, `eras`, `defaultEra`, `eraBySpeed` | For automatic era selection, look up the speed ID in `eraBySpeed`. Validate the combination before launch |
| Find a kart, character or track | `api catalog list --kind karts`, `characters` or `tracks` | Supply the same source and region. Save `items[].id` and page with `nextOffset` |
| Find equipment | `counts.equipment` → `api catalog list --kind equipment --category TAG` | Only offer categories present in `counts.equipment`. Pass the selected key as `TAG`. Distinguish kart variants with `kartItemIds` |
| Generate thumbnails | [`api render preview`](viewers.md) | Use singular `kart`, `character` or `track` for `--kind`. Supply an exact ID, size and a new absolute PNG path |
| Rotate a kart or change equipment | [`session --host hosted --showroom`](viewers.md) | Inspect `hosted.requires`, `control.args.setDisplay` and `control.args.orbit` in `schema --command session`. Follow the [shared texture rules](preview.md) for composition and release |
| Validate a race | `api race plan` or `run --dry-run` | Use the former for a structured spec and the latter for player flags and inherited settings |

The `--speed` enum in `schema --command run` spans multiple packs. Follow `valuesFrom.command`
to `api.catalog.pack`. Read the options from the response key named by `valuesFrom.field`
and the default from `defaultField` when present. On older builds without `valuesFrom`,
call `api catalog pack` directly. Avoid parsing errors from invalid speed probes.
A modern pack might default to `standard` and a classic pack to `l1`.

For transparent showroom overlays, inspect `preview.hosted.showroomAlpha`.
Use premultiplied blending for `premultiplied`. For a missing field or `unspecified`,
verify the imported pixels first. Copying to an opaque window overwrites the background.

## From catalog lookup to a simulation in Python

Run the [Python 3.9+ example](../../examples/catalog_race.py) from the repository root.
It uses only the standard library. Supply the Data path and substitute IDs from
your pack if needed.

```sh
cargo build --locked -p openkart-cli
python3 examples/catalog_race.py --binary target/debug/openkart --client "/path/to/Data" --region cn --track village_R01 --kart cotton4 --character dao
```

The example prints each command and its JSON input to stderr before execution.
It reads the default speed and catalog revision with `api catalog pack`. Pass `--speed` to select another available grade.
It then calls `api catalog list`, `api race plan` and `api race simulate`.
Read `resolved` and `result` from the single JSON document on stdout.
The simulation disables records. A `tickLimit` outcome means it reached 300 ticks.

- Save exact IDs. For the same pack and locale, tracks, karts and characters
  follow the same [display order](../cli/reference.md#openkart-list) in the menu, `list` and the API. Searches rank matches
  first. Older menu numbers may change. Filtered menus retain original numbers
  while API offsets count from zero in the filtered results. Use `--kart-item-id`
  to select a row from `kartItemIds` for an ambiguous model.
- Supply an explicit region. Follow `nextOffset` until the ID is found or the
  offset is null. Restart on a change of `catalogRevision` across pages, kinds or plan.
- Check the exit code first. An unknown track ID gives exit 3 and a structured
  `not_found` error on stderr from `api race plan`. An unmatched track in
  `run --dry-run` gives exit 1 and a text diagnostic. On success, `list --json`
  returns an array and `api catalog list` returns an object with `items`.

## Native race clients

`Race::add_local_driver` registers additional keyboard controls.
`Race::follow_field` takes a desktop `session::feed::RaceFeed` that starts
the source, forwards controls and resets, and polls for `FieldUpdate`.
The source must implement `Send + Sync + 'static` so the race can still cross
thread boundaries. Each update contains the full starting grid. A spectator
has no input slot.
A receipt contains official ranks in starting order. See [direct races](../../crates/direct/README.md).

`RolloutFrame` now carries display data including clock, countdown, camera
and road normal. Use `..Default::default()` in partial Rust literals.
Code constructing `Summary` directly must also supply `ranks` and `team_scores`.
The JSON summary omits absent standings. The training observation width is unchanged.

When updating Rust callers, review the following changes to internal types.

- Existing `openkart_runtime::host::RaceEngine` adapters can keep their solo
  implementations. Ordinary multi-driver batch stepping needs
  `race_attach_drivers` and `race_peer_inputs`. Remote projection consumes
  authoritative `RolloutFrame`s; adapters that need to read these frames from
  the engine implement `race_driver_frames`. Desktop races with additional
  local human drivers also call `race_enable_car_contact` after attachment so
  the cars can collide; remote rooms do not enable contact through this
  local-human path. These internal adapter operations return an unsupported
  error by default.
- `openkart_cli::RunArgs` adds `local_player`, `connect`, `invite`, `pin` and
  `rules`. Use `..Default::default()` to leave these options off.
- `openkart_direct::transport::Hello` adds `predict_grid` for accepted inputs
  and `render_grid` for full driver frames. Set both to `false` for the usual
  automated client. Initialize `NetworkSnapshot::frames` to an empty vector
  when no driver frames are requested.
- Exhaustive matches on `Reliable` must handle `Applied`, which carries
  the commands used for one step in starting order. Use matching builds
  on both ends. Direct protocol compatibility across revisions is unverified.

## Stability

[Shared race world architecture](../engine/multiplayer.md) documents the implemented
shared world and direct protocol alongside design targets. Their Rust types
and network settings remain internal. Use matching builds for direct rooms.

- **Stable**. Preserve documented command behavior, flags and exit codes.
  Machine schemas, `openkart.session/1`, `openkart.drive/1`, `openkart.hud/1`,
  `openkart.edges/1` and the C ABI each follow their own major version.
  Preview v1 preserves frame and release layouts. Probe platform support separately.
- **Experimental**. Wheels, control and input v1, hosted rendering and DX12
  preview may change. Check `stability` and platform documentation even for
  numbered interfaces. Pin a tested build and allow disabling optional features.
- **Internal**. Direct use of race-core, race-engine, race-host, physics,
  rules, pack decoders, replay parsers, native UI, HUD internals, Bevy worlds,
  render graphs, GPU handles and diagnostic flags requires tracking source
  changes. Stability guarantees apply to documented interfaces; Rust visibility
  and wildcard re-exports do not change the status of internal items.
  There is no general plugin ABI, custom track loader protocol or replaceable
  physics backend.

### Rust, C and Python

Use dependencies from the same tag or revision. Within 5.x, maintain source
compatibility for the documented calls below. Recompile Rust clients on
upgrade. Rust object layout and dynamic linking are outside this guarantee.

- `openkart-rl` exposes `PreparedRace::load`, `RaceOptions`, `Region`, `Env`,
  `VecEnv`, `Batch`, `Action`, `Observation`, `Status`, `Step`, `Snapshot`
  and their documented step, reset and snapshot operations. Restore only on
  the original environment. Replay the input prefix on dynamic tracks.
- Preserve `openkart-runtime` race loading, desktop and headless execution,
  `PreparedRace::session` and `rollout`, `NativeSession`, `HeadlessSession`,
  `InputEdge`, `action` and driving types in `session`. Keep existing resource
  access and type identity with `openkart-renderer` for `HeadlessRaceHost`
  and `RolloutFrame`. Both legacy packages enable desktop dependencies.
  See the [external caller](../../tools/compat/client.rs). On a committed step
  with a delivery failure, follow the error's `retry_delivery` instruction.
  Resending input can advance another step.
- Query `okrl_v1_describe` or Python `describe()` for ABI, action bits, widths,
  feature and reward revisions. Preserve `okrl_v1_*` signatures, operation
  numbers, buffer units, thread ownership and the Python `Env` calls and
  return layouts. Ticks are 16 ms. Raw rows contain 48 + 7 float32 values,
  policy rows 40 + 40 + 6. Check the [column order](rl-env.md) and policy
  revisions even when widths match.

## Evolving a contract

1. Add optional outputs within a protocol major. Readers ignore unknown
   response fields and session events. Writers send only supported fields.
   Changing meanings or units, reusing bits, operations or columns, or
   requiring new inputs needs a new major or a separate interface.
2. Before removing a stable entry point, document its replacement, deprecation
   version, migration example and intended removal version in the reference
   and release notes. Keep the old path until the next relevant major.
   Track CLI, protocol and ABI versions independently. Keep older configs,
   profiles, records and replays readable. Test old files and provide migration
   instructions when changing formats.
3. Run [downstream checks](../testing/compatibility.md) with unchanged clients and expected
   values. Check standalone CPU and combined desktop builds separately.
   Keep window, audio and GPU types out of training interfaces. Prefer existing
   commands, messages and Rust types for extensions.
