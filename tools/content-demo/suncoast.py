"""One shared survey for every metre of road, visual edge and physical barrier."""

from math import atan, cos, hypot, pi, sin, tau

from mesh import Mesh, blend, png, rgb

HALF = 10
WALL = 0.82
CREAM = "fff9e3"
NAVY = "23345d"
CHERRY = "ff344d"
ORANGE = "ff893b"
LEMON = "ffda36"
OCEAN = "00c0e6"
MINT = "14d59b"


def world(p):
    # Keep the entire driving surface in +X/-Z. At the world origin the
    # current host showed suspension dips on the otherwise level straight.
    x, y, z = p
    return x + 50, y, z - 240


def survey():
    # 4 m samples on the straights. Two 60 m headlands and an inland kink.
    for z in range(0, 60, 4):
        yield 0, z, 0
    for i in range(48):
        a = i * pi / 48
        yield 60 - 60 * cos(a), 60 + 60 * sin(a), a
    for i in range(36):
        a = i * pi / 36
        slope = 18 * pi / 144 * sin(2 * a)
        yield 120 + 18 * sin(a) ** 2, 60 - 4 * i, pi - atan(slope)
    for i in range(48):
        a = pi + i * pi / 48
        yield 60 - 60 * cos(a), -84 + 60 * sin(a), a
    for z in range(-84, 0, 4):
        yield 0, z, 0


def offset(frame, side, height=0, along=0):
    x, z, a = frame
    return (
        x + side * cos(a) + along * sin(a),
        height,
        z - side * sin(a) + along * cos(a),
    )


def road(scene):
    frames = list(survey())
    route = {"sections": [], "spawns": [[0, 0, -17], [3, 0, -17]]}
    floor, wall = Mesh("road", True, world), Mesh("wall", True, world)
    for i, p in enumerate(frames):
        q = frames[(i + 1) % len(frames)]
        if i % 6 == 0:
            route["sections"].append({"gateWidth": 2 * HALF, "frames": []})
        route["sections"][-1]["frames"].append(
            {"position": offset(p, 0), "forward": [sin(p[2]), 0, cos(p[2])]}
        )

        def band(d0, d1, h=0, p=p, q=q):
            return (
                offset(p, d0, h),
                offset(q, d0, h),
                offset(q, d1, h),
                offset(p, d1, h),
            )

        base = band(-HALF, HALF)
        floor.flat(None, *base)
        scene.flat("626785", *base)
        for s in (-1, 1):
            edge = HALF * s
            # Drivable kerbs are flush, with a small depth bias for paint.
            scene.flat(CHERRY if i % 2 else CREAM, *band(edge, s * 8.9, 0.012))
            scene.flat(CREAM, *band(s * 8.52, s * 8.68, 0.013))
            scene.flat("545b78", *band(s * 7.8, s * 8.52, 0.008))
            if i % 3 == 1:
                scene.flat("bbc6da", *band(s * 3.54, s * 3.69, 0.008))
            face = (
                offset(p, edge),
                offset(q, edge),
                offset(q, edge, WALL),
                offset(p, edge, WALL),
            )
            if s < 0:
                face = face[::-1]
            wall.flat(None, *face)
            scene.flat(ORANGE, *face, light=0.6)
            scene.flat("b95b42", *band(edge, edge + s * 0.63, -0.02))
            # Rolled coping recedes behind the vertical collision plane.
            profile = [
                (0, WALL),
                (0.07, 0.94),
                (0.2, 1),
                (0.63, 1),
                (0.78, 0.87),
                (0.78, -2.4),
            ]
            for j, (v, k) in enumerate(profile[1:]):
                u, h = profile[j]

                def at(f, d, y, edge=edge, s=s):
                    return offset(f, edge + s * d, y)

                scene.flat(
                    ORANGE,
                    at(p, u, h),
                    at(q, u, h),
                    at(q, v, k),
                    at(p, v, k),
                    light=(0.72, 0.87, 0.97, 0.73, 0.48)[j],
                )
            for y, h, c in [(0.11, 0.22, "e55b39"), (0.55, 0.68, "ffcb65")]:
                scene.flat(
                    c,
                    offset(p, edge - 0.01 * s, y),
                    offset(q, edge - 0.01 * s, y),
                    offset(q, edge - 0.01 * s, h),
                    offset(p, edge - 0.01 * s, h),
                )
            if i % 4 == 0 and (15 <= i < 63 or 99 <= i < 147) and s < 0:
                arrow(scene, p)
    return floor, wall, route


def arrow(scene, p):
    def panel(d, x, y):
        return offset(p, -10.5 + d, y, x)

    scene.flat(
        NAVY,
        *(panel(0, x, y) for x, y in [(-1.6, 1), (1.6, 1), (1.6, 2.6), (-1.6, 2.6)]),
    )
    for x in (-1.4, -0.07):
        for s in (-1, 1):
            scene.flat(
                LEMON,
                panel(0.02, x, 1.8 + s * 0.65),
                panel(0.02, x + 0.6, 1.8 + s * 0.65),
                panel(0.02, x + 1.19, 1.8),
                panel(0.02, x + 0.59, 1.8),
            )


def start(scene):
    for i in range(24):
        for j in range(3):
            x, z = (i - 12) * 0.72, (j - 1.5) * 0.72
            scene.flat(
                CREAM if (i + j) % 2 else NAVY,
                (x, 0.023, z),
                (x, 0.023, z + 0.72),
                (x + 0.72, 0.023, z + 0.72),
                (x + 0.72, 0.023, z),
            )
    for z in (-1.22, 1.09):
        scene.flat(
            LEMON,
            (-8.7, 0.02, z),
            (-8.7, 0.02, z + 0.13),
            (8.7, 0.02, z + 0.13),
            (8.7, 0.02, z),
        )
    # A hand-drawn six by seven block alphabet flanked by racing checks.
    glyphs = {
        "S": [30, 33, 32, 30, 1, 33, 30],
        "U": [33, 33, 33, 33, 33, 33, 30],
        "N": [33, 49, 57, 45, 39, 35, 33],
        "C": [30, 33, 32, 32, 32, 33, 30],
        "O": [30, 33, 33, 33, 33, 33, 30],
        "A": [12, 18, 33, 33, 63, 33, 33],
        "T": [63, 12, 12, 12, 12, 12, 12],
    }

    def sign(x, y):
        if x < 128 or x >= 896:
            return rgb(CREAM if (x // 32 + y // 32) % 2 else NAVY)
        u, v = (x - 140 - (64 - y) // 6) // 12, (y - 22) // 12
        if 0 <= u < 62 and 0 <= v < 7 and u % 8 < 6:
            letter = "SUNCOAST"[u // 8]
            if glyphs[letter][v] & (32 >> (u % 8)):
                return rgb(CREAM if u < 24 else LEMON)
        return blend(rgb("154c96"), rgb("202355"), y / 128)

    scene.images["sign"] = png(1024, 128, sign)
    scene.oval(CHERRY, (0, 7.1, 0), (11.74, 1.48, 0.63), 32, 12, 0.31)
    scene.panel(
        "sign",
        (10, 8.35, -0.66),
        (-10, 8.35, -0.66),
        (-10, 5.85, -0.66),
        (10, 5.85, -0.66),
    )
    for s in (-1, 1):
        x = s * 11
        scene.stem(CHERRY, (x, -2, 0), (x, 7.26, 0), 0.87, 0.7, 16)
        for y in (1, 3, 5):
            scene.stem(CREAM, (x, y, 0), (x, y + 0.62, 0), 0.89, 0.87, 16)
        scene.oval(LEMON, (x, 8.28, 0), (0.58, 0.61, 0.58))
        for z in (-10, 12, 24, 36):
            scene.stem(CREAM, (x, -1, z), (x, 5, z), 0.082)
            scene.flat(
                (OCEAN, CHERRY, LEMON, MINT)[(z // 12) % 4],
                (x, 5, z),
                (x, 3.6, z),
                (x + s * 1.95, 4.58, z + 0.3),
            )
    for i in range(24):
        x = i * 0.88 - 10.56
        scene.flat(
            [OCEAN, CHERRY, LEMON, MINT][i % 4],
            (x, 5.78, -0.2),
            (x + 0.82, 5.78, -0.2),
            (x + 0.4, 5.02, -0.2),
        )


def palm(scene, x, z, h):
    # Segment the trunk and fold each frond around its central rib.
    for i in range(6):

        def trunk(t):
            return x + 0.91 * (t / 6) ** 2, h * t / 6 - 0.22, z

        scene.stem(
            "b2653c" if i % 2 else "dc8741",
            trunk(i),
            trunk(i + 1),
            0.41 - i * 0.032,
            0.36 - i * 0.032,
            8,
        )
    for j in range(9):
        angle = j * tau / 9 + x
        length = h * (0.47 + 0.13 * (j % 2))

        def blade(u, w, length=length, j=j, angle=angle):
            r = length * u
            y = (
                h
                + (sin(u * pi) * 0.26 - u * (0.14 if j % 2 else 0.34) - abs(w) * 0.16)
                * length
            )
            return (
                x + 0.91 + r * cos(angle) - w * sin(angle),
                y,
                z + r * sin(angle) + w * cos(angle),
            )

        for k in range(5):
            a, b = k / 5, (k + 1) / 5
            for s in (-1, 1):

                def width(t, s=s, length=length):
                    return s * 0.19 * length * (0.055 + sin(pi * t))

                scene.flat(
                    ("009b76", "70e64d", "05ca80")[j % 3],
                    blade(a, 0),
                    blade(b, 0),
                    blade(b, width(b)),
                    blade(a, width(a)),
                    light=0.84 if s == 1 else 0.62,
                )
    for s in (-1, 1):
        scene.oval(
            "aa5137", (x + 0.91 + s * 0.38, h - 0.45, z), (0.45, 0.54, 0.44), 8, 6
        )


def lighthouse(scene, x, z):
    for j in range(5):
        scene.stem(
            CHERRY if j % 2 == 0 else CREAM,
            (x, 4 * j, z),
            (x, 4 * j + 4, z),
            4.25 - 0.44 * j,
            4.25 - 0.44 * (j + 1),
            20,
        )
    for y, h, r, q, c in [
        (19.7, 0.86, 3.42, 3.42, NAVY),
        (20.56, 3.3, 2.19, 2.19, "fff56c"),
        (23.86, 0.46, 2.94, 2.94, NAVY),
        (24.32, 2.32, 2.94, 0.35, CHERRY),
    ]:
        scene.stem(c, (x, y, z), (x, y + h, z), r, q, 20)
    for i in range(8):
        u, v = x + 2.18 * cos(i * pi / 4), z + 2.18 * sin(i * pi / 4)
        scene.stem(NAVY, (u, 20, v), (u, 24, v), 0.115)
    scene.oval(LEMON, (x, 26.91, z), (0.66, 0.66, 0.66))


def check_island(x, z, radius):
    """Reserve the full road width and coping on every segment."""
    frames = list(survey())
    for i, (a, b, _) in enumerate(frames):
        c, d, _ = frames[i - 1]
        dx, dz = c - a, d - b
        t = ((x - a) * dx + (z - b) * dz) / (dx * dx + dz * dz)
        t = max(0, min(1, t))
        if hypot(x - a - t * dx, z - b - t * dz) < HALF + 0.78 + radius:
            raise ValueError(f"Island at {(x, z)} overlaps segment {i}")


def coast(scene):
    scene.images["sky"] = png(
        4, 256, lambda x, y: blend(rgb("c2fff6"), rgb("249dfa"), (y / 238) ** 0.64)
    )
    # Tall split-screen views can see above the rim of the sky cylinder.
    zenith = scene.vertex((60, 360, 0), (0.5, 386 / 400))
    for i in range(40):

        def sky(k, y):
            a = k * tau / 40
            return scene.vertex(
                (60 + 720 * sin(a), y, 720 * cos(a)), (0.5, (y + 26) / 400)
            )

        scene.face(
            sky(i, -24), sky(i + 1, -24), sky(i + 1, 360), sky(i, 360), image="sky"
        )
        scene.face(sky(i, 360), sky(i + 1, 360), zenith, image="sky")
        a = i * tau / 40
        x, z = 60 + 318 * cos(a), 318 * sin(a)
        scene.oval(
            "6ad6c9", (x, -6, z), (48, 15 + 22 * sin(3 * a) ** 2, 54), 12, 8, 0.69
        )
        if i % 2 == 0:
            for j in range(4):
                scene.oval(
                    "ffffff",
                    (
                        60 + 218 * cos(a) + 15 * cos(j * 1.6),
                        23 + 6 * sin(i) + j * 3,
                        218 * sin(a) + 15 * sin(j * 1.6),
                    ),
                    (16, 5 + j, 16),
                    12,
                    8,
                )
    scene.flat(
        "16d1df", (-780, -2, -780), (-780, -2, 780), (780, -2, 780), (780, -2, -780)
    )
    for i in range(560):
        x, z = sin(12 * i) * 203, cos(3.7 * i) * 216
        scene.flat(
            "89fff1",
            (x - 4, -1.94, z),
            (x, -1.94, z + 0.74),
            (x + 4, -1.94, z),
            (x, -1.94, z - 0.74),
        )
    for x, z in [(-45, 120), (186, 149)]:
        check_island(x, z, 18)
        scene.oval("ffcb76", (x, -2, z), (18, 3.2, 16))
        lighthouse(scene, x, z)
    for i, (x, z) in enumerate(
        [
            (-19, -9),
            (19, -3),
            (19, 14),
            (-21, 14),
            (23, 49),
            (-29, 58),
            (-5, 113),
            (61, 97),
            (82, 138),
            (96, 80),
            (141, 52),
            (115, 3),
            (158, -25),
            (102, -66),
            (139, -104),
            (80, -119),
            (24, -158),
            (31, -90),
            (-21, -80),
            (23, -46),
            (-21, -26),
        ]
    ):
        check_island(x, z, 7.2)
        scene.oval("ffe39a", (x, -2, z), (7.2, 2.51, 7.2), 12, 6)
        palm(scene, x, z, 7 + i % 5)
        for j in range(4):
            scene.oval(
                ("00c089", "94e343")[j % 2],
                (x + 3 * cos(j * 2), 0.52, z + 3 * sin(j * 2)),
                (2, 1.4 + j * 0.27, 2),
                10,
                6,
            )


def build():
    scene = Mesh("suncoast", transform=world)
    floor, wall, route = road(scene)
    start(scene)
    coast(scene)

    for section in route["sections"]:
        for frame in section["frames"]:
            frame["position"] = world(frame["position"])
    route["spawns"] = list(map(world, route["spawns"]))
    return scene, floor, wall, route
