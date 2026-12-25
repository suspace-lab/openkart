# Local race equipment

The [player profile](../../tutorial/player-profiles.md) stores this entire object under `equipment`. The original flat file still works with `--race-equipment`.

A race equipment file selects catalog rows from the local pack. The desktop
runner and headless runner resolve the same selection from the pack's ItemTable.
Supply a local `Data` directory you have the right to use. The command
`openkart list equipment --category <category>` shows the rows available there.

```sh
openkart --client /path/to/Data --kart YOUR_KART --ghost off \
  --race-equipment loadout.json
```

The top-level JSON object is `RaceEquipmentSelection`. All fields are optional;
unknown fields are errors. `kartId` is an alias for `kartItemId`. An item
selector accepts either a JSON integer in `0..=65535` or a string containing an
ID, localized name, or internal resource name when the local table provides
one. Catalog IDs and names are pack-relative.

## Loadout fields

| JSON field | Type | Meaning and constraints |
| --- | --- | --- |
| `kartItemId` (`kartId`) | integer `u16` | Selects the ItemTable kart row for the build when `--kart` is omitted. If `--kart` is supplied, the item row must match that kart model. Garage or pet selections require it. If no cosmetic field is present, supplying it enters the explicit-build path; by itself it does not change physics. |
| `characterId` | item selector | Selects a rider row matching the chosen character model. `--character` takes precedence. |
| `factoryAbilities` | array of integers `u16` | Player factory/enchant selections encoded as `group * 100 + tier`. Use the supported groups and tiers shown by `tune show`. Each group may appear once. A kart with authored default factory abilities keeps them and does not accept a player socket. |
| `classicProgression` | object `{level, points}` | `level` is an integer `u8` in the supported level range. `points` contains four integer allocations within the level budget. Only catalog engine grades 0–6 support it. |
| `classicCoatingSlot` | integer `u8` | Selects an unlocked classic finish using the pack's progression table. Requires `classicProgression` and engine grade 3–6. It cannot be combined with a manual coating field. |
| `xV1Parts` | object with optional `engine`, `handle`, `wheel`, `booster` entries | Each entry contains `{family, slot, itemId, value, grade}`. `family` is `x` or `v1`, `slot` is a string matching its object key, `itemId` and `value` are `u16`, and `grade` is `u8`. X uses engine grade 7 and SKU 1; V1 uses grade 8 and SKU 2. The selected family, slot, SKU, score range, grade step, and BodyParam slot lock must match the local tables. X/V1 parts cannot be combined with Xun parts, Exceed, or progression from another family. |
| `xunParts` | object with optional `engine`, `handle`, `wheel`, `booster` item selectors | Selects replaceable grade-9 parts from their individual ItemTable categories. Omitted slots keep their authored stock values. A parameter row alone is insufficient without an item row. |
| `plantParts` | object with optional `engine`, `handle`, `wheel`, `booster` item selectors | The older four performance slots. Uses `tuneEnginePatch` (43), `tuneHandle` (44), `tuneWheel` (45), and `tuneSupportKit` (46). Requires engine grade 0–6 and authored Time Attack definitions; it cannot be combined with modern X/V1 or Xun garage parts. The older Plant environment-map selector and P2626 explicit-build path are unavailable. |
| `xunProgression` | object `{level, research, skills}` | Grade-9 speed karts only. Both `level` and `research` are `u8` values within the supported ranges. See `tune show` for budgets. `skills` contains three `{id, points}` objects. Nonzero skill IDs must be unique, ID 0 requires 0 points, and the total must fit the level budget. A skill also has to belong to an open research row. |
| `exceed` | object `{upgradeLevel, change}` | `upgradeLevel` is integer `u8` and must be 5. `change` is `{typeId, fields}` where `typeId` is integer `u8` and `fields` contains exactly the 21 non-negative finite numeric values listed below. Requires a compatible grade-9 speed kart, an Exceed type and rules in the local pack, and an eligible catalog row. When `xunProgression` is supplied, its level must match `upgradeLevel`. |
| `petId`, `flyingPetId` | item selector | Select independent ordinary pet (category 21) and flying-pet (category 52) rows. Both use the explicit-build path and require `kartItemId`. An ordinary pet adds the rider attachment model. A flying pet also needs its localized parameter definition; its physics deltas apply to the equipped driver even when hidden. The pack’s `inGameFlyingPetVisible` content entry (`enable`) controls rendering for all drivers in solo races, rooms and spectator views. If absent, flying pets are hidden by default. Only when the entry is absent, set `OPENKART_SHOW_FLYING_PET=1` to show or `0` to hide them locally. When enabled, the pet launches at countdown 2, reappears as a follower after movement and resets on Retry. |
| `colorId`, `plateId`, `decalId`, `uniformId` | item selector | Select the authored palette, plate, kart decal, or rider costume. `colorId` applies to the kart and rider. A plate row must honor the kart's fixed plate restriction. |
| `goggleId`, `headBandId`, `headPhoneId`, `handGearLId`, `balloonId`, `auraId` | item selector | Select authored rider or vehicle-mounted decorations. |
| `ridColorId`, `specialKitId`, `rpLucciBonusId` | item selector | These rows can be listed, but desktop solo races reject them because their consumers are outside the current solo race path. |
| `skidMarkId`, `partsBoosterEffect12Id`, `partsTailLampId`, `partsTailLamp12Id`, `partsCoatingId`, `partsCoating12Id` | item selector | Select the same skid, exhaust, tail-light, and coating cosmetics as the CLI shortcuts below. The `partsTailLamp` and `partsTailLamp12`, or `partsCoating` and `partsCoating12`, categories are alternatives; do not supply both variants of one slot. |

`classicProgression.points` follows the existing four-stat budget. The optional
classic finish comes from `kartLevelClient.xml`, which checks the selected
vehicle's level before resolving the environment-map texture.

The required `exceed.change.fields` are:

```text
chargeInstAccelGaugeByBoost        chargeInstAccelGaugeByGrip
chargeInstAccelGaugeByWall         instAccelFactor
instAccelGaugeCooldownTime         instAccelGaugeLength
instAccelGaugeMinUsable            instAccelGaugeMinVelBound
instAccelGaugeMinVelLoss           useExtendedAfterBoosterMore
wallCollGaugeCooldownTime          wallCollGaugeMaxVelLoss
wallCollGaugeMinVelBound           wallCollGaugeMinVelLoss
chargeInstAccelGaugeByWallAdded    chargeInstAccelGaugeByBoostAdded
chargerSystemBoosterUseCount       chargerSystemUseTime
chargeBoostBySpeedAdded            driftGaugeFactor
chargeAntiCollideBalance
```

Unknown names, missing values, extra values, non-numeric values, negative
values, and non-finite numbers are rejected. The resolver also compares the
wall-charge amount, Charger count, and gauge-length relationship with the
selected local Exceed table. The local type table is incomplete. For audited CN P3563 stock
vehicles the existing physics core supplements missing BodyParam fields from
built-in driving profiles, including vehicle-specific corrections. The
profile editor never synthesizes a complete type change from this table.

## Cosmetics and selection order

Time Attack and Infinite Boost accept cosmetic-only loadouts with any supported
ghost mode. Cosmetic-only selections keep stock physics and the ordinary record
identity. The four CLI shortcuts are also cosmetic-only:

| CLI | JSON field | `list equipment --category` value | ItemTable category |
| --- | --- | --- | --- |
| `--skid-mark` | `skidMarkId` | `skidMark` | `skidMark` (27) |
| `--exhaust` | `partsBoosterEffect12Id` | `partsBoosterEffect12` | `partsBoosterEffect12` (78) |
| `--tail-light` | `partsTailLampId` or `partsTailLamp12Id` | `partsTailLamp` | V1 `partsTailLamp` (69), Xun `partsTailLamp12` (77) |
| `--wrap` | `partsCoatingId` or `partsCoating12Id` | `partsCoating` | V1 `partsCoating` (68), Xun `partsCoating12` (76) |

In `~/.openkart/config.yaml`, use `loadout.default` for a baseline and
`loadout.byKart` for model-specific overrides. Within each field, precedence
from highest to lowest is CLI shortcut, `--race-equipment` JSON, profile, matching
`byKart`, then `default`. Higher sources replace only the slots they supply;
a tail-light or wrap from a higher source replaces the corresponding category
selection. The selected kart's compatibility and authored mount/slot locks are
checked when the race loads.

```yaml
defaults:
  kart: your_kart_id
loadout:
  default:
    skidMarkId: MARK
  byKart:
    your_kart_id:
      partsBoosterEffect12Id: EXHAUST
      partsTailLamp12Id: LAMP
      partsCoating12Id: COATING
```

The skid mark replaces the rear-wheel drift texture. Exhaust effects use the
kart's authored booster mounts. Tail-light color applies to existing light
trails. A coating selects the authored environment-map texture and applies it
to the model batches. If a primary cosmetic resource is missing, the runtime
reports the fallback it used. Coating resources 0 and 255 are unsupported.

Classic finishes, V1/Xun wraps, tail-lights, and exhausts use their authored
local tables and selected kart mounts. `--rider-color <ID>` is a separate
override for the rider palette. It overrides profile `riderColor` and leaves the kart paint unchanged.

## Physics, ghost, and record eligibility

Performance upgrades, parts and flying pets can save a PB and ghost under
the same competition key as stock vehicles. The PB and ghost carry the
equipment selection, factory abilities and `performanceModified` flag.
Cosmetics alone leave that flag false. Use `--ghost best` for local playback.
An explicit KSV challenge disables PB saving. Use `--records off` to disable
local record access or `--records-dir DIR` for separate storage.

The native runtime currently supports only `time-attack` and `infinite-boost` for
equipment. P2626 accepts stock vehicles in ordinary time attack only, so it
rejects explicit equipment builds.

## Known unavailable selections

- `namePaint`, a special ability, a double-use card, per-plate text, and plate
  font customization have no supported field or CLI option.
- `specialKitId`, `rpLucciBonusId`, and `ridColorId` resolve to catalog rows
  but are rejected in desktop solo races.
- `plantParts` cannot select the old environment-map coating, and P2626 does
  not admit explicit equipment builds.

## Equipment sweep

Run fixture-free trigger scenarios and the original-pack scan separately. The
scan reads ItemTable rows, regional overrides, and equipment tables from each
provided local `Data` directory. Set any of the six supported variables:
`OPENKART_TEST_P3563_DATA`, `OPENKART_TEST_P872_DATA`,
`OPENKART_TEST_P1141_DATA`, `OPENKART_TEST_P1243_DATA`,
`OPENKART_TEST_P1616_DATA`, or `OPENKART_TEST_P2626_DATA`. The tuning scan
requires `OPENKART_TEST_P3563_DATA`.

```sh
cargo test -p openkart-race-host --features desktop --lib equipment_trigger_handlers

OPENKART_TEST_P3563_DATA=/path/to/p3563/Data \
OPENKART_TEST_P872_DATA=/path/to/p872/Data \
cargo test -p openkart-race-host --features desktop --lib original_pack_equipment_sweep -- --ignored --nocapture
```

The scan writes `openkart-equipment-sweep.md` in the system temporary directory unless
`OPENKART_TEST_EQUIPMENT_REPORT` names another file. Entries in
`crates/race-host/src/host/tests/equipment_sweep/known.tsv` identify findings by pack,
category, item ID and issue. Ranges represent consecutive IDs with that finding.
The test allows resolved findings to disappear and fails on new findings or
unclassified keys. An optional `OPENKART_TEST_EQUIPMENT_LEDGER` file records
observed issue IDs for review. Set `OPENKART_TEST_EQUIPMENT_CATEGORIES` to a
comma-separated list of ItemTable tags to rerun only those categories.

The physics comparison uses the configuration words sent to the simulation.
The visual comparison checks decoded stock paint, skid and pet texture inputs,
and pet attachment topology before GPU upload. The trigger scenarios feed fixed
frame observations to the shared countdown, following, drift, boost, collision
and full-gauge handlers. Findings for unavailable slots and missing original
members appear in the same report with their item identity. Room, team, item-mode
effects and commerce are outside this sweep.

Run the P3563 tuning sweep with the same Data fixture.

```sh
OPENKART_TEST_P3563_DATA=/path/to/p3563/Data \
cargo test -p openkart-race-host --features desktop --lib original_pack_tuning_options -- --ignored --nocapture
```

The tuning report defaults to `/tmp/openkart-equipment-tuning.md` and can be
redirected with `OPENKART_TEST_TUNING_REPORT`. It covers classic level rewards
and point tiers, all X/V1 score variants, Xun part IDs and research point tiers,
Exceed type and level admission, and factory effects. The baseline records
individual tuning failures and their status in `known-tuning.txt`.

The reference comparisons read the original level budgets, authored additive
effects, Xun part values and Exceed fields. X/V1 checks validate authored score
bands and compare slopes relative to an admitted score on the same kart. The
suite also checks per-level point limits, socket counts, incompatible builds,
research gates and stacking.

The P3563 factory scan excludes job-change groups absent from the pack's
factory rolls. The Exceed scene scan opens the available wave scenes and
decodes their textures from the race vehicle plan. UI-only item ratings remain
outside the race equipment sweep's scope.

## Headless vehicle sweep

Run the vehicle sweep with one or more local Data packs. It uses the same
`OPENKART_TEST_P*_DATA` variables as the equipment sweep.

```sh
OPENKART_TEST_P3563_DATA=/path/to/p3563/Data \
OPENKART_TEST_P872_DATA=/path/to/p872/Data \
cargo test -p openkart-race-host --features desktop --lib original_pack_vehicle_ -- --nocapture
```

The full sweep walks every kart row in each configured ItemTable. It assembles
the stock Time Attack actor on the CPU and checks model nodes, animation slots,
kart textures, booster and light resources, dashboard ownership, and vehicle
audio. A separate P3563 smoke test runs the Infinite Boost configuration through
the dual-boost kernel. The report includes per-vehicle resource selections,
special capability probes, and the original declaration behind each diagnostic.
Generated booster and flare variants can be optional for a particular family.
The report identifies absent candidates so they can be checked against the
authored family. Item-race attack effects, team variants and online-only
attributes are outside the two solo modes.

The report defaults to `/tmp/openkart-vehicle-sweep.md`.
`OPENKART_TEST_VEHICLE_REPORT` changes the output path,
`OPENKART_TEST_VEHICLE_LEDGER` exports the observed diagnostic keys, and
`OPENKART_TEST_VEHICLE_ID` selects one ItemTable ID for reproduction.
The P3563 short-trail test also removes a short-trail binding on a real model
while retaining a normal tail lamp at the same node. The sweep tests skip
resource loading when the corresponding pack is unavailable.
The checked-in vehicle baseline uses a pack, an exact comma-separated set of
ItemTable IDs, and a diagnostic key. New diagnostics and unclassified
attributes or named mounts fail the scan.

See [P3563 and P872 vehicle sweep findings](../testing/vehicle-sweep-gaps.zh-CN.md) for the
original-pack evidence and diagnostic counts.
