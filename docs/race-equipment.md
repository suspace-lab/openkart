# Local race equipment

`openkart --client <Data> --kart <model> --ghost off --race-equipment <loadout.json>`
uses the same selected equipment in the window and the headless runner. The file
describes a local loadout against the pack's own item table. `kartItemId` must
resolve to the requested model. The output includes the committed `kart_item_id`.

```json
{
  "kartItemId": 82,
  "factoryAbilities": [203, 501],
  "classicProgression": { "level": 3, "points": [10, 0, 0, 0] },
  "flyingPetId": 60
}
```

These IDs are examples from the CN P3563 table. Use `{"kartItemId":82}` to
remove the optional equipment. A vehicle with authored default factory
abilities retains those abilities and cannot take a player socket. Classic
point allocation uses the existing points budget. The selected flying pet
must have a localized physics definition in the active pack. The loadout is
per race. Equipped runs have no best-ghost or record access.

Time Attack and Infinite Boost support physical factory groups 1–9, classic
point allocation and localized flying-pet stat deltas. The desktop also
accepts ordinary pets from category 21 and flying pets from category 52. Their
IDs are independent and stack with vehicle equipment. Omit `petId` or
`flyingPetId` to remove the corresponding companion. Ordinary pets use the
rider's two authored attachment models. Flying pets use the local driver's
following model and idle animation. The headless runner applies the same
physics regardless of model visibility.

## Vehicle cosmetics

Time Attack and Infinite Boost accept cosmetic-only loadouts with any supported ghost mode.
Cosmetic-only runs use stock driving parameters and the ordinary record identity. Existing
JSON files can keep numeric IDs. Cosmetic values also accept a localized name or the internal
resource name when the ItemTable supplies one. V1 and Xun can reuse item numbers, so the list
commands qualify those numbers with the corresponding ItemTable tag.

| CLI | Loadout field | `openkart list` | P3563 categories |
| --- | --- | --- | --- |
| `--skid-mark` | `skidMarkId` | `skid-marks` | 27 `skidMark` |
| `--exhaust` | `partsBoosterEffect12Id` | `exhausts` | 78 `partsBoosterEffect12` |
| `--tail-light` | `partsTailLampId` or `partsTailLamp12Id` | `tail-lights` | V1 69 `partsTailLamp`, Xun 77 `partsTailLamp12` |
| `--wrap` | `partsCoatingId` or `partsCoating12Id` | `wraps` | V1 68 `partsCoating`, Xun 76 `partsCoating12` |

In `~/.openkart/config.yaml`, use `loadout.default` for a baseline and
`loadout.byKart` for overrides keyed by the kart model ID. Each supplied slot
overrides that slot from the preceding source. The order is config defaults,
config for the chosen kart, `--race-equipment` JSON, then CLI flags.

```yaml
defaults:
  kart: whiteKnightXUN
loadout:
  default:
    skidMarkId: 彩虹印迹
  byKart:
    whiteKnightXUN:
      partsBoosterEffect12Id: 26
      partsTailLamp12Id: 2
      partsCoating12Id: 17
```

The equivalent P3563 CN command is:

```sh
openkart --client "/path/to/p3563/Data" --region cn --track village_R01 \
  --kart whiteKnightXUN --character bazzi --skid-mark 3 \
  --exhaust 26 --tail-light partsTailLamp12:2 --wrap partsCoating12:17
```

The skid mark replaces the rear-wheel drift texture. Boost exhaust uses the selected
original scenes at the kart's existing `12main2` mounts. Custom dual-booster scenes
retain their own authored type. Tail lights set the ARGB of the existing light trails.
Coating selects the original environment-map texture and applies it to the authored
model batches, including a scrolling window for animated atlases. Missing primary
cosmetic assets report the stock fallback. Vehicle grade, slot locks, and authored
mounts govern compatibility. The special coating indices 0 and 255 are unsupported.

In P3563 CN, 3 is 彩虹印迹 (texture token `무지개`), 26 is 迅 泡泡流光加速器特效
(`12main2_신버블스파클부스터`), `partsTailLamp12:2` is 迅 白色车灯部件
(ARGB `255 255 255 255`), and `partsCoating12:17` is 迅 极光红车膜
(`effect/envMap/env20.png`). The tail light changes the authored trails.
The lighting drawn in the stock body texture retains its authored color.

On compatible classic grade 3–6 karts, set `classicCoatingSlot` alongside
`classicProgression` to choose one unlocked finish. On P3563, slots 1–2
unlock at level 3, slots 3–4 at level 4, and slots 5–6 at level 5. The pack's
`kartLevelClient.xml` maps those choices to `env2.png` through `env7.png`.
The original Kartune `specialSlotSelect` is a combo box. Leveling up unlocks
its choices, and the loadout selects which one to apply. V1 and Xun select
their manual finishes from their own equipment tables.
Both selectors use the same vehicle coating renderer and replace the same
slot when applied through loadout overrides.

## Other equipment

`openkart list equipment <category>` reads the active pack's ItemTable and shop
names. Examples include `pet`, `flyingPet`, `plate`, `uniform`, `goggle`,
`balloon`, `partsEngine12`, and `tuneEnginePatch`. The numeric X/V1 SKU listed
for each slot pairs with the score and rarity fields in the X/V1 selection below.

The same JSON and YAML loadouts accept these fields:

- `characterId` selects an authored rider by item ID or localized name.
  `--character` takes precedence. `kartId` aliases `kartItemId`.
- `colorId` sets the palette on the car and rider. `--rider-color` can
  supersede it on the rider for the current run.
- `plateId`, `decalId`, and `uniformId` choose the authored plate texture,
  kart-specific decal and rider-specific costume. The desktop composes the plate
  texture and preserves the kart's fixed plate restriction. Per-plate text fonts
  are outside the current desktop texture path.
- `goggleId`, `headBandId`, `headPhoneId`, `handGearLId`, `balloonId`, and
  `auraId` use the authored scenes and rider or vehicle mounts.
- `petId` and `flyingPetId` accept IDs and localized names. They use the
  existing explicit-build path keyed by `kartItemId`.
- `plantParts` accepts `engine`, `handle`, `wheel`, and `booster` on supported
  legacy karts. The pack's `enchantMaterials` definitions supply the Time Attack
  numeric attributes and any tail-lamp color. The old Plant `envmap` selector
  and the P2626 explicit-build path are unavailable.

`specialKitId`, `rpLucciBonusId`, and `ridColorId` resolve against the same
catalog. Desktop solo races reject these selections because their consumers
require Item Race, the rider reward ledger, or the rider-name UI, respectively.

An X or V1 kart accepts `xV1Parts` with any of `engine`, `handle`, `wheel`,
and `booster`. Each entry carries the mounted part's `family`, `slot`,
`itemId`, `value`, and `grade`. For example, P3563 CN X item 1170 can use:

```json
{
  "kartItemId": 1170,
  "xV1Parts": {
    "booster": { "family": "x", "slot": "booster", "itemId": 1, "value": 1080, "grade": 1 }
  }
}
```

X is engine grade 7, SKU 1. V1 is engine grade 8, SKU 2. The desktop
reads `zeta_/<pack region>/parts/partsParams.xml` and `partsConst.xml` from
the vehicle's pack. Rust checks categories 63–66, the SKU's authored field,
the grade's minimum, maximum and score step, and the original BodyParam
slot lock. P2626's X table supplies a shared `defaultSection`; P3563 lists
each generation and field. Part rarity 1/2/3/4 means unique/legend/rare/normal.
Omit an entry to keep its stock parameter. Restart retains the admitted build.

On compatible Xun cars, `xunParts` accepts the `engine`, `handle`, `wheel`,
and `booster` ItemTable IDs from their specific part categories. Omit a slot
or select ID 1 to keep its authored stock part. P3563 defines unique-rarity
values for IDs 31–40 in `partsConst.xml`. Its ItemTable, shop items and shop
stock only contain IDs 1–30 for these four slots. The following P3563 loadout
combines the engine and booster with both pets.

```json
{
  "kartItemId": 1518,
  "xunParts": { "engine": 30, "booster": 30 },
  "petId": 3,
  "flyingPetId": 60
}
```

`exceed: {upgradeLevel, change: {typeId, fields}}` takes a resolved Exceed
profile from the caller's driving-rules provider. The raw client table
supplies eligibility, type, wave, gauge percentage, wall charge and Charger
count. The complete `fields` profile supplies the remaining physics values.
The desktop validates level 5, the target ItemKart, and the values it can
cross-check against the pack. Omit `exceed` to restore the stock type. The
local file represents an already equipped build. Garage transactions,
inventory, socket consumables and cosmetics have separate entry points.

CN P3563 grade-9 speed karts also accept already-admitted `xunProgression`:

```json
{
  "kartItemId": 1518,
  "xunProgression": {
    "level": 5,
    "research": 4,
    "skills": [{ "id": 1, "points": 5 }, { "id": 4, "points": 5 }, { "id": 7, "points": 5 }]
  }
}
```

The three records use skill IDs 1–9, or ID 0 for an empty slot. Research
states 1, 2, 3 and 4 represent the first row only, rows 1 and 2, rows 1
and 3, and all rows. Rust checks uniqueness, the five-point cap per skill,
the level's total budget, and research admission. The desktop loads
`kart12TuningData.xml` and `enchant.xml` from the active pack and uses the
authored `EnchanterAddSpec` fields for driving. The `UiValue` children are
for garage presentation. An explicit Exceed transfer and a supplied
progression must have the same upgrade level. Omit `xunProgression` or
clear the three slots to remove the skill effects. Garage leveling, research
fees and inventory are host transactions outside this file format.

For the audited CN P3563 Exceed rule table, an original BodyParam's missing
stock Exceed fields are completed for types 1–10 from matching Launcher
driving profiles. Explicit BodyParam entries take precedence. For 1527
`rarePartsXUN_EX` and 1566 `LegendPartsXUN_EX` in stock type 5, the original
type rule and both Launcher rows take precedence for the conflicting Charger
fields. In ordinary Time Attack, stock type 4 on 1605 `keraunosXUN` uses the
Launcher's 200 km/h wall gate. Its BodyParam records 160 km/h, and the race
spec retains its authored recovery flag. Both exceptions require the selected
ItemKart ID and model. A type transfer uses its separate admitted profile.
Desktop uses the audited type table for the wave when the body omits it.
Launcher snapshot inputs already carry their stock normalization.

## Web integration

`openkart_resources::equipment::RaceEquipmentSelection` is the shared JSON
selection. The resource parameter operation `equipmentCatalog` accepts a
decoded `base` ItemTable, optional `localized` ItemTable, optional `titles`
rows (`category`, `itemId`, `name`) and an ItemTable `category` tag.
Without `item` it lists rows. With `item` and optional `engineGrade` it resolves
one row. Web should keep ownership, expiration and garage serial checks before
using the resolver. Translate the selected cosmetic rows into Web's existing
vehicle presentation and pass physical equipment to `prepareRaceLoadout`.
A Web host needs to carry the frozen selection in its room and replay
appearance payloads to share the result with other drivers.


For the shared vehicle renderer, pass `driver.equipment.equipped?.skidMark?.internalId`
as `skidMark` in the existing `RaceVehiclePlan` constructor options. It is a
visual option, independent of the physics loadout below. Mount the equipment
pack using the existing loader and read `resources().surfaces`. If a row's
`requireUniqueSource` is true, resolve all its `paths` with exact canonical
lookup. Require one entry across the full list and pass its bytes to
`decode_surface` at the same surface index. The chosen entry must have a
supported PNG payload. Missing, ambiguous, or unsupported textures fail
admission. Without an equipped trail, omit `skidMark` and keep the factory
surface.

In the ordinary local individual speed path, Infinite Boost changes the
driving parameters before the vehicle plan is bound. It uses the same
effect attachments, surface indices, animation bindings, and view cleanup
as ordinary boost. Keep the mode eligibility checks and the `loadDriver`
fallback for linked characters or separate booster appearance. Keep the
resource scope around the plan, surfaces and booster scenes, and release the
bound view on race exit.

For the shared vehicle on Drift PBR, install the existing view PBR config
before `raceVehicleSurfaces` in `BevyTrackWorld.upload`, then bind the
plan with `bindRaceVehicle`. Rust reads the same PBR config to apply a
0.55 contact-shadow opacity multiplier and add 0.015 m of world Y
clearance on top of the native projection. Classic views keep the
original shadow. Web can lift the Drift PBR exclusion on the supported
ordinary shared-vehicle path without passing new options. The existing
`appendRaceContactShadow` adjustment still serves legacy or participant
draws that bypass the shared plan. Keep it out of the shared upload so
the shadow gets one offset and one opacity multiplier.

Call `resource_parameter("prepareRaceLoadout", JSON.stringify(input))` once
per admitted local speed-race loadout. It returns `{vehicle, spec,
petPresentation}`. Bind `spec` to the race and retain the original, immutable
speed stock for retry, equip and unequip. Use these inputs in the Web adapter.

| Input | Web source |
| --- | --- |
| `vehicle`, `stockVehicle` | `vehicle` comes from the exact selected ItemKart row and the selected serial. `stockVehicle` identifies the actual numeric source. Each carries `catalog`, `region`, `itemId`, `internalId`, and `serial`. Use a stable catalog token from the asset owner and the authored locale. All five fields must match. P3563 CN `571/tank1` and the imported `571/formula15` differ. `1096/protoXA` and `1106/protoXA` remain distinct. |
| `stockSource`, `spec`, `bodyAttributes` | Pass the selected speed baseline and `body.attributes`. Select `stock` for an already-resolved Launcher snapshot or a BodyParam after its stock overrides. Select `xunBody` for a speed-composed original Xun BodyParam before stock parts, or `p3563XunBody` for that same raw path with the verified CN P3563 Exceed rules. The latter requires CN and engine grade 9 on both vehicle identities. |
| `mode` | `time-attack` for ordinary practice and `infinite-boost` for infinite practice. The latter sets the one-point gauge after composition. The speed grade remains part of the chosen stock. |
| `equipment` | Pass admitted `factoryAbilities`, `classicProgression`, `xV1Parts`, `xunParts`, `xunProgression`, `exceed`, and optionally `launcherStartFactors`. Use the pack's part `itemId` for each admitted Xun slot. For an Exceed change send the single full `exceedTypes[typeId]` entry as `exceed.fields`. Launcher snapshots pass their two authored start factors in item/speed order. |
| `ordinaryPet` | Use the ItemTable category 21 row admitted through `petId` and `equipped.pet`. Its identity carries `catalog`, `region`, `category`, `itemId`, `internalId`. |
| `flyingPet` | Use an admitted ItemTable category 52 row from `flyingPetId`. Pass `{selected, definitionOwner, definition}`. The first two use the pet identity fields and must match. `definition` is the decoded localized `flyingPet_/<internalId>/param@<region>.bml` root and its attributes. Category 52 needs a separate Web equipment adapter that rehydrates `flyingPetId` and validates ownership, availability and locale, then sets `equipped.flyingPet`. |
| `localDriver`, `visible` | Use the admitted actor role and its resolved visibility. The returned `riderPet` and `flyingFollower` flags choose the visual bindings. Physics remains independent of display visibility for the local driver. |

Rust applies raw Xun stock if requested, then replaceable parts and Exceed,
followed by vehicle progression, factory groups, the localized flying-pet deltas,
and the mode rule. Route around the equivalent existing Web calculations
for this path. A normalized `flyingPetStats` field is accepted by the older
`raceEquipment` API. `prepareRaceLoadout` resolves it from the checked pet
definition and rejects a second stat input. Authored BodyParam launch force
retains the ordinary garage policy. Launcher snapshots derive changes using
the supplied factors. Remove a companion or part by omitting its field and
composing from the same stock.

For Xun progression, send `{selection: {level, research, skills}, tuning,
abilities}` as `equipment.xunProgression`. Take `level` and `skills` from the
admitted instance's frozen `GarageBuild.progression`, and `research` from
its committed `kart12SkillResearch` record. If a replay or remote summary
lacks research status, use that host's existing admission path until its
snapshot carries the necessary data. Pass the decoded roots of
`zeta_/cn/engine/kart12TuningData.xml` and `zeta_/cn/enchant/enchant.xml`.
Supply engine grade 9 on both vehicle identities and submit the speed stock
before any progression or factory overlays. Keep the Web Item Race choice at
the existing race-mode boundary.

For X/V1, send `equipment.xV1Parts` as `{engineGrade, slots, partsConst,
partsParams}`. Take `engineGrade` from the same admitted ItemKart as
`vehicle` and include it in both `vehicle` and `stockVehicle` identities.
`slots` are the five-field records read from the local
`riderGarageBuild` or the matching `garageBuildFromSummary`. `partsConst`
and `partsParams` are the decoded roots of the two authored XML files from
that pack. Use `stockSource: "stock"` with the speed-resolved spec inside
`FrozenVehicleBuild.forSpeed`, after BodyParam, speed and per-vehicle stock
overrides. Route `prepareRaceLoadout` from the browser parameter bridge to
the OpenKart renderer's resource parameter entry point. Use the return
value in place of that path's `applyGarageBuild` and factory/pet overlays.
The four slots replace `transAccelFactor`, `steerConstraint`,
`driftEscapeForce`, and `normalBoosterTime`, respectively. Factory and pet
effects are composed afterward. Preserve the existing Web Item Race path,
where modern garage performance parts are excluded, and resolve inventory
ownership and selected serial before calling Rust.

For a local practice loadout excluded from records, call
`race_lifecycle_command(session, race, 21, [])` once after creating its race
lifecycle. The renderer exports the opcode as `RESTRICT_RACE_RECORDS`.
The restriction survives retry and the temporary assisted-state setter
(operation 20). The shared finish frame still reports the finish time, with
no new record. Use a fresh lifecycle when changing the admitted loadout.

For ordinary pet animation, initialize `race_begin(1, petId)` when creating
the native animation owner. Feed `stepRacePetCountdown` with its returned
state, the item ID, and `clock: {generation, phase, countdownStep,
countdownStartMs}` before preparing the actor. Use the accepted race
revision, the lifecycle phase and `countdownSubstate`, and the scheduled
GO time minus 3000 ms translated into the actor's animation clock. Match
`begin`, `jump`, and `land` commands to the existing animation owner's
`race_begin(generation, seed)`, `race_event(generation, 1, 1, at)`, and
`race_event(generation, 2, 2, 0)` entry points. Use this path in place of
the existing host countdown callbacks for that actor. Rust chooses the
correct countdown number and suppresses transitions while paused.

For a flying pet in the normal race view, attach the `RePet2` model to the
kart's converted placement root and set `flyingFollower: true` on the raw
pet model. `prepareNativeView` supplies the race clock and resets the spring
after a checkpoint pose revision. A host without that binding can call
`stepRaceFlyingPet` with the current parent world matrix as 16 column-major
affine words, the effective `timeMs`, `generation`, `poseRevision`, `paused`,
and the last returned `state`. Apply `pose.local` to the mounted model. The
Rust operation derives the world target, freezes the spring during pause,
and snaps on a new generation or checkpoint revision. Use one follow owner.
Actor diagnostic state `13` returns seven numbers per bound model
`[category, node, visible, x, y, z, face]`.

Legacy Plant parts, X/V1 parts, Xun skills, item abilities, and race HUD and
effect integration for equipment still need their host adapters. Web garage
admission must expose category 52 before the race hook can receive an
equipped flying pet.

## Equipment sweep

Run the fixture-free trigger scenarios and the original-pack scan separately.
The scan uses the authored ItemTable, regional overrides and equipment tables
from each supplied Data directory. P3563 is the primary fixture. Supply any
available P872, P1141, P1243, P1616 and P2626 directories with the same environment
variable pattern.

```sh
cargo test -p openkart-runtime --lib equipment_trigger_handlers

OPENKART_TEST_P3563_DATA=/path/to/p3563/Data \
OPENKART_TEST_P872_DATA=/path/to/p872/Data \
cargo test -p openkart-runtime --lib original_pack_equipment_sweep -- --ignored --nocapture
```

The scan writes `openkart-equipment-sweep.md` in the system temporary directory unless
`OPENKART_TEST_EQUIPMENT_REPORT` names another file. Entries in
`crates/runtime/src/host/tests/equipment_sweep/known.tsv` identify findings by pack,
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
cargo test -p openkart-runtime --lib original_pack_tuning_options -- --ignored --nocapture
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

The P3563 factory scan excludes flying-pet job-change groups 201–206.
`enchant.xml` identifies those groups, which are absent from the factory rolls
in `enchantProb.xml`. Groups 202 and 203 add 3.5 to `forwardAccel` and 0.002 to
`cornerDrawFactor` respectively. Groups 205 and 206 carry zero in this pack.
The Exceed scene scan opens the S, B and L wave scenes and decodes their
textures from the race vehicle plan. Kartune uses `textureType` for its type
icon and `exceedAccel` and `exceedTime` for its two rating bars. These three
fields are outside the race equipment sweep's scope.

## Headless vehicle sweep

Run the vehicle sweep with one or more local Data packs. It uses the same
`OPENKART_TEST_P*_DATA` variables as the equipment sweep.

```sh
OPENKART_TEST_P3563_DATA=/path/to/p3563/Data \
OPENKART_TEST_P872_DATA=/path/to/p872/Data \
cargo test -p openkart-runtime --lib original_pack_vehicle_ -- --nocapture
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

See [P3563 and P872 vehicle sweep findings](vehicle-sweep-gaps.md) for the
original-pack evidence and diagnostic counts.
