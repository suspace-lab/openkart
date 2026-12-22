"""Pebble and Mochi, modelled in metres with their noses toward +Z."""

import itertools
from math import cos, sin, tau

from mesh import Mesh, blend, png, rgb

RED = "ff2949"
CORAL = "ff663f"
WHITE = "fff7db"
DARK = "273055"
BLUE = "00bdee"
GOLD = "ffcd29"
SEAT = (0, 0.51, -0.19)
WHEELS = [(s * 0.84, 0.39, z) for z in (0.88, -0.88) for s in (-1, 1)]
EXHAUSTS = [(s * 0.27, 0.4, -1.48) for s in (-1, 1)]


def paint(mesh):
    def stripe(x, y):
        d = abs(x - 127.5)
        c = WHITE if d < 22 or 30 < d < 37 else RED
        return blend(rgb("871437") if c == RED else rgb("a499bf"), rgb(c), y / 100)

    mesh.images["racing"] = png(256, 128, stripe)
    return ("racing", lambda x, y, z, l: (0.5 + 0.49 * x, l))


def pebble():
    k = Mesh("pebble")
    # The unlit profile has no shadow pass. Use an opaque contact patch.
    k.oval("454865", (0, 0.027, 0), (1.16, 0.009, 1.62), 28, 4, 0.67)
    stripes = paint(k)

    def shell(p, r):
        k.oval(None, p, r, 32, 12, 0.56, texture=stripes)

    k.oval(DARK, (0, 0.3, 0), (0.84, 0.17, 1.36), 20, 8, 0.48)
    k.oval(WHITE, (0, 0.39, 0), (0.86, 0.115, 1.45), 24, 8, 0.5)
    shell((0, 0.49, 0.89), (0.68, 0.23, 0.61))
    shell((0, 0.51, -0.91), (0.66, 0.21, 0.47))
    k.oval(DARK, (0, SEAT[1] - 0.07, SEAT[2]), (0.47, 0.07, 0.49), 16, 8, 0.55)
    k.oval(DARK, (0, 0.69, -0.59), (0.46, 0.34, 0.11), 16, 8, 0.6)
    for s in (-1, 1):
        k.oval(RED, (s * 0.81, 0.46, 0), (0.24, 0.2, 0.5), 16, 10, 0.64)
        k.oval(WHITE, (s * 0.84, 0.54, 0.05), (0.19, 0.14, 0.32))
        k.oval(DARK, (s * 0.43, 0.56, 1.438), (0.145, 0.093, 0.05))
        k.oval(GOLD, (s * 0.43, 0.56, 1.46), (0.118, 0.076, 0.045))
        k.oval("870f38", (s * 0.48, 0.55, -1.343), (0.129, 0.088, 0.04))
        k.oval("ff866a", (s * 0.48, 0.565, -1.366), (0.095, 0.055, 0.034))
        k.stem(DARK, (s * 0.43, 0.61, -0.94), (s * 0.43, 0.88, -1.15), 0.049)
    shell((0, 0.91, -1.16), (0.89, 0.089, 0.205))
    for s in (-1, 1):
        k.oval(RED, (s * 0.847, 0.935, -1.16), (0.062, 0.125, 0.222), 12, 8, 0.65)
    for x, y, z in EXHAUSTS:
        k.stem("64719a", (x, y, -1.17), (x, y, z), 0.137, n=20)
        k.stem("e3f6ff", (x, y, z + 0.074), (x, y, z - 0.015), 0.144, n=20)
        k.stem("171733", (x, y, z - 0.015), (x, y, z - 0.021), 0.105, n=20)
        k.stem(CORAL, (x, y, z - 0.021), (x, y, z - 0.025), 0.06, n=16)
    for x, y, z in WHEELS:
        k.oval("343851", (x, y, z), (0.225, 0.39, 0.39), 24, 12, 0.57, axis="x")
        s = 1 if x > 0 else -1
        for offset, r, color in [
            (0.203, 0.27, DARK),
            (0.22, 0.223, WHITE),
            (0.237, 0.11, RED),
            (0.254, 0.055, GOLD),
        ]:
            k.stem(
                color, (x + s * offset, y, z), (x + s * (offset + 0.018), y, z), r, n=20
            )
    k.stem(DARK, (0, 0.56, 0.52), (0, 0.92, 0.27), 0.045)
    for i in range(16):

        def rim(t):
            return 0.29 * cos(t), 0.92 + 0.19 * sin(t), 0.27 + 0.1 * sin(t)

        k.stem(DARK, rim(i * tau / 16), rim((i + 1) * tau / 16), 0.04, n=6)
    return k


def mochi():
    m = Mesh("mochi")
    m.oval(WHITE, (0, 0.32, 0), (0.392, 0.32, 0.341), 20, 12, 0.8)
    for s in (-1, 1):
        m.oval(WHITE, (s * 0.22, 0.142, 0.28), (0.155, 0.13, 0.26))
        m.stem(WHITE, (s * 0.29, 0.38, 0.04), (s * 0.29, 0.4, 0.45), 0.117, 0.089)
        m.oval(BLUE, (s * 0.29, 0.41, 0.45), (0.123, 0.128, 0.127))
        m.oval(WHITE, (s * 0.24, 0.45, 0.417), (0.063, 0.065, 0.07))
    # Two windswept scarf tips, one curling up and one trailing lower.
    m.oval(GOLD, (0, 0.55, 0), (0.434, 0.126, 0.396), 24, 10)
    for h, reach in [(0.02, 0.8), (-0.073, 0.56)]:
        points = [
            (-0.14, 0.55, -0.28),
            (-0.42, 0.5 + h, -0.5),
            (-reach, 0.56 + h * 2, -0.72),
        ]
        for a, b in itertools.pairwise(points):
            m.stem(GOLD, a, b, 0.089, 0.081, 8)
        m.oval(GOLD, points[-1], (0.092, 0.095, 0.081))

    def enamel(x, y):
        # Cream-bordered blue racing stripe and a rising sun on the helmet.
        u, v = (x - 127.5) / 125, (127.5 - y) / 125
        d = (u * u + (v + 0.06) ** 2) ** 0.5
        color = CORAL
        if abs(u) < 0.34:
            color = WHITE
        if abs(u) < 0.25:
            color = BLUE
        if d < 0.29:
            color = DARK
        if d < 0.244:
            color = WHITE
        if d < 0.19:
            color = GOLD if v > -0.09 else BLUE
        if d < 0.19 and abs(v + 0.11 + 0.027 * sin(28 * u)) < 0.022:
            color = WHITE
        edge = min(1, u * u + v * v)
        c = blend(rgb(color), rgb("52255a"), 0.32 * max(0, 0.4 - v) + 0.16 * edge)
        gloss = ((u - 0.52) / 0.23) ** 2 + ((v - 0.56) / 0.14) ** 2
        c = blend(c, rgb("fff6de"), max(0, 1 - gloss) * 0.54)
        return blend(c, rgb("ffdc9f"), 0.33 * edge**6)

    def visor(x, y):
        c = blend(rgb("101332"), rgb("245aaa"), (y / 127) ** 3)
        if y < 27 + x * 0.07:
            c = rgb("354578")
        if ((x - 67) / 21) ** 2 + ((y - 35) / 12) ** 2 < 1 or (x - 99) ** 2 + (
            y - 48
        ) ** 2 < 30:
            c = rgb("efffff")
        return c

    m.images["helmet"] = png(256, 256, enamel)
    m.images["glass"] = png(256, 128, visor)
    m.oval(DARK, (0, 0.665, 0), (0.533, 0.134, 0.504), 24, 10)
    m.oval(
        None,
        (0, 1.096, 0),
        (0.665, 0.582, 0.59),
        36,
        22,
        0.86,
        texture=("helmet", lambda x, y, z, l: (0.5 + 0.49 * x, 0.5 - 0.49 * y)),
    )
    for s in (-1, 1):
        m.oval(
            CORAL, (s * 0.456, 1.54, 0), (0.185, 0.21, 0.154), 18, 12, tilt=-s * 0.45
        )
        for side in (-1, 1):
            m.oval(
                WHITE,
                (s * 0.468, 1.568, side * 0.099),
                (0.108, 0.139, 0.06),
                16,
                10,
                tilt=-s * 0.45,
            )
        m.oval(DARK, (s * 0.62, 1.062, 0), (0.08, 0.213, 0.211))
        m.oval(BLUE, (s * 0.676, 1.062, 0), (0.065, 0.169, 0.17))
        m.oval(GOLD, (s * 0.73, 1.062, 0), (0.033, 0.076, 0.076))
    m.oval(DARK, (0, 1.091, 0.423), (0.605, 0.326, 0.248), 28, 14, 0.68)
    m.oval(
        None,
        (0, 1.097, 0.461),
        (0.57, 0.286, 0.243),
        32,
        16,
        0.71,
        texture=("glass", lambda x, y, z, l: (0.5 - 0.49 * x, 0.5 - 0.49 * y)),
    )
    return m
