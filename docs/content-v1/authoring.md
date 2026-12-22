# Editor export contract

[Content v1](README.md) · [Asset profile](assets.md) · [Example package](example.md)

## Inputs and ownership

C4 implements an offline export adapter under `tools/content-export/`
and a Blender front end. Authoring projects, image sources and generated
trees live in separate directories. Use Python only in the editor process.
The Rust content tool performs final validation and packing. A project
contains the package manifest, one descriptor per asset, the physics
files and any optional external PNG or WAV inputs at their intended
relative paths. The editor generates GLB, route and attachment files.
The package manifest enumerates every export. Reject duplicate destinations,
unlisted collections, missing inputs and attempts to overwrite a source.

Use `1 Blender unit = 1 m` and unit scale 1. Apply evaluated world
transforms and modifiers at the scene's first frame. Convert Blender
`(x,y,z)` to engine `(x,z,-y)` once. Blender local −Y is forward and +Z
is up. Convert the transformed −Y unit vector for frame directions.
Preserve triangle order, bake axis conversion into coordinates, then
emit identity mesh nodes. For a negative determinant swap indices 1 and
2 exactly once. Transform normals with the inverse transpose and
normalize. Reject singular matrices. Do not also enable an exporter
axis conversion. Other editors can emit the same [GLB subset](assets.md#glb-subset)
directly.

## Scene bindings

Each asset collection name is one of `tracks/<id>`, `karts/<id>` or
`characters/<id>`. Each direct child carries a string custom property
`ok_role`. Use object properties for routing. Do not infer gameplay
from materials, selection, visibility or display names.

| Collection | Role and object type | Required data | Output |
| --- | --- | --- | --- |
| Track | `scene` mesh | At least one | Visual node per mesh |
| Track | `road` mesh, optional `wall` meshes | At least one road | Merge by role into the two collision nodes |
| Track | `frame` empty | Integer `section` and `order`, `width_m` on order 0 | Ordered section frames and full gate width |
| Track | `spawn` empty | Integer `slot` starting at 0 | Ground XYZ in array order |
| Kart or character | `body` mesh | At least one | Rigid local mesh nodes |
| Kart | `seat` empty | Exactly one | Local position |
| Kart | `wheel` empty | Integer `order` 0–3 | Front left, front right, rear left, rear right |
| Kart | `exhaust` empty | Integer `order` starting at 0 | Array of up to four anchors |

IDs and numeric indices are explicit. Reject duplicate, negative or
noncontiguous indices. Within each mesh role sort by unique object name
in UTF-8 byte order. Sort triangles by evaluated polygon index and
triangulation order. Export per-corner position, normal and UV attributes
in the same index space. Use GLB unsigned 16-bit indices when possible,
otherwise 32-bit. For flat-color surfaces omit UVs. For a textured mesh
convert Blender UV `(u,v)` to `(u,1-v)`. Store an embedded PNG and bake
any custom material graphs to base color. Reject unapplied animation,
unsupported shading dependencies or missing texture files.

Frame order zero defines the gate and the relocation basis. Export the
horizontal unit forward vector and ground position of each frame. Reject
tilted up axes beyond 0.0001 from world up. Spawn orientation must agree
with gate 0 within 0.0001 per component. Only positions are serialized.
Do not duplicate the next gate at the end of a section. Export numeric
values as finite round-trippable JSON numbers. Always emit UTF-8 with LF,
stable key order and one terminal LF in generated *source* JSON.

## Export transaction

1. Resolve the project relative to an explicit project root. Require a
   new sibling output location. Reserve a fresh staging directory. Never
   call a shell with interpolated object names or accept executable content.
2. Validate roles and destination paths before writing. Copy declared
   pass-through files byte for byte. Generate all bindings and binary
   meshes. If a dependency is used, select a validated leaf package, copy
   its loose tree into `deps/<id>` and pin its exact digest. Revalidate
   after copying. Do not create links or embed machine-specific paths.
3. Invoke `openkart content validate STAGING` with an argument array.
   Require exit 0 and the expected report schema and root ID. Map a
   diagnostic `field` back to the source object using an in-memory map
   from output path, JSON pointer or primitive index. Retain the original
   diagnostic. On failure discard only the private staging tree.
4. Atomically publish the validated loose directory. Launch preview using
   an explicit `--content` and selected IDs. Wait for a new race to adopt
   edits. Never replace data in a live simulation. Use `content pack` for
   a separate release tree.

## Editor tests

Create the [synthetic course](example.md) as editor objects. Check that
`(2,-3,4)` becomes `(2,4,3)`, identity −Y becomes +Z and a mirrored mesh
still has upward road normals. Export twice and compare logical bytes.
Shuffle object enumeration without changing names or indices and repeat.
Remove wheel 2, duplicate slot 1, point a gate backward and remove an
embedded image in separate trials. Each must identify the offending
object before publication. Test both a directory containing spaces and a
non-ASCII project path while keeping logical asset paths ASCII.
