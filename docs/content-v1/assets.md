# Vehicles, riders and presentation assets

[Content v1](README.md) · [Schema](schema.json) · [Reference kart](example/karts/box/kart.json)

## Driving profile

Read `kart.physics` as `openkart.physics/1`. Choose `standard/2` for new
karts. Existing `standard/1` packages retain their exact simulation inputs.
Both profiles use the same steering, drift and collision kernels.
Use `SpeedGrade::Standard`, requested `Era::Auto` and `RaceMode::TimeAttack`.
Resolve the requested era with [driving_era](../../crates/race-host/src/options.rs)
before building driver state. The effective era and summary value are `modern`.
Skip legacy item IDs, grade lookup, equipment, tuning and speed multipliers.
An invalid or unknown input aborts preparation. Do not clamp author values
to a supported range. The inclusive limits in [the schema](schema.json)
apply before the following mapping.

| JSON member | Unit | If absent | Host input |
| --- | --- | --- | --- |
| `massKg` | kg | required | `mass` |
| `halfWidthM` | m | required | `raw_half_width` |
| `halfLengthM` | m | required | `raw_half_length` |
| `forwardForceN` | N | required | `forwardAccel` and `startForwardAccelSpeed` |
| `dragFactor` | kernel coefficient | required | `dragFactor` |
| `maxSteerDeg` | degrees | required | `maxSteerDeg` |
| `brakeForceN` | N | 2070 | `gripBrake` |
| `reverseForceN` | N | 1725 | `backwardAccel` |
| `boostSlots` | slots | 2 | `speedSlotCapacity` and `slot_count` |
| `boostMs` | ms | 3000 | `normalBoosterTime` |

Require `halfLengthM >= halfWidthM`. Use binary64 inputs with positive
zero normalization. Both force fields map directly to the kernel's force
inputs. Do not divide by mass during import. Height scale is 1.0. Collision
dimensions come exclusively from physics, even if a replacement model
changes its bounds.

For `standard/2`, apply three changes to the frozen `standard/1` construction.

- Set `boostAccelFactor` (word 269) to 1.5. The original zero multiplier
  suppresses propulsion during start, drift and inventory boosts.
- Set `steerConstraint` (word 283) to 24.2 instead of 22.25. This reduces
  the loss of steering angle at speed. The authored `maxSteerDeg` also
  determines drift initiation torque.
- Restore the held direction when the opposing direction is released.
  Include the profile version in the [rules digest](runtime.md#race-identity).

For all other inputs freeze the following reference construction against
revision `7450f6fbdbe6f108a6f8476cf2263b57e82cdb8c` of
[host/bootstrap.rs](../../crates/race-host/src/host/bootstrap.rs).

1. Build a `spec` containing exactly the mapped named scalar fields above,
   using explicit defaults. Use an empty `mapped` object. Start with the
   fallback constants of `KartRuntimeParameters::from_spec` and
   `KartMappedDrivingParameters::from_mapped` at this revision. Extract
   those constants into a named v1 constructor and freeze the output
   vectors in C1. Use the [initial vector](example.md#vehicle-vector)
   as a bitwise test oracle. Future changes to legacy defaults cannot
   change `standard/1`.
2. Set `wheel_position=0.8`, `spring=f(f(f(massKg)*58.80000305175781)*0.5)`,
   `pos_damp=0` and `neg_damp=f(spring*0.20000000298023224)` using
   [course rounding](track.md#coordinates). Call `kart_configuration_words`
   with motorcycle and team mode false, the two half extents, slot count
   and these suspension values. Preserve the resulting mass-gravity,
   live acceleration and drag values. Do not apply a second parameter pass.
3. Write the selected spawn position and right, forward, up basis into the
   normal pose ranges. Keep the motion lock until the shared countdown
   ends. Disable dual-auto, charger, transform, pets, draft activation and
   team capabilities. Use the ordinary static driver packet, no obstacle
   handle, no event, rail or item rows, and 500 ms maximum elapsed time.
   Initialize all other runtime counters exactly as in the reference function.
4. Hash the resolved [vehicle tables](runtime.md#race-identity).
   An edit to an omitted default and an explicitly supplied equal value
   must produce identical tables. Test each exposed parameter at the typed
   row and consumed simulation buffer. Exercise boost duration by granting
   one slot through a test fixture, independently of gauge gain.

## GLB subset

Use self-contained glTF 2.0 binary files. Parse and validate in a CPU-only
module. The graphics device must never parse untrusted GLB bytes.

- Require little-endian magic `glTF`, version 2, exact file length, one
  JSON chunk followed by one BIN chunk, both 4-byte aligned. Allow JSON
  space and BIN zero padding per glTF. Require `asset.version="2.0"`,
  one embedded buffer with no URI and at most 3 padding bytes. Reject
  external buffers or images, data URIs, extensions, animations, cameras,
  skins, morph targets, sparse accessors and compressed attributes.
- Require one default scene with a flat ordered list of uniquely named
  mesh nodes. No children, TRS or matrices. Bake all transforms including
  instance placements into vertices before export. Every node, mesh,
  primitive, accessor, view, material and image must be reachable.
  Each mesh may have one or more primitives. Follow scene node order,
  primitive array order and index order. Use [course axes](track.md#coordinates).
- Require TRIANGLES (mode 4 or omitted). Every primitive has an unsigned
  SCALAR index accessor (5123 or 5125) and FLOAT VEC3 POSITION (5126)
  with min/max equal to the position extrema after binary32 conversion.
  Index count is positive and divisible by three.
  Require tightly packed, unnormalized data with no `byteStride`.
  Offsets align to component width and vertex attributes to four bytes.
  Check `offset + count * elementSize` against view and buffer using checked
  arithmetic, then check every index. Attribute counts must match POSITION.
  Reject nonfinite data and zero-area faces. Apply the stricter
  [collision mesh](track.md#collision-mesh) rules where applicable.
- For visual primitives allow FLOAT VEC3 NORMAL and FLOAT VEC2 TEXCOORD_0.
  Reject other attributes. Normalize nonzero normals. When absent, split
  vertices per face and use its unit cross product. Preserve UVs as glTF
  coordinates, with image origin at top left. Front faces are counterclockwise.
  Enforce the glTF core object grammar. Names and `extras` carry no executable
  behavior. Discard extras after the depth and size checks.
- Per visual selection, limit the combined scene, vehicle and rider to
  4096 nodes, 8192 primitives, 2 million vertices after expansion,
  6 million indices, 1024 images and 256 MiB total decoded RGBA8.
  Bound counts before allocation, including repeated mesh instances.
  One GLB exceeding these limits also fails full validation.

## Materials and media

Use an opaque, depth-tested, unlit base color path for this profile.
A missing material is opaque white. Accept a linear RGBA `baseColorFactor`
in [0,1] with alpha 1, optional `baseColorTexture` at UV set 0 and
`doubleSided` (default false). Forbid non-opaque alpha mode, alpha cutoff,
nonzero emission, normal, occlusion, metallic-roughness and emissive maps.
Ignore scalar metallic and roughness factors. Use one fixed repeat, linear
sampler with no mipmaps. Reject a `samplers` array, a texture `sampler`
reference or a textured primitive without UVs.
Decode embedded `image/png` buffer views as sRGB, sample in linear space,
multiply by the factor and force output alpha to 1. Solid-color primitives
need no texture file.

| Input | Accepted representation | Missing field |
| --- | --- | --- |
| `track.preview` | PNG, at most 1024×1024 | Catalog text only |
| `track.minimap` | Square PNG, at most 2048×2048 | Stroke the closed frame polyline |
| Embedded color image | PNG, at most 4096×4096 | Use the material factor |
| `track.music` | PCM WAV at 44100 or 48000 Hz, mono or stereo | Silence |
| `kart.engineSound` | Same WAV profile, at most 10 seconds | Silence |

PNG requires 8-bit RGB or RGBA, non-interlaced, positive dimensions, valid
chunk CRCs and one frame. Limit decoded pixels before inflation. WAV uses
little-endian RIFF/WAVE, one integer PCM `fmt ` chunk, 16-bit signed
interleaved samples and one complete, nonempty `data` chunk. Validate
chunk bounds, block alignment, byte rate and sample count before allocating.
Loop both clips from tick zero on the audio clock, pause and restart with
the session and stop on disposal. Engine sound belongs to the local vehicle.
A missing output device can mute playback. A malformed referenced file is
an error during full validation or desktop load.

## Rigid actors

The kart's model origin is the ground center, local forward +Z. One
character model has its origin at the seat contact point and the same
basis. Validate `attachments.json` in local metres. Every component must
be within ±8 m. Wheel order is front left, front right, rear left, rear
right with negative X on the left and positive Z at the front. Require
corresponding signs. The seat and exhaust vectors are translations.
Keep the four wheels in the body mesh for v1. Wheel and exhaust points
are optional effect origins at runtime, with no physics authority.

For each visible driver construct the kart transform from the committed
body pose. Apply the rider translation as `kartMatrix * translate(seat)`
using column vectors. Upload immutable columns through the existing
[geometry owner](../../crates/race-engine/src/asset/geometry.rs) once
per resource, sharing columns between instances. Only poses and visibility
change per frame. No bone palette or animation lookup is required.

## Desktop composition

- Submit static world geometry and placed actors through the existing
  scene and depth passes. Use the normal chase camera. On device recovery
  rebuild from retained CPU columns, without advancing the race.
- Use a small native HUD backed by procedural geometry and digits. Display
  countdown, current lap and target, speed, elapsed time, boost inventory,
  position on the minimap, pause state and final time. Use the shared
  `HudInput`, speed formatter and screen visibility. The charge bar includes
  pending drift charge. Only usable nitro lights a slot. Show wrong-way,
  small-boost readiness and active boost from the accepted driver sample.
  Clamp the displayed lap to `1..target`. The result replaces the instruments
  and keeps millisecond precision.
- Project the road vertex XZ bounding box onto a square centered on its
  midpoint with side `1.1 * max(spanX,spanZ)`. Reject zero span.
  Map +X to right and +Z to down. Authored minimaps use this same extent.
  Draw the route and live marker with identical projection.
- Construct the projection, device resources, audio buffers and HUD only
  for desktop sessions. [Release order](runtime.md#lifetime-and-failure)
  applies to partially built scenes as well as successful races.
