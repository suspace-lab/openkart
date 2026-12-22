# Rust integration and race identity

[Content v1](README.md) · [Public entry points](interfaces.md) · [Acceptance](tests.md)

## Dependency edges

All new symbols on this page are proposed. Keep every dependency below
independent of window, GPU and audio device features unless marked desktop.
The existing [workspace diagram](../architecture.md) describes the shipped
build. Update it, both README crate lists and `Cargo.lock` when adding the crates.

| Owner | Changes and dependency direction |
| --- | --- |
| `crates/archive` | Retain `vfs::manifest`, `pack` and integrity primitives. Add bounded project index preflight if shared. No game schema dependency. |
| New `crates/content`, `openkart-content` | Depend on archive, serde, serde_json and sha2. Implement source snapshot, schemas, catalog, GLB checks, typed course/vehicle data, media references and digest encoding. No dependency on the host. |
| New `crates/content-tools`, `openkart-content-tools` | Library for validate, pack and verify. Depend on content and archive. No dependency from the game to this tool library except the CLI. |
| `crates/resources` | Retain existing object parsing, asset graphs, admission and stock tables. Expose the ordinary road encoder to the host via its existing API. |
| `crates/race-host` | Depend on content. Resolve and own the selected immutable inputs. Convert both sources into the same static upload operations. Keep legacy dynamic extensions on their current path. |
| `crates/race-core` and `crates/race-engine` | Keep shared execution and scene ownership. Add a desktop static mesh constructor with typed vertex, material and instance inputs. No package paths in ECS systems. |
| `crates/simulation` | Add the [strict gate flag](track.md#upload-and-lap-semantics) in the existing stepper. Never parse files. |
| `crates/cli` | Dispatch source selection and tool verbs. Read no asset bytes directly. |
| `crates/runtime`, `crates/rl` and `crates/direct` | Re-export or call the same content constructors. Preserve the CPU-only training dependency tree. |

## Internal API

Place the following contracts in `content/src/{source,package,course,vehicle,media,error}.rs`.
Signatures omit imports. `ContentError` implements `Error` and carries the
[stable diagnostic fields](interfaces.md#diagnostics). Use owned buffers
and typed fields. Keep serde and binary-XML values inside their adapters.

```rust
pub trait Source: Send + Sync {
    fn paths(&self) -> &[LogicalPath];
    fn read(&self, path: &LogicalPath, limit: u64) -> Result<Arc<[u8]>, ContentError>;
}

pub struct Selection {
    pub track: AssetKey,
    pub kart: AssetKey,
    pub character: AssetKey,
    pub laps: u32,
    pub slots: Vec<u8>,
}

pub struct RaceInputs {
    pub selection: Selection,
    pub course: Arc<CourseData>,
    pub vehicle: Arc<VehicleData>,
    pub presentation: PresentationRefs,
}

impl Collection {
    pub fn open(root: &Path) -> Result<Self, ContentError>;
    pub fn catalog(&self) -> &ContentCatalog;
    pub fn resolve(&self, request: &Request) -> Result<Selection, ContentError>;
    pub fn prepare(&self, selection: &Selection) -> Result<RaceInputs, ContentError>;
    pub fn presentation(&self, inputs: &RaceInputs) -> Result<SceneData, ContentError>;
    pub fn validate_all(&self) -> Result<Inventory, ContentError>;
}
```

- `LogicalPath` has a checked constructor. `AssetKey` contains package ID,
  kind and local ID. `Request` holds optional selectors, lap override and
  roster slots. Resolve slots in driver order, require unique indices and
  use `[0]` for solo. When the roster arrives after preparation, build
  a per-session selection using its actual slots. Validate all selected
  footprints before binding. Never mutate a shared preparation.
  `ContentCatalog` contains sorted descriptor records and their owners.
  `Inventory` contains ordered paths, lengths, digests and role/owner
  assignments from [storage](storage.md).
- `LooseSource` owns a rooted handle and sorted file inventory.
  `PackedSource` extracts immutable lookup rows from view 0 during open.
  The archive `Manifest` contains unsynchronized lazy cells. Do not put it
  behind an unsafe `Sync` implementation. Copy validated bindings into
  immutable arrays or keep it behind a lock. Never hold a cache lock
  during I/O or decompression.
- `CourseData` owns triangles, surface IDs, frames, sections, gates, edges
  and ground slots. `VehicleData` carries the resolved profile and extents.
  `PresentationRefs` carries paths plus a snapshot generation.
  `SceneData` owns CPU mesh columns, material and image data, anchors and
  PCM samples. The host checks generation equality on every join.
- `prepare` validates only the selected gameplay graph and declared
  dependencies. `presentation` loads the selected desktop graph.
  `validate_all` checks the complete closure, streaming assets one at a
  time. A race also enforces the combined selection budgets.
  No visual resource is required to advance a prepared CPU world.

## Host refactor order

1. In [race-host/src/lib.rs](../../crates/race-host/src/lib.rs) keep
   `RacePack::discover`, `Race::load_selection` and `PreparedRace::load`
   as legacy entry points. Add `Race::load_content` and
   `PreparedRace::load_content`, both calling one `prepare_content`
   function. Branch before `Client::open_index`, colon variant parsing,
   region layout detection, table lookup and `CompetitionIdentity`
   admission. Never construct an empty `Client` or fabricate `.1s` files.
2. Move private source-specific state behind `RaceSource::Legacy`
   (pack, retained `VisualAssets`, client and stock preparation) or
   `RaceSource::Content` (collection, `Arc<RaceInputs>`, optional CPU
   scene and frozen simulation rows). Match this enum in
   `session_for_grid`, `start_headless` and desktop candidate preparation,
   including in-place retry, resource release and device recovery.
   Keep legacy competition and ghost state in the legacy variant. Content
   starts with `Records::Disabled`, no saved times, no recorder, no
   equipment and no story. Reject late attempts to attach unsupported state.
3. Extract `StaticCourseUpload`, `VehicleUpload` and common lifecycle
   setup from [host/bootstrap.rs](../../crates/race-host/src/host/bootstrap.rs).
   Extract **after** the legacy summary, admission and parameter calculations.
   Preserve legacy order, signed zero, rounding and errors. Keep legacy
   dynamic hooks in their existing order. Compare the exact upload calls
   on synthetic legacy tests before adding content conversion.
4. Split the internal bootstrap result into common session data and a
   source-specific presentation payload. The existing `BootstrappedRace`
   requires a `track_variant: ResourceAsset`. Keep that legacy constructor
   intact and project its common fields. Add a private `StaticContentBoot`
   with no `ResourceAsset`. Store an optional simulation scene binding
   internally. Static content skips `install_authored_track_scene`,
   `simulation_raw_scene` and scene stepping. At the current scalar
   `NativeSession::new` boundary pass zero nodes, scene 0 and
   `has_dynamic_track=false`. Guard every update and drop by presence.
5. Reuse `NativeSession::begin`, `RaceField::advance`, `WorldStep` and
   `Frame::seal_step`. Preserve one accepted 16 ms driving tick and the
   existing 2 ms substeps, countdown, ordering and delivery retry. Exercise
   the same code through [PreparedRace](../../crates/race-host/src/world_session.rs),
   `RolloutSession`, the native window and the room authority. The
   standalone `simulation::session::SimSession` can test conversion. It
   cannot establish a passing production race.

## Shared static bootstrap

Run the following sequence under a rollback guard. Each failed call aborts
the candidate. The adapter supplies data to the existing `RaceEngine`
operations in [host/engine.rs](../../crates/race-host/src/host/engine.rs).

| Order | Existing operation | Content arguments |
| ---: | --- | --- |
| 1 | `simulation_begin`, `configure`, road upload, `seal` | Triangle count and 256, ordered positions and normals |
| 2 | `simulation_configure`, `simulation_write` | Triangle count, one surface, zero obstacles. `initial_step_io`, descriptors and road record |
| 3 | `track_configure`, `simulation_write`, `track_prepare_prefixes` | Section, frame, gate and edge counts, zero events and map items. [Course tables](track.md#upload-and-lap-semantics) |
| 4 | `simulation_write` to 1/0 and 1/1 | [Vehicle words and flags](assets.md#driving-profile), position at 0..3, basis at 9..18 |
| 5 | `race_lifecycle_create`, `race_input_command`, `RESTRICT_RACE_RECORDS` | Empty best time, skip intro, opposite-input restore enabled only for `standard/2`, records disabled |
| 6 | `race_native_configure` | Ordinary static packet. Obstacle handle −1, no dynamic rows, no rails, trailing map item count zero |
| 7 | `race_capabilities_configure`, `race_frame_configure` | One empty surface label, no moving road, no rail distance, no events. One empty label per section, body scale 1, auxiliary +Y, resolved boost slots |
| 8 | Attach roster, initialize session and begin | Resolve all slot positions before mutation. One vehicle definition shared by the roster. Use existing native or grid binding exactly once |

For [desktop.rs](../../crates/race-host/src/desktop.rs) branch before
`take_client` and `track_texture_directories`. Add a content candidate to
`build_candidate` and `load_candidate`. Keep the existing presentation
methods behind an internal enum over [WorldScene](../../crates/race-host/src/host/world.rs)
and a static content scene. Route draw, resize, pause, receipt, retry and
disposal through it. Perform the same dispatch for HUD and audio. Skip
legacy loading artwork, font tables, equipment and music lookup on this
branch. Use the [content projection](assets.md#desktop-composition).

For C4 pass the remaining slot indices and authored positions to
`Race::attach_desktop_drivers` with `has_scene=false`. For the local pair,
use `add_local_driver` so the existing helper enables contact once after
attachment and before the first advance. Keep `local_drivers` empty on
connected runs. Disable `desktop_recorder` for all content selections.
Do not use the legacy solo record lookup on either path.

## Race identity

Keep three independent comparisons. The package digest identifies logical
bytes. The manifest digest identifies a packed build. The following hashes
identify the effective inputs for simulation and verification.

Define `T(label, tables)` as SHA-256 over `str("openkart." + label + "/1")`,
`u32(table_count)`, then for each table its `u64(word_count)` and all
finite binary64 words in little-endian order. Normalize −0 to +0.
Use [string and integer encoding](package.md#package-digest). Flatten rows
in upload order. Slice ranges below exclude the upper bound.

| Field | Label | Ordered tables |
| --- | --- | --- |
| `collision` | `collision` | Road vertices with normals, triangle descriptors, encoded roads |
| `checkpoints` | `checkpoints` | Sections, frames, gates, edges, route words 120..125, all snapped slots as XYZ in slot order, start basis R/F/U |
| `vehicle` | `vehicle` | Values 18..512 before driving, flags, static native packet before the first tick |
| `rules` | `rules` | Single row `[version,16,2,GRID_COUNTDOWN_MS,laps,4]`. Versions 1 and 2 select `standard/1` and `standard/2` respectively, both with standard speed, automatic era and time attack |

Define `resources = H("openkart.resources/1\0" || str(qualifiedTrack) ||
str(qualifiedKart) || collision || checkpoints || vehicle)`. All child
digests are raw. Compute `simulation` as the existing build's simulation
string with `+content-v1` appended before any team suffix. Keep the existing
tick, policy, limits, seeds and roster checks. Keep `Manifest.track` equal
to the qualified track key. Use `vehicle` in the agreement as defined above.
For rooms additionally bind the qualified kart in the agreement's rules
hash via `H("openkart.room/1\0" || rules || str(qualifiedKart))`.
Keep the existing protocol version and require the content simulation
suffix. Direct rooms keep `contact=false`. For a CPU comparison of the
local pair call `WorldSession::enable_car_contact` before the first advance.
Its simulation string ends in `+content-v1+car-contact-v2`. Reject replay
under a different contact policy even when the four table hashes agree.

In [input_header](../../crates/race-host/src/host/session/inputs/journal.rs)
branch before hashing the three visual assets. Populate content `resources`
and `rules` directly. In [authority](../../crates/race-host/src/world_session/authority.rs)
supply the content hashes instead of reading legacy preparation cells.
The static scene, rider ID, anchors, names, license, preview, audio and
compression settings never enter these digests. Do not reuse the legacy
record path for content. Preserve legacy dynamic scene hashing unchanged.

## Lifetime and failure

The collection owns source handles. A prepared selection owns immutable
CPU buffers. Each session owns independent actor, input, timer and result
state. `Arc` sharing stops at immutable rows. A scene owns GPU leases,
HUD and sound voices. Build a replacement before swapping it into a
window. On failure retain the previous live session and its generation.

On rollback or teardown stop audio, release HUD and scene leases, unbind
actors and end the simulation session exactly once. Drop cached buffers
when their last owner releases them. Never retry an already committed tick
after an output failure. Call `retry_delivery` first. A reset or retry reuses
the pinned generation. A separate load observes a changed source. Never
mix a reloaded vehicle or collider with an older race. Device restoration
reuploads presentation only. Reject stale snapshots with existing
session-ownership checks.
