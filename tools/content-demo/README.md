# Suncoast Circuit

Generate and drive an original [Content v1](../../docs/content-v1/README.md)
collection. All geometry, lettering and texture pixels come from these scripts.
Use Python 3.10+ and the standard library. Run from the repository root on a
supported Unix desktop. Both output directories must be new.

```sh
cargo build --locked --bin openkart --bin openkart-content-tools
python3 tools/content-demo/generate.py target/suncoast
target/debug/openkart content validate target/suncoast
target/debug/openkart-content-tools pack target/suncoast --output target/suncoast-release
target/debug/openkart-content-tools verify target/suncoast-release
target/debug/openkart run --content target/suncoast-release --windowed
```

Use `--content target/suncoast` to drive the loose collection. For a first-frame
comparison, add `--screenshot` with a different new PNG path to each run.
The stock headless CLI holds the throttle and requires external steering
through the race host API to follow the bends.

| Package | Selection | Source |
| --- | --- | --- |
| Root | `demo.suncoast/suncoast` | `suncoast.py` builds the coastal scenery, 28 gates, road and inward-facing walls from a common survey. |
| Kart | `demo.pebble/pebble` | `actors.py` supplies the vehicle, wheels, exhaust outlets and seat position. |
| Rider | `demo.mochi/mochi` | `actors.py` builds a seated character in seat-local coordinates, facing +Z. |

The root pins both leaf packages under `deps/`. Edit the scripts and generate
a fresh directory to recalculate pins. Each leaf also validates independently.
`mesh.py` writes indexed triangles and embeds RGB PNGs into the visual GLBs.
The unlit materials use baked colour ramps, a painted visor and a rigid contact
shadow. The road and walls reuse the collision vertices, with a small depth
offset for painted markings. The HUD draws the live route from the frames.
