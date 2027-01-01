# Player profiles

**English** | [简体中文](player-profiles.zh-CN.md)

## Create a driver and try one race

The YAML config selects the default profile. The profile stores the selected kart, driver, rider gear and progress. Its garage stores plates, parts and upgrades by model. Start with a
[configured pack](getting-started.md#3-discover-your-local-pack). Use the
full IDs from the first two commands for KART and DRIVER.

```sh
openkart list karts
openkart list characters
openkart profile init player.json --kart KART --character DRIVER
openkart profile show player.json
openkart run --dry-run --profile player.json
```

`profile init` creates a file. Skip it if you already have a profile.
Compare the saved selection from `profile show` with the preview's
`race.profile`. If they match, run `openkart run --profile player.json`.
This leaves the default profile unchanged. Next, try [appearance](#vehicle-appearance)
or [tuning](#tune-your-kart).

## Make this driver the default

To switch the default in an existing config, run
`openkart profile use --profile player.json --dry-run` first. Remove
`--dry-run` to commit. The CLI checks the profile and any existing garage, then stores the profile’s absolute path in YAML. Use `openkart profile use --clear` to remove only the reference.
Comments and other keys stay intact. For unsupported YAML, edit the
top-level key manually. Relative paths in YAML start at its directory.
For a new config, use `openkart config init --client DATA --profile player.json`.

```yaml
profile: player.json
```

## File and precedence

```json
{
  "format": "openkart.profile/1",
  "nickname": "Snow",
  "kart": "KART",
  "character": "DRIVER",
  "equipment": {"colorId":"PAINT", "skidMarkId":"MARK"}
}
```

The corresponding garage entry in `player.json.garage.json` holds the license plate. Paint and skid marks stay with the rider.

```json
{
  "KART": {
    "equipment": {
      "plateId": "PLATE"
    }
  }
}
```

Save a nickname with `openkart profile edit --profile player.json --nickname "Snow"`.
Pass `""` to clear it. For a local race, `--nickname` overrides the profile.
If neither supplies a name, the game uses `openkart`. Share codes omit nicknames.
Direct rooms use the host's roster. Blank names use the seat number, such as `Player 2`.

Only `format` is required to save a file. With a profile active, both the kart
and character must be selected after merging. An unresolved choice stops the
run. Supply `--kart` or `--character`, set YAML defaults, or specify the matching
equipment row. Track selection keeps the usual pack default. Without a profile,
the original automatic selections still apply.

- `kart` and `character` accept exact asset keys or display names. Use
  `equipment.kartItemId` to disambiguate multiple rows for the same model.
  Performance and pet builds can infer a unique row.
- `riderColor` is an optional integer palette ID for the driver alone.
  `equipment.colorId` paints both kart and rider. `--rider-color` wins.
- `equipment` accepts the complete [equipment object](../docs/gameplay/race-equipment.md#loadout-fields),
  including older garage families, pets, clothing, decals, lights and effects.
  `ridColorId` paints live and podium name cards. `rpLucciBonusId` scales supplied
  room awards. `specialKitId` stores the selection. The AI team and boss modes
  required to spend a kit are unavailable in regular races.
- `stockExceed: true` clears a lower-priority Exceed change. Omit it to inherit.
  Do not combine it with `equipment.exceed` in the same file.

The highest priority is explicit run flags, followed by `--race-equipment`,
the selected profile, YAML `loadout.byKart`, then `loadout.default`. Each supplied
equipment field replaces the whole field. Lamp and coating variants are
mutually exclusive. Changing karts keeps rider gear and loads the destination kart’s garage entry.
`--profile FILE` replaces the configured file. `--no-profile` skips it.
`--no-loadout-defaults` skips both YAML equipment layers.

## Edit and verify

```sh
openkart profile init converted.json --race-equipment legacy.json
openkart profile show player.json
openkart profile edit --profile player.json --set 'character="DRIVER"' --set 'equipment.plateId="PLATE"'
openkart profile edit --profile player.json --unset equipment.plateId
openkart run --dry-run --profile player.json --ghost off --track TRACK
```

`init` refuses to overwrite files. Use `profile edit` for existing files. `--set` accepts a JSON value per field. Quote structured JSON for your shell. `--unset` restores
inheritance. Each changed file is replaced atomically after schema validation.
`show` and `run --dry-run` can use the configured file when the path is omitted.
`run --dry-run` boots the same simulation without driving or saving. Its JSON reports
the merged selection, official personal-best eligibility and planned execution options. Performance upgrades and flying pets allow personal bests and ghost saving.
The race summary records the loadout and `performanceModified` in `race_metadata`.

The [driving era](../docs/gameplay/driving-eras.md) defaults to `auto` by speed.
For a cross-era comparison, try `openkart run --dry-run --profile player.json --speed s1 --era modern`.
A shared `auto` follows speed overrides. Use `--era auto` to clear a fixed shared era.

## Vehicle appearance

`run`, `profile edit` share `--skid-mark`, `--exhaust`,
`--tail-light`, `--wrap`, `--color`, `--plate` and `--decal`. Paint affects
both kart and rider. Use `run` for a one-race override.

Run options belong after the explicit command. Root shorthand works only without a subcommand. Select a vehicle explicitly to change it. Appearance edits keep inherited vehicles and unchanged files are left intact. Preview never prompts or reads or writes saved choices. Use exact IDs for ambiguous matches.

```sh
openkart tune show --kart KART --section appearance
openkart profile edit --profile player.json --character DRIVER --tail-light LAMP --wrap WRAP
openkart profile edit --profile player.json --skid-mark MARK --exhaust EFFECT --dry-run
openkart run --dry-run --profile player.json --ghost best
```

Use local IDs, names or keywords. The list filters by engine grade. Saving
also checks slot locks, mounts and assets. Use exact IDs for ambiguous matches. Editors select the correct tail-light and wrap fields
and replace any previous generation's selection.

`profile edit --profile FILE --set PATH=JSON` edits remain offline. Appearance flags need a
configured pack or `--client`. They apply after field edits and the file is
saved only after validation. Use `profile edit --unset` on the stored field to restore
inheritance. Cosmetic changes alone retain official PB eligibility and allow
`--ghost best`. Use `run --dry-run` to include YAML defaults in the verdict.

## Tune your kart

Inspect the selected model first. The two edits below target different vehicle
families. Use the command that fits your kart.

```sh
openkart tune show --kart KART
openkart tune show --kart KART --section skills --json
openkart profile edit --profile player.json --tunes KEY_A,KEY_B,KEY_C --tier max
openkart profile edit --profile player.json --wrap WRAP --parts top --level max --research all --skills SKILL_A,SKILL_B,SKILL_C --points max --exceed stock
openkart run --profile player.json --ghost off
```

Both commands accept `--client`, `--region`, `--kart` and `--kart-item-id`.
Use `--section tunes|skills|parts|exceed|appearance` for details. Choose by ID, key,
local name or unique substring. Add `=N` to individual choices for a specific
tier or point count. The default is the highest supported tier.
`--level max` sets the budget without assigning skills. Research is inferred
for a new build or retained when editing existing skills. `--parts top`
requires four unlocked slots and ranks supported items with local parameters by
rarity then tier. `--exceed stock` uses the original kart. Automatic type changes
are unavailable because the local type table supplies only part of a driving
profile. The legacy explicit selection remains available.

`profile edit` accepts `--dry-run` to preview and `--reset-performance` to clear previous performance
choices and the dependent classic coating slot. Independent cosmetics survive.
The editor verifies the selection with ghosts off and saves pack-relative IDs and point allocations. Check the final
combination with your actual race flags and YAML defaults before driving.

## Copy a finished race

After the results and audio finish, press **C** to copy
`openkart run --share TOKEN`. The window title confirms the copy. If the
clipboard fails, use the command printed in the terminal. On selection-based
desktops, paste before closing the game.

Inspect the URL-safe Base64 JSON with `openkart share decode TOKEN`. It is
readable by anyone with the token. It contains the effective profile (including
any explicit Exceed fields), track, laps, speed, era, mode and region. It excludes local paths, replay files, records, controls, display and
audio settings. Playback defaults to off for shared runs. Supply any external stock file
locally. Recipients need a compatible pack. The shared run ignores their profile
and YAML equipment, uses their own client, and accepts explicit run overrides.

## Offline automation

Run `openkart schema --json` for the command index and
`openkart schema --command api.profile.patch --json` for the patch fields.
Set `PROFILE` and `CFG` to separate absolute paths in an existing directory.
Prepare a new partial profile and a new YAML file without opening a pack.

```sh
printf '%s\n' '{"format":"openkart.profile/1"}' |
  openkart api profile create --profile "$PROFILE" --input -
printf '%s\n' '{"client":"PACK","region":"auto"}' |
  openkart api config create --config "$CFG" --input -
openkart api profile read --profile "$PROFILE"
openkart api config read --config "$CFG"
openkart api config set-profile --config "$CFG" --profile "$PROFILE" --dry-run
```

Replace `PACK` with your client path. The YAML or JSON input requires
`region` and one nonempty path (`client` or `content`). Creation protects existing files.
Only supplied settings are written. The config revision covers only the YAML bytes. Reading the config leaves references untouched. The profile revision covers both the profile and its garage. To bind the profile, replace `--dry-run`
with `--if-revision "$REV"` using the config preview's `revision`. To detach
it, replace `--profile "$PROFILE"` with `--clear` and preview again.

For a profile edit, save this JSON as `patch.json`. It sets a string selector
and removes a color override. Leave either collection empty if unused.

```json
{"schema":"openkart.profile-patch/1","set":{"character":"DRIVER"},"unset":["riderColor"]}
```

```sh
openkart api profile patch --profile "$PROFILE" --input patch.json --dry-run
openkart api profile patch --profile "$PROFILE" --input patch.json --if-revision "$REV"
```

Use the **profile preview's** revision for the second command. Review
`changes` before committing. A stale revision fails even for an identical
edit. Reread after conflicts. These operations check document structure
offline. See the [machine protocol](../docs/cli/reference.md#offline-machine-protocol)
for file limits, streams and exit codes. Existing commands keep their output formats.

## Direct profile edits

Select an existing profile explicitly or through YAML. An edit can update both the profile and its garage. These examples preview an offline
change and an appearance change against an inherited kart.

```sh
openkart profile edit --profile "$PROFILE" --unset riderColor --set 'character="DRIVER"' --dry-run
openkart profile edit --config "$CFG" --default-profile --plate "$QUERY" --dry-run --explain --json
openkart api catalog pack --client "$PACK" --region "$REGION"
openkart api catalog list --client "$PACK" --region "$REGION" --kind karts --search "$QUERY"
```

Repeat `--set PATH=JSON` or `--unset PATH` for distinct fields. Omit pack
flags for offline edits. Use `--kart`, `--character`, `--skid-mark`,
`--exhaust`, `--tail-light`, `--wrap`, `--color`, `--plate` and `--decal` for
names or keywords, or append `-id` to select an exact catalog ID. Use
`--rider-color` for a numeric override. Ties return up to five candidates
with `hintArgv` fragments. Review them and replace the ambiguous option.
Explicit `--kart-item-id` selects a vehicle row. Appearance alone leaves
an inherited vehicle unbound.

For performance use `--tunes KEY[=TIER],...` with optional `--tier`,
`--parts top` or `--parts SLOT=ID,...`, `--level` (number or `max`),
`--research` (number or `all`), `--skills KEY[=POINTS],...` with optional
`--points`, or `--exceed stock`. Missing tiers and points default to the
highest available value. Check the point budget. Use `--reset-performance`
separately to remove performance fields and the classic coating slot.
Independent cosmetics survive.

The editor checks the profile against the garage without starting a race
or reading records. `--dry-run` never writes. `--explain` includes the patch
and context and still commits unless previewing. Use `--json` to read the
file change, then replace `--dry-run` with `--if-revision "$REV"` using
the preview revision. The profile revision guards the edit.

The player menu and `profile edit` keep a sparse garage beside the profile.
The default `config.player.json` uses `garage.json`. Other profile paths append
`.garage.json`. Only models with vehicle changes need entries. When you switch
back, the model recovers its parts and appearance. Returning it to stock removes
its entry. The profile keeps the selected stock kart’s explicit row alongside its model ID and rider equipment.
Both `profile show` and `api profile read` include the selected garage build.
Use `tune show` for the current kart’s tuning tables. For `tune show`,
`api profile read` and cross-kart `api tune compile`, `--profile FILE` overrides
the active profile. Keep the same profile for reading and compilation. Creation
and patching still require an explicit file.
The next save moves legacy vehicle equipment into the garage, keeping any
existing build for the same key. Back up both files to move all builds.
An unbound player also uses the active garage when compiling a build.
Replay the complete output of `api tune compile` or the `explanation.patch` object from `profile edit --dry-run --json --explain`. Keep the optional `kartBindings` so legacy names and
row-only selections continue to identify the same model during replay.
See [catalog and compilation](../docs/cli/reference.md#local-catalog-and-garage).
