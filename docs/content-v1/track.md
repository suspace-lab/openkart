# Static course compiler

[Content v1](README.md) · [Example route](example/tracks/ring/route.json) · [Host integration](runtime.md)

## Coordinates

The compiled basis is right-handed. Use metres, seconds for continuous
physics and integer milliseconds for timers. Store XYZ vectors. Up `U` is
`[0,1,0]`. A forward vector `F` of `[0,0,1]` gives right `R = U × F = [1,0,0]`.
Use the same basis in glTF, JSON, rendering and simulation. Bake any axis
or scale conversion in the exporter once. Do not apply the legacy scene
rotation or infer scale from visual bounds.

For course geometry let `f(x)` be IEEE-754 binary32 round-to-nearest,
ties to even, widened to binary64. Canonicalize zero to positive zero on
input and when storing compiled tables. Convert JSON coordinates, gate
widths and directions with `f`. Reject nonfinite components and coordinates
outside ±8192 m, including generated corners. Evaluate scalar arithmetic
in written order, rounding each vector component after each add, subtract,
multiply or divide. Disable fused operations. For a cross product subtract
the two rounded products per component. Use this norm for lengths and
normalization, including normals from collision vertices.

```text
length(v) = f(sqrt(f(f(f(x*x) + f(z*z)) + f(y*y))))
unit(v)   = [f(x/length(v)), f(y/length(v)), f(z/length(v))]
```

Reject zero length. Authored directions are horizontal and must have
length within `0.0001` of 1. Normalize once. Compute `R` from the result.
Use [the existing route math](../../crates/simulation/src/track/mod.rs)
for projection, interpolation, crossing fractions and event times.
The array layouts below are internal adapters, never disk records.

## Track inputs

Load [track.json](example/tracks/ring/track.json). Effective laps use the
explicit option or `track.laps`. Both accept 1–99. `collision` and `route`
determine physical geometry. `scene`, `preview`, `minimap` and `music` go
only to the [presentation loader](assets.md). One track ID selects one
closed, forward route. Export the reverse direction as another ID with
its own gates and spawns. Reject branches, scripted events, moving roads,
obstacles, rails, item boxes, animated collision and alternate rule triggers
under this major version.

## Collision mesh

Apply the [GLB subset](assets.md#glb-subset). The scene contains one node
named `road` and optionally one named `wall`. Each contains one indexed
triangle primitive, POSITION only, no materials, images or transforms.
Read road first, then wall. Within a primitive preserve triangle order.
Do not weld, reorder, simplify, change winding or generate collision from
the rendered model. Cap the combined result at 100,000 triangles and
300,000 positions. Require at least one road triangle.

For each consecutive index triple `[i,j,k]` read `A,B,C`. Reject repeated
indices, a cross-product length below `0.000001` square metres, and
out-of-range references. Compute `N = unit((B-A) × (C-A))`.
Compare the normal and cutoff in binary32. Roads require `N.y >= 0.65`.
Walls require `abs(N.y) < 0.65` and should face the drivable side. Preserve
the admitted groups for the spatial index and minimap bounds. Split upper
caps into road geometry only if drivable.
Both use ordinary surface ID 0. The normal distinguishes wheel support
from body contact. The surfacing table contains one record. Use
[encodeRoad](../../crates/resources/src/road.rs) with empty surface,
`movable=false`, no rail and zero auxiliary vector. Failure to obtain 12
finite words rejects the course.

Build a spatial index once for validation. For each frame, spawn and
derived relocation point cast down along −Y from 0.25 m above the point
over 0.5 m, against road triangles only. Accept points on edges. Use the
highest intersection, breaking equal-height ties by first triangle index.
Require vertical error at most 0.05 m. Use the authored point for frames
and the rounded hit height for spawns. Reject unsupported points. For
repeatability compute the test in binary64 on the rounded vertices using
XZ barycentric coordinates, inclusive weights with tolerance `1e-7`, and
linear interpolation of Y. Run the same checks in the packer and loader.

## Route expansion

Sections are ordered by forward travel, `N` in 3–4096. Section `i` starts
at the first frame of `sections[i]`. That frame defines gate `i`.
Let `next=(i+1) mod N` and `prev=(i+N-1) mod N`.

1. Append the first frame of `next` to the authored frames of `i`.
   Authors omit this last point. The final section closes onto frame 0.
   Reject more than 65,536 total frames **after** expansion.
2. Require consecutive points at least 0.1 m and at most 100 m apart.
   The displacement must have positive dot product with both endpoint
   forward vectors. Sum the rounded lengths left to right, rounding after
   each addition. Reject any length increment lost to rounding.
3. For the first frame `P,F` and `w=f(gateWidth/2)`, form the rectangle
   below. Gate width is the full width. Bottom and top are 1 m below
   and 4 m above the frame. Store the two triangles in the order shown.
4. Append outgoing edge `[next,next]` followed by incoming edge `[prev,i]`.
   Each pair is `[destinationSection,gateIndex]`. Only gate 0 has
   `lapTrigger=1`. Use numeric indices throughout.
5. Reject coincident gate centers and consecutive gate planes that face
   away from their connecting segment. Validate entry to gate 0 from
   the final section in exactly the same way.

```text
A = (P - w*R) - U          B = (P + w*R) - U
C = (P - w*R) + 4*U        D = (P + w*R) + 4*U
triangles = [[A,B,C], [B,D,C]]
```

## Grid and relocation

`spawns[k]` is the ground position for slot `k` in 0–7. All slots inherit
gate 0's forward and up. Project into the final section with the existing
section projection. Require positive local distance, a negative signed
gate-0 plane distance of at least 0.5 m in magnitude and a lateral offset
strictly within half the gate width. Require enough slots for every requested
roster index. Use the array exactly, with no generated lateral offset.

At selection, for the shared vehicle require a 0.1 m gap along at least
one local horizontal axis between every pair of selected footprints.
Check all four corners at each spawn for road support and require a 0.1 m
side margin inside the gate. Reject intersection of the footprint rectangle
extruded from ground to 1 m with a wall triangle. Use a triangle versus
oriented box separating-axis test, counting contact as intersection.
Publish no world if a combination fails. A full package validation checks
the center points for all assets. `run --dry-run` also checks the selected vehicle
and grid. Never use visual bounds for these checks.

The first frame of the current section is its reset point. Use the existing
`relocate_actor` rule, 0.1 m along forward, retaining lap and section.
Validate that point during compilation. A reset does not cross a gate.
The regular engine owns the reset delay, velocity reset and rearming.

## Upload and lap semantics

Produce the following rows with finite binary64 words and zero-based offsets.
Use one adapter for both headless and desktop. The numeric selectors are
the existing `simulation_write` target and column in
[bootstrap_race](../../crates/race-host/src/host/bootstrap.rs).

| Target / column | Width | Row |
| --- | ---: | --- |
| 0 / 0 | 12 | `A.xyz, B.xyz, C.xyz, N.xyz` |
| 2 / 1 | 4 | `0, 0, 1, 0` per triangle, ordinary surface and auxiliary direction |
| 2 / 2 | 12 | Ordinary road descriptor |
| 3 / 0 | 8 | `length, firstFrame, frameCount, 2*i, 1, 2*i+1, 1, 0` |
| 3 / 1 | 9 | `position.xyz, forward.xyz, up.xyz` |
| 3 / 2 | 22 | Six triangle vertices, `F.xyz`, lap trigger |
| 3 / 3 | 2 | Destination and gate |
| 3 / 5 | 128 | Zero except words 120–124 below |
| 3 / 6 | 9 | Initial actor progress below |

Set route words 120–124 to `[0, N-1, laps, 4, 1]` in finish, start,
target, rule flags and final-gate-enable order. Reserve **new** bit `4`
for strict crossings. In the forward lookahead condition in
[the route stepper](../../crates/simulation/src/track/mod.rs) require both
the existing maze bit and the strict bit to be clear before looking ahead.
Keep the maze-only relocation test unchanged. Preserve zero for legacy
bootstrap. Check that shared-course creation and restore retain all five
words. A missed gate cannot be granted by touching the next one.

For `L` the last section length and `d` the projected spawn distance,
seed each actor with `[N-1,0,d,-L,f(d-L),0,0,0,0]`. Explicitly seed extra
slots from their own positions. Prepare prefixes before stepping.
The first forward crossing of gate 0 enters lap 1. A one-lap finish needs
the sequence `0,1,…,N-1,0`. A forward crossing finishes only when the
prior lap is at most the target and the new lap exceeds it. Keep reverse
progress and same-step visited-gate handling in the existing kernel.
Only committed forward gate events count for finishing or ranking.
