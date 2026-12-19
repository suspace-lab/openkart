#!/usr/bin/env python3
"""Regenerate the SMAA Medium fixtures using the original AreaTex generator.

Pass the upstream Scripts/AreaTex.py from https://github.com/iryoku/smaa as
the sole argument. The reference evaluates the zero-subsample orthogonal
table at integer endpoints and quantizes coverage to the two UNORM passes.
Only the upstream scalar functions are loaded, without its image dependencies.
"""
import ast
import math
import operator
from pathlib import Path
import sys

WIDTH, HEIGHT = 48, 40
RADIUS = 16


def load_area(path):
    scope = dict(vars(math), operator=operator, SMOOTH_MAX_DISTANCE=32)
    functions = {"vec2", "lerp", "saturate", "smootharea", "areaortho"}
    tree = ast.parse(path.read_text())
    selected = ast.Module(
        body=[item for item in tree.body if getattr(item, "name", None) in functions],
        type_ignores=[],
    )
    exec(compile(selected, str(path), "exec"), scope)
    return scope["areaortho"]


def srgb_to_linear(c):
    c /= 255
    return c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4


def linear_to_srgb(c):
    return c * 12.92 if c <= 0.0031308 else 1.055 * c ** (1 / 2.4) - 0.055


def unorm(c):
    return int(c * 255 + 0.5)


def reference(pixels, area):
    # Luma threshold and local contrast adaptation operate on encoded RGB.
    luma = {
        p: sum(c * weight for c, weight in zip(rgba, (0.2126, 0.7152, 0.0722))) / 255
        for p, rgba in pixels.items()
    }

    def clamp(x, y):
        return min(max(x, 0), WIDTH - 1), min(max(y, 0), HEIGHT - 1)

    edges = [set(), set()]
    for x, y in pixels:
        def delta(a, b):
            return abs(luma[clamp(*a)] - luma[clamp(*b)])

        center = x, y
        west, north = (x - 1, y), (x, y - 1)
        dw, dn = delta(center, west), delta(center, north)
        threshold = max(0.1, 0.5 * max(
            dw, dn, delta(center, (x + 1, y)), delta(center, (x, y + 1)),
            delta(west, (x - 2, y)), delta(north, (x, y - 2)),
        ))
        if dw >= threshold:
            edges[0].add(center)
        if dn >= threshold:
            edges[1].add(center)

    # Decompose each oriented edge mask into uninterrupted runs. Perpendicular
    # edge bits mark cuts even if the edge exists on both sides of the cut.
    weights = [{}, {}]
    for axis, (lines, span) in enumerate(((WIDTH, HEIGHT), (HEIGHT, WIDTH))):
        def point(line, along):
            return (line, along) if axis == 0 else (along, line)

        for line in range(lines):
            before = [point(line - 1, n) in edges[1 - axis] for n in range(span + 1)]
            after = [point(line, n) in edges[1 - axis] for n in range(span + 1)]
            runs = []
            for n in range(span):
                if point(line, n) not in edges[axis]:
                    continue
                if not runs or n != runs[-1][-1] + 1 or before[n] or after[n]:
                    runs.append([])
                runs[-1].append(n)
            for run in runs:
                for n in run:
                    start, end = max(run[0], n - RADIUS), min(run[-1], n + RADIUS) + 1
                    pattern = before[start] * 4 + before[end] * 8 + after[start] + after[end] * 2
                    weights[axis][point(line, n)] = tuple(
                        unorm(w) for w in area(pattern, n - start, end - n - 1, 0.0)
                    )

    rgb_linear = {
        point: [*map(srgb_to_linear, rgba[:3]), rgba[3] / 255]
        for point, rgba in pixels.items()
    }
    result = bytearray()
    for (x, y), original in pixels.items():
        choices = []
        for axis, (dx, dy) in enumerate(((1, 0), (0, 1))):
            w0 = weights[axis].get((x, y), (0, 0))[0]
            w1 = weights[axis].get((x + dx, y + dy), (0, 0))[1]
            choices.append((max(w0, w1), axis, w0, w1, dx, dy))
        peak, _, w0, w1, dx, dy = max(choices)
        if not peak:
            result.extend(original)
            continue
        # A bilinear tap displaced by a weight contributes that weight again
        # when the two taps are combined. Alpha remains linear throughout.
        a, b = w0 * w0 / (255 * (w0 + w1)), w1 * w1 / (255 * (w0 + w1))
        colors = zip(rgb_linear[(x, y)], rgb_linear[clamp(x - dx, y - dy)],
                     rgb_linear[clamp(x + dx, y + dy)])
        for channel, (center, lo, hi) in enumerate(colors):
            linear = (1 - a - b) * center + a * lo + b * hi
            result.append(unorm(linear_to_srgb(linear) if channel < 3 else linear))
    return result


def main():
    area = load_area(Path(sys.argv[1]))
    light, dark = (238, 215, 252, 248), (12, 28, 17, 90)
    fixtures = {
        "aligned-x": lambda x, y: light if x >= 17 else dark,
        "aligned-y": lambda x, y: light if y >= 18 else dark,
        "stair-x": lambda x, y: light if y >= 9 + x // 4 else dark,
        "stair-y": lambda x, y: light if x >= 31 - y // 4 else dark,
        "corners": lambda x, y: light if 10 <= x < 36 and 7 <= y < 29 else dark,
        "search-limit": lambda x, y: light if y >= 12 + (x >= 8) + (x >= 39) else dark,
        "flat": lambda x, y: (117, 126, 80, 255),
        "below-threshold": lambda x, y: (96 + 24 * ((x + y) % 2), 111, 89, 255),
    }
    output = bytearray()
    for fixture in fixtures.values():
        pixels = {(x, y): fixture(x, y) for y in range(HEIGHT) for x in range(WIDTH)}
        output.extend(channel for rgba in pixels.values() for channel in rgba)
        output.extend(reference(pixels, area))
    Path(__file__).with_name("medium-48x40.rgba").write_bytes(output)


if __name__ == "__main__":
    main()
