# Synthetic package and test vectors

[Content v1](README.md) · [Source files](example/) · [Validation cases](tests.md)

## Generate the loose tree

Run the following block at the repository root using Python 3.11 or newer.
Set `OUT` to a new directory for each run. The generator uses the standard
library. Both shell blocks work before C0. The [CLI examples](interfaces.md)
require the corresponding implementation stages.

```sh
OUT="${OUT:-target/content-example}"
python3 - "$OUT" <<'PY'
import hashlib
import json
import shutil
import struct
import sys
from pathlib import Path

root = Path(sys.argv[1])
root.mkdir(parents=True, exist_ok=False)
for src in sorted(Path("docs/content-v1/example").iterdir()):
    shutil.copytree(src, root / src.name)
for path in root.rglob("*.json"):
    path.write_bytes(path.read_bytes().replace(b"\r\n", b"\n"))


def glb(path, meshes):
    data = bytearray()
    views, accessors, nodes, parts, materials = [], [], [], [], []

    def column(rows, kind, fmt, component, **extra):
        offset = len(data)
        for row in rows:
            data.extend(struct.pack("<" + fmt, *row))
        views.append(dict(buffer=0, byteOffset=offset, byteLength=len(data)-offset))
        data.extend(bytes(-len(data) % 4))
        accessors.append(dict(bufferView=len(views)-1, componentType=component,
                              count=len(rows), type=kind, **extra))
        return len(accessors) - 1

    for name, quads, color in meshes:
        points = [v for face in quads for v in face]
        indices = [(4*i+j,) for i in range(len(quads)) for j in (0, 1, 2, 0, 2, 3)]
        xyz = list(zip(*points))
        pos = column(points, "VEC3", "fff", 5126, min=list(map(min, xyz)), max=list(map(max, xyz)))
        idx = column(indices, "SCALAR", "H", 5123)
        primitive = dict(attributes={"POSITION": pos}, mode=4, indices=idx)
        if color is not None:
            primitive["material"] = len(materials)
            materials.append(dict(pbrMetallicRoughness=dict(
                baseColorFactor=color + [1], metallicFactor=0, roughnessFactor=1)))
        nodes.append(dict(name=name, mesh=len(parts)))
        parts.append(dict(primitives=[primitive]))

    model = dict(asset={"version": "2.0"}, scene=0, scenes=[dict(nodes=list(range(len(nodes))))],
                 nodes=nodes, meshes=parts, buffers=[dict(byteLength=len(data))],
                 bufferViews=views, accessors=accessors)
    if materials:
        model["materials"] = materials
    text = json.dumps(model, sort_keys=True, separators=(",", ":")).encode()
    text += b" " * (-len(text) % 4)
    payload = struct.pack("<I4s", len(text), b"JSON") + text + struct.pack("<I4s", len(data), b"BIN\0") + data
    path.write_bytes(struct.pack("<4sII", b"glTF", 2, 12+len(payload)) + payload)


def loop(a, b):
    return [(x, 0, z) for x, z in [
        (-a,-b), (a,-b), (b,-a), (b,a), (a,b), (-a,b), (-b,a), (-b,-a)
    ]]


def raised(v, h):
    return (v[0], h, v[2])


def box(w, h, d):
    base = [(-w,0,-d), (w,0,-d), (w,0,d), (-w,0,d)]
    top = [raised(p, h) for p in base]
    return [base, top[::-1]] + [
        (base[i-1], top[i-1], top[i], base[i]) for i in range(4)
    ]


outer, inner = loop(48, 72), loop(32, 48)
road, walls = [], []
for i in range(8):
    j = (i + 1) % 8
    road.append((outer[i], inner[i], inner[j], outer[j]))
    for a, b in [(outer[i], outer[j]), (inner[j], inner[i])]:
        walls.append((a, b, raised(b, 3), raised(a, 3)))
track = root / "tracks/ring"
glb(track / "collision.glb", [("road", road, None), ("wall", walls, None)])
glb(track / "scene.glb", [("pavement", road, [0.3,0.3,0.3]), ("curb", walls, [0.9,0.3,0.1])])
glb(root / "karts/box/model.glb", [("body", box(0.7,0.5,1.4), [0.1,0.5,0.9])])
glb(root / "characters/pilot/model.glb", [("rider", box(0.25,0.7,0.25), [0.9,0.8,0.1])])

rows = sorted((p.relative_to(root).as_posix(), p.read_bytes())
              for p in root.rglob("*") if p.is_file())
sha = hashlib.sha256
package = sha(b"openkart.package/1\0" + struct.pack("<I", len(rows)))
for name, raw in rows:
    key = name.encode("ascii")
    package.update(struct.pack("<I", len(key)) + key + struct.pack("<Q", len(raw)) + sha(raw).digest())
    print(name, len(raw), sha(raw).hexdigest())
print("package", package.hexdigest())
PY
```

### Check the source documents

With Python `jsonschema` 4.18 or newer available, run the next block in the
same shell. It checks each fixture against the expected document type
and the full schema offline. The fixture's filename stems match the
definition names. The general loader uses [reference roles](package.md#documents).
Duplicate member detection, geometry and cross-file checks are separate.

```sh
python3 - "$OUT" <<'PY'
import json
import sys
from pathlib import Path
from jsonschema import Draft202012Validator

schema = json.loads(Path("docs/content-v1/schema.json").read_bytes())
Draft202012Validator.check_schema(schema)
validator = Draft202012Validator(schema)
sources = sorted(Path(sys.argv[1]).rglob("*.json"))
assert len(sources) == 7
for path in sources:
    doc = json.loads(path.read_bytes())
    assert doc["schema"] == f"openkart.{path.stem}/1"
    validator.validate(doc)
print("7 documents valid")
PY
```

## Expected values

The [package digest](package.md#package-digest) covers all 11 files with LF endings.
The following lines give the logical path, length in bytes and SHA-256.

```text
characters/pilot/character.json 109 c2725a9d3e427dcf0153395620ec71f760575f43ba14251577ee5c4535d75580
characters/pilot/model.glb 1016 81ae1104cfc779a617f72a8f51457670a27b6eca725e8ea46d0c2a1050d3bb8b
karts/box/attachments.json 190 fef086405b736f329e3bbc57eb14c068bf24e20111a2991b7623816c824ac519
karts/box/kart.json 166 fbf51239267b935542558105dd2b74cc28ea9b8c93c355beb9f092696e730916
karts/box/model.glb 1012 a0a112bac4d320de7ec8014af6687215c2c3e1c1089c860c1650a111a9e1cad5
karts/box/physics.json 191 eceb0d2831a51788807176879d2b0c3215461fe102ffdf57970df33c5f3abccd
meta/package.json 303 80bfa9ea302e7493712a7bdcd9f5c56c055cafeb130de93e706f34204096f158
tracks/ring/collision.glb 2312 ee4e5f5765cf0fbfacb5d59f1b36b5a843bee8f4748a40d1eaa4853f1b3735d1
tracks/ring/route.json 1723 c35d6b1cd517e50aca678f63cf3fd63eaaea1cf9e2e987798410dd98e508abec
tracks/ring/scene.glb 2556 513b47679942aa90bd48169c57afad92de274781a5eb4d8f99e058460b125062
tracks/ring/track.json 192 49e995c7275a78bfe1f7f18c7e177ea2decd23a6ee6993bf677fc62556575fc6
package 427bdb102d258e2d33b41a4516ae9ace2618cbac97e06bef10140052a96383c2
```

In [route order](track.md), there are 8 sections, 24 compiled frames,
8 gates, 16 directed edge records, 16 road triangles, 32 wall triangles
and 8 grid slots. The wall pair at the first straight faces into the lane.
The route starts with `[0,0,-60]` facing `[1,0,0]`. The first gate spans
`z = -72..-48`. Slot 0 projects to 4 m before that gate, within the
precision of the section distance calculation.

The sample has two rigid boxes, two colored track meshes, no texture,
no sound and no preview files. Generating these bytes does not run a race.

## Compiled vectors

Use the [course compiler](track.md) and [race identity encoder](runtime.md#race-identity)
with one lap, 16 ms ticks, 2 ms substeps and a 3000 ms grid countdown.
All eight section lengths round to 54.1421356201171875 m. The first
two section rows, four edge rows, gate zero, ordinary surface and the
basis for every slot must match these words.

```text
sections    [54.1421356201171875,0,3,0,1,1,1,0]
            [54.1421356201171875,3,3,2,1,3,1,0]
edges       [1,1] [7,0] [2,2] [0,1]
gate        [0,-1,-48, 0,-1,-72, 0,4,-48, 0,-1,-72, 0,4,-72, 0,4,-48, 1,0,0, 1]
surface     [0,0,0,0,0,0,0,0,0,1,0,0]
basis       [0,0,-1, 1,0,0, 0,1,0]
collision   b6ffe4675901a986aceec16be6c45643d5e5d56e6a8b834697fa17c31cb63fd4
checkpoints 33e9816ce747cd662d309df211c98e1a440911e76ed0631c2ab8993352846dc2
rules       5362badae81a8c468c31885b6424976aa762735fc3b065c5cd9fe685d6e45676
```

### Vehicle vector

Use [standard/1](assets.md#driving-profile) with the example physics,
explicit defaults and empty mapped attributes. The following Python
assignments reconstruct all three reference arrays before pose injection.
Compare each array against the C1 host adapter. Inject slot 0
`[-4,0,-57]` at `v[0:3]` and the basis above at `v[9:18]` for the full
upload. Pose words do not enter the vehicle digest.

```python
v, flags, packet = [0.0] * 512, [0.0] * 36, [0.0] * 43
v[37], v[48] = -1, 4294967295
v[71:77] = [1, 6000, 0.5, 1, 1, 1]
v[88] = 980
v[117:122] = [-1, 1, 1, 1, 1]
v[141] = -58.80000305175781
v[210:214] = [0.5] * 4
v[240:242] = [-1, -1]
v[256:264] = [100, 0.7, 1.4, 2940.000244140625, 0, 588.00006103515625, 3, 1]
v[267], v[271] = 6000, 1
v[274:281] = [1.1, 1.25, 200, 2600, 1725, 2070, 1415]
v[282:289] = [18, 22.25, 5, 5, 0.2, 0.2, 0.2]
v[291:293] = [0.18, 4300]
v[302:304] = [0.02, 0.02]
v[308:310] = [2, 3000]
v[312] = 1000
v[316:323] = [50, 0.2, 0, 200, 0, 200, 50]
v[326:329] = [100, 40, 60]
v[341] = 500
v[351:355] = [1] * 4
flags[12] = flags[15] = flags[20] = 1
packet[1] = -1
packet[10:17] = [1, 1, 1, 0.8, v[259], 0, v[261]]
packet[22:25] = [1] * 3
packet[27:39] = [1] * 12
```

Encode `v[18:]`, `flags` and `packet` as three tables. Use the qualified
keys `example.ring/ring` and `example.ring/box` to compute the journal
resources and room rules hashes. Compare rows before comparing hashes.
The vectors do not certify a host, renderer or lap.

```text
vehicle     945c2333f080563f8f50e23c842847692b8d1ffe94976f44d1b15a9f885c58ee
resources   384bff99be395fa3c7b49347549719d52070db1027631bb5da65537b77df3eb4
room rules  b860f2742a5781c0605a44a402e272fb890529f061128d9766855b7cec6ed953
```

## Packed vectors

The [reference packing algorithm](storage.md) using `ruzstd 0.8.3`
and `pack::encode_zstd` with the OKPK v1 and OKRM v1 headers produces 11 distinct source chunks plus the index.
The canonical index is 2252 bytes, SHA-256
`adfd30c59ba890db5f1f745f1169b5de3deb04f0f1187c06be14a4ce688b1680`.
Read the lines below as pack number, stage, domain, member count, wire
length and wire SHA-256. The final line gives the OKRM length and SHA-256.

```text
0 0 8 1 6348 8553ce10a8bcbbcd883b63bb3aeb1ce273e5c7c3e7a3f9936bc9a0717a4f51ca
1 1 8 4 4592 9d3fc2e3e3cfbb6d3239d0819fe055bab2b0a33f7366d3665c8fd6afab3a6cb9
2 2 9 2 5599 878cda54f0b3eaef81ad3ab80e16a6f52bcfd592573a69a87aff1a95b284a7f0
3 2 10 1 4305 78c60052cecf22b4ed69e09499acfb4a36a1ddd81d7b09c88dbfed6fc3495e98
4 3 9 1 5238 54ab76f4c7df5cf79442f29612010adc8fe7abfe2c544a431b3516afce3ce3b8
5 3 10 3 5638 4daa04dbe5358d3a180b132a10a1403b7c84f767b4456e61b18cee31280640b3
manifest 2045 fb9b7a0fcf7c3ad7c2f48459db240e87eac512e748402790d72dc6f96e0b022d
```
