# OpenKart content v1

**English** | [简体中文](README.zh-CN.md) · [Roadmap](../roadmap.md#open-content-v1)

**Unix preview.** Loose trees and OKRM/OKPK releases support catalog
listing, gameplay checks, desktop time attack for one or two drivers and
solo headless time attack. Use the standalone `openkart-content-tools` for
packing and verification. Use `openkart content validate DIR` for a loose
tree with up to 16 pinned leaves.

Run `openkart run --content DIR --local-player` for two drivers.
P1 drives on the left and P2 on the right. Each has a separate chase
camera and instruments until both drivers finish. While either driver is
racing, Esc pauses both. Press Esc again to resume or choose Retry or
Leave from the menu. Try the
[Suncoast example](../../tools/content-demo/README.md) or see the
[CLI reference](../cli/reference.md#static-content-v1) for the controls
and grid requirements. For a [direct room](interfaces.md#direct-rooms-and-recording), use 2–8
driving seats and an optional spectator. Each participant supplies local content.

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
   checkpoints, rigid actors and [versioned time-attack driving profiles](assets.md#driving-profile).
   Direct rooms can resolve a vehicle per seat. All slots use gate 0's orientation.
   Geometry uses metres and +Y up. Static physics is independent of visuals.
4. Preserve logical file bytes through packing. Compare file inventory,
   wire bytes and gameplay inputs with distinct [digests](runtime.md#race-identity).
   Keep public JSON separate from Rust layouts, GPU handles and simulation
   buffers. Record or reject unsupported capabilities explicitly.

## Run the example

Generate the [11-file tree](example.md#generate-the-loose-tree), then run
these commands from the repository root. The release directory must be new.

```sh
openkart run --dry-run --content target/content-example --track ring
openkart-content-tools pack target/content-example --output target/content-release
openkart run --content target/content-release
openkart run --content target/content-release --headless --ticks 300
cargo test --locked -p openkart-race-host --lib -- content_full_race
```

The CLI applies fixed throttle. The final test steers through a full lap,
compares both sources and replays the same inputs in a separate process.
