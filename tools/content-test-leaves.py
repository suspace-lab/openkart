"""Split a generated Ring test tree into a track and two pinned leaf packages."""
from hashlib import sha256
import json
from pathlib import Path
from struct import pack
import sys


def digest(root):
    paths = sorted(p for p in root.rglob("*") if p.is_file())
    h = sha256(b"openkart.package/1\0" + pack("<I", len(paths)))
    for path in paths:
        name = path.relative_to(root).as_posix().encode()
        data = path.read_bytes()
        h.update(pack("<I", len(name)) + name + pack("<Q", len(data)) + sha256(data).digest())
    return h.hexdigest()


def split(root):
    manifest = root / "meta/package.json"
    original = json.loads(manifest.read_bytes())
    track = dict(original, karts=[], characters=[], dependencies=[])
    for kind, owner in [("karts", "example.vehicle"), ("characters", "example.rider")]:
        leaf = root / "deps" / owner
        (leaf / "meta").mkdir(parents=True)
        (root / kind).rename(leaf / kind)
        doc = dict(original, id=owner, tracks=[], karts=[], characters=[])
        doc[kind] = original[kind]
        (leaf / "meta/package.json").write_text(json.dumps(doc))
        track["dependencies"].append(dict(id=owner, version=doc["version"], sha256=digest(leaf)))
    manifest.write_text(json.dumps(track))


if __name__ == "__main__":
    split(Path(sys.argv[1]))
