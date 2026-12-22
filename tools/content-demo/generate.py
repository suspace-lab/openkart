#!/usr/bin/env python3
"""Generate the Suncoast loose collection in a new directory. Python 3.9+ stdlib only."""

import argparse
import hashlib
import json
import struct
from pathlib import Path

import actors
import suncoast
from mesh import save


def document(path, kind, **fields):
    path.parent.mkdir(exist_ok=True, parents=True)
    data = dict(schema="openkart." + kind + "/1", **fields)
    path.write_text(
        json.dumps(data, ensure_ascii=False, indent=2) + "\n", encoding="utf8"
    )


def digest(root):
    files = sorted(p for p in root.rglob("*") if p.is_file())
    h = hashlib.sha256(b"openkart.package/1\0" + struct.pack("<I", len(files)))
    for path in files:
        name = path.relative_to(root).as_posix().encode()
        data = path.read_bytes()
        h.update(struct.pack("<I", len(name)) + name + struct.pack("<Q", len(data)))
        h.update(hashlib.sha256(data).digest())
    return h.hexdigest()


def asset(root, kind, key, en, zh, **fields):
    folder = root / (kind + "s") / key
    name = {"en": en, "zh-CN": zh}
    document(folder / (kind + ".json"), kind, id=key, name=name, **fields)
    return folder, name


def package(root, key, name, kind, dependencies=()):
    lists = {"karts": [], "characters": [], "tracks": []}
    lists[kind + "s"].append(key)
    package_id = "demo." + key
    version = "1.0.0" if key == "mochi" else "1.1.0"
    document(
        root / "meta/package.json",
        "package",
        id=package_id,
        version=version,
        name=name,
        author="OpenKart contributors",
        license="MIT OR Apache-2.0",
        dependencies=dependencies,
        **lists,
    )
    if not dependencies:
        return {"id": package_id, "version": version, "sha256": digest(root)}


def generate(root):
    root.mkdir(parents=True)
    kart = root / "deps/demo.pebble"
    k, name = asset(
        kart,
        "kart",
        "pebble",
        "Pebble",
        "糖果石 Pebble",
        model="model.glb",
        physics="physics.json",
        attachments="attachments.json",
    )
    document(
        k / "physics.json",
        "physics",
        profile="standard/2",
        massKg=100,
        halfWidthM=1.112,
        halfLengthM=1.51,
        forwardForceN=2250,
        dragFactor=0.7,
        maxSteerDeg=10,
    )
    document(
        k / "attachments.json",
        "attachments",
        seat=actors.SEAT,
        wheels=actors.WHEELS,
        exhausts=actors.EXHAUSTS,
    )
    save(k / "model.glb", actors.pebble())
    pebble = package(kart, "pebble", name, "kart")

    rider = root / "deps/demo.mochi"
    m, name = asset(
        rider, "character", "mochi", "Mochi", "团子 Mochi", model="model.glb"
    )
    save(m / "model.glb", actors.mochi())
    mochi = package(rider, "mochi", name, "character")

    t, name = asset(
        root,
        "track",
        "suncoast",
        "Suncoast Circuit",
        "阳光海湾环道",
        laps=1,
        scene="scene.glb",
        route="route.json",
        collision="collision.glb",
    )
    scene, floor, wall, route = suncoast.build()
    document(t / "route.json", "route", **route)
    save(t / "collision.glb", floor, wall)
    save(t / "scene.glb", scene)
    package(root, "suncoast", name, "track", [pebble, mochi])
    print(root, sum(p.stat().st_size for p in root.rglob("*") if p.is_file()), "bytes")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    try:
        generate(args.output)
    except FileExistsError:
        parser.error(f"Choose a new output directory. Already exists: {args.output}")
