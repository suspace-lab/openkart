# OpenKart content v1

**English** | [简体中文](README.zh-CN.md) · [Roadmap](../roadmap.md#open-content-v1)

**Status — C0 library in progress.** The example generator and
`openkart-content` loose validator run on Unix. Content commands, packed
storage and race integration remain implementation targets. The current public interfaces remain those in
[public-api.md](../public-api.md).

## Implementation map

| Contract | First implementation | Required output |
| --- | --- | --- |
| [Package and resolver](package.md) · [JSON Schema](schema.json) | `crates/content/src/source.rs` and `package.rs` | Bounded local reads, catalog, exact references, validated inventory |
| [Static course](track.md) | `content/src/course.rs` and the simulation route stepper | Ordered collision, frame, gate, edge and grid tables |
| [Vehicles and presentation](assets.md) | `content/src/vehicle.rs`, `media.rs` and desktop scene adapter | Resolved driving profile, rigid meshes, anchors, HUD and audio |
| [Host integration](runtime.md) | `race-host` preparation, bootstrap and desktop candidate | Shared race progression, release order and gameplay identity |
| [CLI and library interfaces](interfaces.md) | `cli`, `content-tools`, `race-host` and `direct` | Commands, outputs, diagnostic codes and replay verification |
| [Packed storage](storage.md) | `content-tools` writer and `content` reader over `archive::vfs` | Immutable OKRM v1 project directory and OKPK v1 files |
| [Editor export](authoring.md) | `tools/content-export/` | Mesh conversion, route and attachment export, staged validation |
| [Worked example](example.md) · [Test plan](tests.md) | CI fixtures and integration suites | Reproducible inputs, expected hashes, negative cases and stage gates |

## Data contracts

```text
LooseSource ─┐                                      ┌─ CourseData + VehicleData
             ├─ Collection → Catalog → Selection ──┤        ↓
PackedSource ┘                                      │   race-host → RaceField
                                                    └─ SceneData → desktop
```

1. Each package owns `meta/package.json` and the assets it declares.
   Use `packageId/assetId` within a kind. One collection has one root
   and up to 16 exact, non-nested dependencies. Reject implicit overrides.
2. Runtime input is selected explicitly with `--content DIR`. Existing
   `--client DIR` keeps its separate discovery and parser path. The
   adapters meet at static simulation upload. Content never opens
   `aaa.pk`, creates a synthetic legacy client or loads a fallback driver.
3. v1 admits static, closed, forward courses, ordinary roads, fixed
   checkpoints, rigid actors and one standard time-attack driving profile.
   One grid shares a vehicle definition. All slots use gate 0's orientation.
   Geometry uses metres and +Y up. Static physics is independent of visuals.
4. Preserve logical file bytes through packing. Compare file inventory,
   wire bytes and gameplay inputs with distinct [digests](runtime.md#race-identity).
   Keep public JSON separate from Rust layouts, GPU handles and simulation
   buffers. Record or reject unsupported capabilities explicitly.

## First changeset

Start with [C0](tests.md#c0-source-tree-and-validation). Run the
[fixture generator](example.md#generate-the-loose-tree), deserialize the
seven source JSON files, reject duplicate fields before map construction,
resolve the four GLBs and reproduce the 11-file digest. Add the schema
failure cases before wiring CLI discovery. Keep `--client` as the only
released race source until [C1](tests.md#c1-static-race) passes.
