"""Small self-contained triangle writer for OpenKart's static GLB profile."""

import json
import math
import struct
import zlib
from math import cos, sin, tau


def rgb(color):
    return tuple(bytes.fromhex(color))


def blend(a, b, t):
    t = max(0, min(1, t))
    return tuple(round(x + (y - x) * t) for x, y in zip(a, b))


def png(width, height, pixel):
    def chunk(tag, data):
        return (
            struct.pack(">I", len(data))
            + tag
            + data
            + struct.pack(">I", zlib.crc32(tag + data))
        )

    rows = bytearray()
    for y in range(height):
        rows.append(0)
        for x in range(width):
            rows.extend(pixel(x, y))
    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0))
        + chunk(b"IDAT", zlib.compress(rows, 9))
        + chunk(b"IEND", b"")
    )


def compact(data):
    return json.dumps(data, separators=(",", ":"), allow_nan=False).encode()


def unit(vector):
    # Keep the operation order fixed. Different versions of math.hypot
    # can round UVs differently and change which vertices share an index.
    x, y, z = vector
    length = math.sqrt(x * x + y * y + z * z)
    return x / length, y / length, z / length


class Mesh:
    """One indexed primitive per image. Visual UVs address a baked light ramp
    per paint colour, or a custom image for illustrated surfaces.
    """

    def __init__(self, name, collision=False, transform=None):
        self.transform = transform
        self.name = name
        self.collision = collision
        self.images = {}
        self.groups = {}
        self.ramps = {}

    def vertex(self, p, paint, light=0.77):
        if self.transform:
            p = self.transform(p)
        if self.collision:
            return tuple(p)
        if isinstance(paint, str):
            row = self.ramps.setdefault(paint, len(self.ramps))
            return (*p, (0.5 + 127 * light) / 128, (row + 0.5) / 128)
        return (*p, *paint)

    def face(self, *vertices, image="paint"):
        points, indices = self.groups.setdefault(image, ({}, []))
        ids = [points.setdefault(p, len(points)) for p in vertices]
        for i in range(2, len(ids)):
            indices.extend((ids[0], ids[i - 1], ids[i]))

    def flat(self, color, *points, light=0.77):
        self.face(*(self.vertex(p, color, light) for p in points))

    def panel(self, image, *points):
        self.face(
            *(
                self.vertex(p, uv)
                for p, uv in zip(points, [(0, 0), (1, 0), (1, 1), (0, 1)])
            ),
            image=image,
        )

    def palette(self):
        # Shaded underside, sky bounce, warm light and a narrow satin highlight.
        colors = list(map(rgb, self.ramps))
        assert len(colors) <= 128

        def sample(x, y):
            c = colors[y // 2] if y // 2 < len(colors) else (0, 0, 0)
            shade = tuple(round(v * k) for v, k in zip(c, (0.46, 0.51, 0.68)))
            if c == (255, 255, 255):
                return blend((189, 225, 255), c, x / 78)
            return blend(
                blend(shade, c, x / 97),
                (255, 255, 240),
                0.4 * (max(0, x - 97) / 30) ** 3,
            )

        return png(128, 256, sample)

    def oval(
        self, color, center, radii, n=12, m=8, power=1, axis="y", tilt=0, texture=None
    ):
        """Superellipsoid, optionally rotated in XY. Share the pole on each cap."""

        def spow(v, exponent):
            return math.copysign(abs(v) ** exponent, v)

        def point(i, j):
            a, b = i * tau / n, (j / m - 0.5) * math.pi
            x, y, z = sin(a) * cos(b), sin(b), cos(a) * cos(b)
            if j in (0, m):
                x, z = 0, 0
            if axis == "x":
                x, y = y, -x

            def rotate(x, y, z):
                return x * cos(tilt) - y * sin(tilt), y * cos(tilt) + x * sin(tilt), z

            local = [spow(v, power) for v in (x, y, z)]
            if axis == "x":
                # Keep the tread circular while rounding the tyre shoulders.
                radius = abs(cos(b)) ** power if 0 < j < m else 0
                local[1:] = [-sin(a) * radius, cos(a) * radius]
            delta = rotate(*(v * r for v, r in zip(local, radii)))
            p = tuple(c + d for c, d in zip(center, delta))
            normal = rotate(*(spow(v, 2 - power) for v in (x, y, z)))
            nx, ny, nz = unit(normal)
            light = 0.51 + 0.485 * (0.42 * nx + 0.84 * ny - 0.34 * nz)
            if texture:
                return self.vertex(p, texture[1](*local, light))
            return self.vertex(p, color, light)

        rows = [[point(i, j) for i in range(n)] for j in range(m + 1)]
        for j in range(m):
            for i in range(n):
                ring = [rows[j][i - 1], rows[j][i], rows[j + 1][i], rows[j + 1][i - 1]]
                if j == 0:
                    ring.pop(0)
                if j == m - 1:
                    ring.pop()
                self.face(*ring, image=texture[0] if texture else "paint")

    def stem(self, color, a, b, r, end=None, n=10):
        """Tapered cylinder between two points."""

        def cross(u, v):
            x, y, z = u
            i, j, k = v
            return y * k - z * j, z * i - x * k, x * j - y * i

        d = unit(tuple(y - x for x, y in zip(a, b)))
        u = unit(cross(d, (0, 1, 0) if abs(d[1]) < 0.9 else (1, 0, 0)))
        v = cross(d, u)

        def rim(p, radius):
            for i in range(n):
                angle = tau * i / n
                normal = [x * cos(angle) + y * sin(angle) for x, y in zip(u, v)]
                x, y, z = normal
                yield self.vertex(
                    [c + t * radius for c, t in zip(p, normal)],
                    color,
                    0.52 + 0.45 * (0.4 * x + 0.85 * y - 0.3 * z),
                )

        low = list(rim(a, r))
        high = list(rim(b, r if end is None else end))
        for i in range(n):
            self.face(low[i - 1], low[i], high[i], high[i - 1])
        self.face(*reversed(low))
        self.face(*high)


def save(path, *meshes):
    data = bytearray()
    doc = {
        "asset": {"version": "2.0"},
        "scene": 0,
        "scenes": [{"nodes": list(range(len(meshes)))}],
        "nodes": [],
        "meshes": [],
        "bufferViews": [],
        "accessors": [],
        "buffers": [],
    }

    def add(key, value):
        items = doc.setdefault(key, [])
        items.append(value)
        return len(items) - 1

    def view(blob):
        data.extend(bytes(-len(data) % 4))
        idx = add(
            "bufferViews",
            {"buffer": 0, "byteOffset": len(data), "byteLength": len(blob)},
        )
        data.extend(blob)
        return idx

    def column(rows, kind, fmt):
        pack = struct.Struct("<" + fmt)
        raw = b"".join(pack.pack(*row) for row in rows)
        info = {
            "bufferView": view(raw),
            "componentType": {"H": 5123, "I": 5125}.get(fmt, 5126),
            "count": len(rows),
            "type": kind,
        }
        if kind == "VEC3":
            columns = list(zip(*pack.iter_unpack(raw)))
            info.update(min=list(map(min, columns)), max=list(map(max, columns)))
        return add("accessors", info)

    for mesh in meshes:
        primitives = []
        add(
            "nodes",
            {"name": mesh.name, "mesh": add("meshes", {"primitives": primitives})},
        )
        if not mesh.collision:
            mesh.images["paint"] = mesh.palette()
        for image, (points, indices) in mesh.groups.items():
            attr = {"POSITION": column([p[:3] for p in points], "VEC3", "fff")}
            prim = {
                "attributes": attr,
                "indices": column(
                    [(i,) for i in indices],
                    "SCALAR",
                    "H" if len(points) <= 65536 else "I",
                ),
            }
            if not mesh.collision:
                attr["TEXCOORD_0"] = column([p[3:] for p in points], "VEC2", "ff")
                source = add(
                    "images",
                    {"mimeType": "image/png", "bufferView": view(mesh.images[image])},
                )
                texture = add("textures", {"source": source})
                pbr = {
                    "baseColorTexture": {"index": texture},
                    "baseColorFactor": [1, 1, 1, 1],
                }
                prim["material"] = add(
                    "materials", {"doubleSided": True, "pbrMetallicRoughness": pbr}
                )
            primitives.append(prim)
        print(mesh.name, sum(len(i) // 3 for _, i in mesh.groups.values()), "triangles")
    doc["buffers"].append({"byteLength": len(data)})
    meta = compact(doc)
    meta += b" " * (-len(meta) % 4)
    data.extend(bytes(-len(data) % 4))
    path.write_bytes(
        struct.pack(
            "<4sIII4s", b"glTF", 2, 28 + len(meta) + len(data), len(meta), b"JSON"
        )
        + meta
        + struct.pack("<I4s", len(data), b"BIN\0")
        + data
    )
