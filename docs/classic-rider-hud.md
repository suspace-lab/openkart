# P872 local race portrait

The P872 `rankboard` contains `myrank` at `(0, 0, 63, 50)` and `ranklist`
at `(0, 55, 200, 500)`, relative to the board's `(30, 80)` origin. The local
row uses a `67 × 67` portrait at `ranklist.x + 4, ranklist.y`. The `4` comes
from the P872 CN local-rank base of `24` and portrait inset of `-20`, also
recorded in Web's `tools/race-rank-layout.mjs` at `f3d21db4`.

Desktop builds a live character actor from the race driver's resolved model,
animation and already-painted suit and face textures. `--character` selects
the rider and `--rider-color ID` selects an authored ItemTable palette entry.
The late UI segments cover the portrait so the pause menu dims it along with
the race. Retry resets the portrait animation. Race teardown releases its view.

## Web adoption

The OpenKart renderer exposes `resources::resource_parameter` with the
`classicRaceRiderPortrait` operation. Web's `resource_parameter` wrapper
currently sends every operation through `webkart_resources`. Route this one
operation to `openkart_renderer::resources::resource_parameter(operation, input)`
before that dispatch and keep the existing browser catalog routes. The Web UI
can then call `nativeParameter("classicRaceRiderPortrait", frame)`.

Call it for the P872 local rank row using:

- `rankList` with the resolved absolute `[x, y, width, height]` in authored HUD
  coordinates. In the local single-player row, `x, y` are `30, 135`.
- `logicalSize` with the authored HUD size, normally `[800, 600]`, and
  `physicalSize` with the target backing pixels. Set `adaptive` to match
  the HUD projection. A target that already excludes letterboxing uses its
  own dimensions and own origin.
- `screenVisible` from the HUD presentation and `localRowVisible` from rank
  row admission. Keep both `true` when the visible race HUD sits beneath pause.
- `stamp` with `{generation, timeMs, antialiasing}` from the accepted race
  presentation. Supply the result's `stamp` as `previous` only after preparing
  the view. Rust normalizes the time to the native integer animation sample
  and retains it across a one-millisecond interpolation overlap. Freeze
  effective `timeMs` during pause. Increment `generation` on retry and pass
  no `previous` when creating a view.
- Optional `drivingMotion` with the first 12 existing `BevyActorInput` values.
  In order they are forward speed, raw steer, tire transient, booster state,
  instant acceleration, visual scale mode, motorcycle, landing, collision
  strength, finish motion, collision hit and linked motion. Omit the packet
  if the driving pose is unavailable.

Register the selected rider through the existing same-session `map.hudPortrait()`
path. Retain the character and paint from the selected appearance and use the
plan's `equipmentSlots` (`goggle`, `uniform`) when binding the character loader.
These are the Web reference's rank portrait slots. Desktop currently has no
admission for standalone goggles or uniforms. Pets, flying pets and kart parts
stay outside this portrait.

Skip submission if `visible` is false. When `reset` is true, reset the portrait
map at its effective time before preparing it. When `prepare` is true, call
`map.prepareHud(stamp.timeMs, Float64Array.from(camera), Float64Array.from(motion),
stamp.antialiasing)`. On every visible paint submit the resident portrait at the
physical top-down `rect` with the existing port depth clear and HUD draw; JavaScript
hosts using the GL-style bottom-up interface convert the origin once. Paint it
before the pause overlay. Dispose the portrait map with its race session.
