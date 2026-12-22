# Suncoast Circuit

Generate and drive an original [Content v1](../../docs/content-v1/README.md)
collection. All geometry, lettering and texture pixels come from these scripts.
This time trial for one or two drivers runs without a client pack, a `Data` directory or a
player profile.

## Build and drive

Use Python 3.9+ (standard library), Rust 1.95+ and the
[platform build prerequisites](../../tutorial/getting-started.md#build-from-source).
Content v1 supports Unix desktops. Use Metal on macOS or Vulkan with X11 or
XWayland on Linux. Run from the repository root with Cargo's default target
directory. Choose fresh paths for both the loose and packed directories.

```sh
cargo build --locked --bin openkart --bin openkart-content-tools
python3 tools/content-demo/generate.py target/suncoast
target/debug/openkart content validate target/suncoast
target/debug/openkart-content-tools pack target/suncoast --output target/suncoast-release
target/debug/openkart-content-tools verify target/suncoast-release
target/debug/openkart check --content target/suncoast-release
target/debug/openkart run --content target/suncoast-release --windowed --width 960 --height 540
```

Repeat only the last command to play again. Point `--content` at the directory
containing `manifest.okrm` and `packlets/`. Keep the entire directory together.
To drive the loose collection instead, use `--content target/suncoast`.
For an optimized build, add `--release` to the Cargo command and replace
`target/debug/` with `target/release/` for both executables.

Press **Up** to accelerate, **Left / Right** to steer, **Down** to brake and
**R** to reset on the course. Tap **Shift** while turning to drift. Use
**Ctrl** to spend a charged boost. Follow the arrows through the first left bend
and cross the line again to finish one lap. Use **Enter** to retry or **Esc**
to leave the results screen. Add `--laps 3` to the run command for a longer race.

For a second driver, add `--local-player` to the desktop run command.
Regenerate older collections to include the second starting slot. Both
drivers race Pebble with Mochi. P1's camera follows the kart on the left
and P2's camera follows the kart on the right. Use the
numeric keypad for P2. Press **8** to accelerate, **5** to brake, **4 / 6**
to steer, **7** to drift, **9** to boost and **0** to reset. **Esc** pauses
while P1 is driving. If P1 finishes first, **Esc** immediately ends the
race for both drivers. Let P2 finish to see the ranks and retry.

For a first-frame comparison, add `--screenshot` with a different new PNG path
to each desktop run. This saves one image and exits. The headless CLI holds
the throttle and provides no steering. A full automated lap requires steering
inputs through the race host API. This demo has no music or engine audio.

## Handling

Pebble uses [standard/2](../../docs/content-v1/assets.md#driving-profile)
with a 10° steering limit, 2250 N of forward force and 0.7 drag. To update
an older demo, rebuild the binaries and regenerate into fresh directories.
Existing packages retain their original settings and dependency pins.
Earlier builds that only understand `standard/1` reject the new demo.
Releasing the countersteer key restores the direction still held. When
the small boost is ready after a drift, release and press **Up** again.

Run `cargo test --locked -p openkart-race-host --lib content_suncoast`
to check handling without a client. The test holds the throttle before
the countdown ends, then steers left for 400 ms on the start straight.
Tapping drift for the first 96 ms turns the kart about 33°, up from
about 29° with steering alone. Both measurements end before wall contact.

## Package layout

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
