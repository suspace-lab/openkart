# Hosted sessions and viewers

[简体中文](viewers.zh-CN.md) · [Frames](preview.md) · [Session channels](session.md)

## Single PNG

For PNGs, showroom and both replay commands, bind exactly one directory with
`--client DIR` or `--content DIR`. Use qualified IDs for content assets. Content
chase playback requires a single recorded driver and matching competition metadata,
including the track, kart, physics and rules. Chase loads the recorded character.
Rigid meshes use their authored seat and have no animated effects or paint rows.

```sh
openkart api render preview --client "$PACK" --region "$REGION" --kind kart \
  --id "$KART" --size 640x480 --output "$NEW_PNG"
```

Use an exact catalog ID and an absolute new PNG path in an existing directory.
Each dimension is 1–4096 physical pixels. Only `kart` accepts `--kart-item-id ROW`
to verify a row belongs to that model. Karts and characters use a three-quarter
view fitted to the model bounds. For `track`, the renderer projects the scene
from above. Missing usable geometry returns `unsupported`. No race or record
store is opened. The file is committed atomically without replacement.
Read `openkart.render-result/1` for size, view, backend and artifact metadata.

## Hosted mode

```sh
openkart session --host hosted --render-size 960x640 --render-fps 60 \
  --events-v1 "$EVENTS" --control-v1 "$CONTROL" --preview-v1 "$FRAMES" \
  --input-v1 "$INPUT" --config "$CONFIG" --records off
```

The launcher supplies dedicated inherited endpoints and drains them concurrently.
Choose 15–360 fps and a fixed physical size. The game renders the final image
including HUD directly into a shared slot without creating a window. Follow the
[platform import and release rules](preview.md). After each generation change,
import the first frame and release it when GPU reads complete. This confirms
readiness. Continued backpressure or missing confirmation times out after five
seconds. Send a heartbeat every 250 ms starting at control hello. Loss of the
owner or one second without heartbeats clears driving input and ends the session.

Try the [Unix owner](../../examples/session_control.py) on a unified-memory Mac.
This smoke test imports the texture, taps throttle, pauses and exits. It uses
a temporary records directory. For Windows see the [WinUI sketch](../../examples/preview/windows/WinUI.md).

```sh
work=$(mktemp -d)
export OPENKART_GHOST_DIR="$work/records"
clang -DHOSTED -dynamiclib -fobjc-arc -framework AppKit -framework Metal \
  -framework QuartzCore -framework IOSurface examples/preview/metal.m -o "$work/host.dylib"
export METAL_HOST="$work/host.dylib"
python3 examples/session_control.py "$OPENKART" --config "$CONFIG"
python3 examples/session_control.py "$OPENKART" --client "$PACK" --region "$REGION" \
  --showroom --kart "$KART" --character "$CHARACTER"
python3 examples/session_control.py "$OPENKART" --client "$PACK" --replay "$KSV"
```

Add `--check-showroom-alpha` after `--showroom` in the example above to test
the first frame imported by the Metal receiver. Use an opaque kart with space
around it. The check fails on a missing frame, missing transparent black
background or missing opaque pixels. Only this check reads pixels back.
See [showroom compositing](preview.md#showroom-compositing).

For a live Metal benchmark, put `--bench` immediately after the binary path.
The defaults are 2560×1440 physical pixels and 360 fps. Override them with
`--render-size` and `--render-fps`. The example holds throttle and measures
texture imports from 0.5 to 5.5 seconds of race time by default, including receiver jitter.
Use `--sample-seconds 20` for a longer run. `intervalsOver120HzPeriod` counts
import intervals longer than 1/120 second (1.5 frame periods at 180 fps).
Add `--import-times` to include `importTimesNs` in the JSON result. This array
records import times in order, in nanoseconds since the first measured import.
Use it to check whether long intervals recur at regular times.

On macOS 14 or later, rebuild the bridge above and add `--display` to
open a screen-sized Metal benchmark window. Close it to cancel. The owner
imports every texture and copies the first one after each display tick
to a drawable. It releases the others immediately. This keeps a slower
display from blocking the producer on every frame.

For example, use `--bench --display --render-fps 180` on a 60 Hz panel.
`importFps` counts imported textures. `observedPresentFps` and
`maxObservedPresentIntervalMs` use the latest nonzero Metal presentation
timestamp observed by the receiver. A stalled receiver can miss timestamps.
The default benchmark remains windowless.

`estimatedFreshRefreshPct` estimates the share of refreshes with a new frame
at 180 and 300 Hz. It assumes a fixed refresh period, random initial phase and
the latest imported texture at each refresh. Sum the import intervals capped
at one refresh period and divide by the sample duration. The estimate excludes
the desktop compositor and drawable waits. It cannot verify monitor presentation.

```sh
python3 examples/session_control.py "$OPENKART" --bench --client "$PACK" \
  --track "$TRACK" --kart "$KART" --character "$CHARACTER"
```

## Showroom and replay

Keep the hosted options through `--preview-v1`. Replace driving, config and
race flags with one of the following. Both viewers use episode zero, emit
`displayReady`, reject driving input and keep personal records closed.

- `--showroom (--client DIR | --content DIR) --region REGION --kart ID --character ID [--rider-color ROW]`
- `--replay FILE (--client DIR | --content DIR) [--region REGION] [--at-ms N] [--rate R] [--view chase|overview]`

Send viewer operations in the [control envelope](session.md#desktop-control-and-input).
Omit `args` for heartbeat, exit, leave, pause and resume.

| Mode | Operation | Fields inside `args` |
|---|---|---|
| Showroom | `setDisplay` | Full replacement with `kart`, `character`, optional numeric `color`, `uniformId`, `plateId`, `decalId`, `petId`, `flyingPetId`, `balloonId`, `headBandId`, `goggleId`, `handGearLId`, `headPhoneId`, `auraId`, optional selector strings `wrapId`, `tailLightId`, `exhaustId`, and optional boolean `transformPreview` |
| Showroom | `orbit` | Absolute drag coordinates `x`, `y` in 0–1 and `zoom` in 0.5–2 |
| Replay | `pause`, `resume` | None |
| Replay | `seek` | `positionMs` within the recording |
| Replay | `setRate` | `rate` in 0.1–8 |
| Replay | `selectRider` | Zero-based `rider` |

Extended equipment requires `--client`. Part selectors accept numeric strings
or category-qualified IDs such as `"partsCoating12:3"`, `"partsTailLamp:5"`
and `"partsBoosterEffect12:2"`. Set `transformPreview` to `true` for transformation
and boost effects. Missing or conflicting rider decorations may be skipped.
In that case `applied` confirms the scene change only.

Coalesce pointer motions locally and send the final seek on release.
A seek, rider switch or showroom change advances `revision`. Use the reply's
`generation` and `firstSequence` to reject older queued frames. Always return
stale slots. Replay sends `playback` updates with time, duration, pause state,
rate, rider, speed and revision. Playback is silent and runs without race physics.

Both replay commands default to `--view chase`. The 3D camera follows the
selected rider and switches immediately on `selectRider`. The player uses the
local pack to assemble every recorded kart and rider. It derives speed and
steering from successive poses. If a rider or kart is unavailable, use
`--view overview` to see the selected rider's marker on the whole course.

For content chase, the viewer requires one qualified driver and checks the
recorded competition identity, including physics, even for read-only playback.
Use `--view overview` when those checks fail.

For content overview the KSV track key must uniquely match a qualified
course with a readable scene. The viewer checks any recorded competition
track against that key. Older recordings without competition metadata and
multi-driver recordings can show the selected marker without loading a
driver or comparing physics versions. Changes to the course can move the
marker off the road. Overview never establishes a best or admits a challenge.

For animated models, chase playback uses recorded boost and drift flags to trigger the local
kart's effects. It rebuilds the last 1.5 seconds of tire marks and drift
particles on a fixed 25 ms grid. Marks follow the recorded pose because
the trajectory lacks wheel contacts. Brake and impact effects are omitted.
Balloon IDs come from the rider equipment. Optional OpenKart metadata can
also select the first rider's aura, skid texture and exhaust.

For a local window run `openkart replay play FILE --client DIR` or
`openkart session --replay FILE --client DIR`. Drag the bottom timeline,
press Space to pause or resume, Left/Right to seek five seconds, Up/Down to
change speed, Tab to cycle riders and Escape to close.

## Recording

Add `--record FILE` to a live race. The first completed episode attempts a
standalone KSV even with `--records off` or a slower time. Later retries cannot
overwrite it. Read `recording` in the summary or settlement. Values are
`saved`, `unfinished`, `noSamples`, `exists`, `encodeFailed` and `writeFailed`.
PB decisions retain their own `recordSaved`, `ghostSaved` and `reasonCode`.
