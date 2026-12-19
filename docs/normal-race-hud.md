# Ordinary solo HUD and finish frame

The ordinary solo race uses `normal_race_frame_json` for phase and frame
composition and `RaceHud::plan_solo_presented` for the complete bound HUD.
Desktop applies the latter's node patches in one retained-tree update. The
plan selects the admitted vehicle dashboard or the generic speedometer and
outputs any authored Play1S commands. It also owns the solo rank, countdown,
slots, layout offsets and finish transitions.

## Web frame request

Continue passing the accepted effective race time and the active render
target height to the existing `normal_race_frame_json` call. The node IDs in
the tables belong to **one** caller-owned table. Omit an ID for an absent
template node. Apply the returned `hudPatch.nodes[*].attrsPatch` before
painting the NativeUI tree. Keep the base screen admission distinct from
the previous frame's patched visibility when setting `hudScreenVisible`.

| Request field | Authored node or value in Web `b74cc1cb` |
| --- | --- |
| `hudNodes.screen` | `ScreenUI`. |
| `hudNodes.pause`, `hudNodes.cancel` | The normalized `pause` container and its `cancelButton`, used in `syncPauseMenu`. Rebuild platform hit controls as needed after patching. |
| `hudNodes.countdown` | The authored `start@zz` ControlWindow from `loadMonocoqueActionWindows` when present. The plan supplies visibility and `nativeControlStartMs`. A scene-backed classic start uses the shared countdown sample and its authored duration. |
| `finishNodes.banner` | The authored `finish@zz` ControlWindow from that action-window bank. Its visibility is bound to the finish stage and its start comes from the lifecycle. For a classic scene-backed banner, use `hudLayers: classicFinish` and `FinishFrame::classic_action_start` with the authored duration. |
| `finishNodes.panel`, `finishNodes.times` | Existing `resultPanel` and optional distinct `resultTimes`, as in `bindRaceFinishNodes`. |
| `finishNodes.record` | Visible `newRecord` node, either the bound modern action window or the classic result node. Its start is `recordAtMs` from the existing eligibility-aware finish plan. |
| `finishNodes.time`, `finishNodes.best` | Three digit IDs per time, in min/sec/fraction order. Web uses `timeinfo` / `bestinfo` and `min, sec, mil` in modern, and `ResultTime*` / `ResultBest*` in classic. |
| `liveTiming.nodes` | Optional `lap`, `totalLap`, `time`, `best`. Bind `myLap` and `totalLap` and the `timeinfo` / `bestinfo` digits in modern. In classic bind `MyPos`, `TotalNum` and the `Time*` / `Best*` digits. For the authored single-node counter use `lap: myLap, lapPair: true`. |
| `liveTiming` observations | `{nodes, lap, totalLaps, bestLapMs}` from the accepted ordinary race observation and track. Elapsed time and finished state come from Rust. Use only on the live path. A rewind preview supplies `soloHud.observation`. |
| `classicTiming` | The existing format switch used for result digits also formats live digits when `liveTiming` is requested. |

Use the patch as the writer for bound nodes. In particular the current
`actions.request('start'/'finish'/'newRecord')`, the pause node writes and
`modern.time` / classic `showTime` are alternate writers for these roles.
Retain the underlying resource and platform audio/input adapters. Hosts can
continue creating trees without the optional node groups.

## Frame and draw passes

- To use shared finish bars, declare `capabilities.finishBars` when the
  consumer has a bar encoder. Consume `{pass: 'finishBars', height}` before
  `nativeUi`. Height is one bar in target pixels. It rises during the first
  375 ms of the effective finish clock and stays through results. Use the
  existing two-bar encoder and remove the extra draw from `encodeNativeUi`
  for frames that opted in. `warpBars` retains its separate gate.
- `hudLayers` orders the pre-tree layers `classicFinish`, `classicStart`,
  `minimap`, `boost` and `portrait` when admitted by the frame. Resolve
  available content handles for the returned roles and skip absent optional
  bindings. Existing `passes[].actions` still serves other action windows.
- At the `nativeUi` pass, use the compiled tree's barrier count.
  `openkart_race_hud::commands::retained_layers` gives the ordered `ui`
  segments and intervening `panel` seams. If the count is available before
  requesting the frame, optional `hudBarriers` returns the same order as
  `retainedHudLayers`. Each entry carries `segment`. A native panel's
  authored clear-depth options feed `panel_passes`. NativeUI still resolves
  each node, geometry and clipping against the actual tree version.
- The frame endpoint can also own a bound dashboard and its Play1S signals
  through the `soloHud` request described below.

Keep presentation acknowledgement after successful device submission.
Resource visits, handle lifetimes, tree compilation, clipping, backing
size/DPI and the conversion to device commands remain platform operations.

## Bind a retained HUD for the life of the race

The `normal_race_frame_json` export also accepts `soloHud`. The same
six-argument browser method forwards the request. The existing renderer
lifecycle owns the binding and derives sampling from its accepted
generation and simulation revision.

| Field | Binding |
| --- | --- |
| `soloHud.tree` | The live retained-tree handle from `uiTreeCreate`. Use the native IDs from the same `BevyUiTree` instance for every node in the request. |
| `soloHud.bind.pack` | `lap`, `totalLap`, `time`, `best`, `speedText`, `speedHand`, `mqGauge`, `classicRank` as applicable. Time digit arrays are min/sec/fraction. Set `bind.combinedLap` for one classic lap counter. Supply `hudNodes`, `finishNodes` and `classicTiming` with the binding. |
| `soloHud.bind.overlay` | Optional `slotFrames`, `slotIcons` (per slot: `item6`, `item14`, `itemDisabled6`, `itemDisabled14`), `rankNumber`, `rankSuffix`; use only for nodes that this planner will own. `hudNodes.countdown` binds countdown. For retained native slot widgets keep their current platform binding. `bind.slotDefinitions` can supply already-decoded `current` / `reserve` rows with `rect`, `uvPixels`, `adjust`. |
| `soloHud.bind.groups` | Optional authored adaptive groups `{node, rect:{x,y,width,height}, anchor?}`. Anchors are `left`, `center`, `minimap`, or omitted for position-based anchoring. |
| `soloHud.bind.dashboard` | Optional `{template,source:{nodes},geometry}`. Use the selected canonical template path, the retained source rows with `hudSourceTemplate` set to that path, and the flat 17-word `uiTreeGeometry` rows for bars and markers. Include authored child rows used by the dashboard and use their actual retained IDs. |
| `soloHud.bind.independentBoost` | Where the independently loaded gauge paints. Use `scene` for classic or HT scene gauges and `retained` for the separate original BML gauge. Use `none` when no independent gauge is loaded. Omission preserves the scene default. A bound dashboard that owns the gauge takes precedence. |
| `soloHud.metrics` | `physicalSize: [width,height]` in backing pixels, `logicalSize: [width,height]`, `scaleFactor` and `adaptive` for the HUD surface. Use the HUD surface dimensions even when the world target differs. |
| `soloHud.observation` | `lap`, `totalLaps`, `bestLapMs`, `speedKmh`, `gaugeRatio`, `gaugeFull`, `slotCount`, `slots`, `slotDisabled`, `slotReordered`, `slotWindowStartMs`. Pad the two slot arrays to three entries with the existing empty value `-1` and `false`. Supply `dashboard` for a bound dashboard. |
| `soloHud.observation.dashboard` | The shared `tachometer::Input` packet. Reuse `dashboardInput` from `tachometer-presentation.ts` as the starting field mapping. `displaySpeed` and `autoChargeLowSpeed` come from `hud.tachometer.speed`. Bike adds `animationState` and `normalBooster: [atMs,durationMs]` if present. Preserve the source timing, gauge, charger, collision, and Exceed fields from the observed sample. |
| `soloHud.refresh` | Set when the same retained tree needs a fresh copy of the planned attributes, for example after replaying the JS source. This preserves the panel clocks and one-shot revision. |

The first request supplies `bind`; subsequent requests send only the tree,
metrics and observation, plus optional refresh. Rebind with `bind` on a new
tree or after replacing the authored rows in the same tree. Publish the
replacement rows before rebinding. The renderer checks node membership in
the live native tree, rejects stale and cross-race bindings, and releases
the owner with the tree, race, or simulation session.

Apply the returned `hudPatch` through the retained tree's source bridge
before preparing NativeUI. A patch row can contain `attrsPatch`,
`metaPatch.horizontal`, or both. Use the source's `horizontalOffset` for
the latter if applying patches via the live JS node registry, so a later
tree sync preserves the Rust values. The bound plan supplies pause, finish,
live timing and instruments together. Omit legacy `liveTiming` when
requesting `soloHud`.

The response's `soloHud.panelPlays` carries `{node,name,durationMs,sourceTickMs}`
per accepted simulation sample. Route each `node` to its already loaded
Play1S owner. For the existing native panel ABI, first apply `resetPanels`
to the retained panel owners when set, play with command 1 and arguments
`panelTimeMs, durationMs, sourceTickMs`, then advance with command 0 at
`panelTimeMs`. A paused sample holds that clock and emits no plays. Retry
has a new generation and returns `resetPanels`; repeated frames and
refreshes do not re-emit plays. Consume the signals while applying the
frame's patches, before device submission. `soloHud.boost` contains
`dashboardOwned`, `ratio`, and the `full` edge, and
`soloHud.minimapRect` is the projected top-down rectangle when bound.

Both `passes` and `hudLayers` are available in the same response. For
retained layers use `hudBarriers` with the compiled tree's barrier count.
When that count first becomes available after this frame's patch and tree
preparation, a read of the existing frame endpoint with `hudBarriers`
alone returns the order without sampling the bound HUD again. Use the
native barrier pairs to resolve the node at each returned panel seam.
The bound frame includes the pre-tree boost layer only when the
independent gauge paints a scene.

### Dashboard panels and independent boost in Web `78a1f733`

- Use `soloHud.paintPlayPanels` in `generation-tachometer.ts::applySolo`
  for both forwarding panel events and retaining the Play1S window
  commands. With the flag false, consume the selected speed digits,
  graduations, and other panels, leaving Play1S out. A live paused frame
  keeps the panel drawable at the held `panelTimeMs`. Use the same
  flag for Nine's `applySolo` and the painting gate in `render`.
  Continue looking up the existing panel instances and drawing on the
  authored barrier. The barrier can remain empty while inspecting history.
- Keep `xgenNearestGraduations`. It already consumes
  `hud_dashboard_sampling`, backed by the same Rust dashboard paint
  metadata used on desktop. The projection, UV and framebuffer crops,
  sampler application, depth and handle lookup consume that plan.
- Set `bind.independentBoost` from the gauge loaded in
  `race-hud.ts`. The Classic and HT adapters paint a scene, and
  `loadOriginalBoostGauge` installs a separate NativeUI subtree. Flat
  and X dashboard gauges are detected from the bound template by Rust.
  Resolve the pre-tree boost draw through `hudLayers` alone.
- For the bound HUD, consume `soloHud.boost.update` once. `liveScene`
  uses the current Classic or HT owner and its existing native
  observation operation (command 4). `historicalScene` uses the
  preview owner and selected `boost.ratio` (classic command 0 or
  the HT frame API), with no full edge. `liveRetained` uses the
  original BML gauge update with the accepted observation.
  `historicalRetained` uses that gauge's preview controller with
  the selected `boost.ratio`. Use the frame's effective
  `hud.timing.timeMs` for all four. A null update means no
  independent gauge receives a write. Keep the existing resource
  handles and their release paths.
- For a live update, honor `resetPanels` for the independent gauge
  before forwarding the one-shot `boost.full`, then prepare the
  gauge. Fold the bound `applySolo` reset/full and `updateView`
  boost writes into one consumer of the returned update. Remove the
  bound path's fallback to `plan.liveBoost`. The unbound adapter
  still uses that bit. The Classic boost runtime can also remove
  its second widget reset when a scene exists, since scene
  command 3 already resets the same widget.
- Keep `planHud` and `mapPass` where the existing slot and minimap
  adapters use them. These are translations of `RaceHudDocument`'s
  Rust decisions. Slot source admission, blink, and the slot/minimap
  reset edge still consume them on this path.

### Web migration points at `fd2609c6`

- In `bevy-race-world.ts::planNormalFrame`, forward `soloHud`, and move
  existing finish/pause/countdown bindings to the bind request. In
  `race-stage.ts`, replace `finishBinding.apply` and ordinary-path
  `syncPauseMenu` / start and finish window writes with the one bound
  patch adapter. Preserve controls rebuilding after visibility changes and
  race audio/effect callbacks.
- In `bevy-ui-tree.ts`, take IDs from `record/id` and resolve applied rows
  with the active map. Feed `metaPatch.horizontal` into the same source
  field as existing offsets. In `paint`, drive the ordinary-path segment
  loop from `retainedHudLayers` and keep the existing version/barrier
  lookup, external draw function, target submission and resource lifetime.
- In ordinary live `race-hud.ts::updateView` and `race-tachometer.ts`,
  retire the dashboard-owned `tachometer.updateView`, raw `set` or
  `nativeHudFrame` interval, and TS/old-WASM play signals for the bound
  template. Keep resource loading, panel instance lookup and rendering.
  Ordinary live `modern.time` / classic `set` + `showTime` are replaced
  when their IDs are bound. Remove slot and boost writers only for the
  retained nodes whose ownership is transferred.
- In `race-hud.ts::render` and `race-stage.ts::encodeNativeUi`, consume
  the shared HUD layer order and the existing finish bar pass. Keep the
  Web pause controls, device submissions and acknowledgement callbacks as
  platform adapters. Retain the specific presenters for special modes
  and multiplayer.

## Ordinary rewind preview

Add optional `historical: {timeMs, animationTimeMs}` to the existing
request and response types. In `bevy-race-world.ts::planNormalFrame`,
destructure it alongside `soloHud` and forward it at the top level.
The renderer accepts selected driving history while the ordinary solo
lifecycle is paused from driving. Both clocks are milliseconds in the
effective race clock domain in the range 0 through 4294967295.

| Field or response | Mapping from Web `5ed44223` |
| --- | --- |
| `historical.timeMs` | `rewindFrame.timeMs`, including any fractional part during scrub. |
| `historical.animationTimeMs` | `rewind.motion.animationTime(rewindFrame.timeMs)`. This can increase while dragging backward and return to the selected timestamp on landing. |
| `soloHud.observation` | Read `lap` and `bestLapMs` from `rewindFrame` and `totalLaps` from the track. Use `rewindFrame.nativeHud` for `speedKmh`, `gauges.mainRatio`, `slots`, `disabled` and `slotWindowStartMs`. Send `gaugeFull: false` and `slotReordered: false`. Use the same slot padding and tree IDs as for live. |
| `soloHud.observation.dashboard` | Reuse the live decoder with the selected `nativeHud.tachometer` and gauges. Use the selected timestamp for the synthetic frame, source and wall-clock inputs where the existing live mapping uses the current frame time. Preserve recorded source clocks and observations such as the rider animation state and booster parameters. Rust samples the dashboard at the selected frame time and discards the drain edge. Supply the selected observation for a bound dashboard. |
| `stage`, `hud.timing` | `stage: "driving"` and `phase: 2` describe the selected frame. `paused: true` describes the resident clock. Use `timeMs` for NativeUI and action windows and `elapsedMs` for elapsed time. The shared countdown anchor still serves the authored GO tail. The pause window is hidden. |
| `hudPatch`, `passes`, `hudLayers` | Apply and consume through the ordinary adapter. If retained barriers become available after applying the patch, pass `historical` with the later `hudBarriers` read and omit `soloHud` on that read. It only returns the frame and layer plan. |
| `soloHud.panelTimeMs`, `soloHud.resetPanels`, `soloHud.paintPlayPanels` | The historical signal uses the visual clock in whole milliseconds. Its reset applies only to preview presentation on entry, backward selection, or playback-clock rebase. `paintPlayPanels` is false and preview emits no Play1S starts. Keep live Play1S handles held and consume the remaining retained segments in order. |
| `soloHud.boost` | The selected gauge ratio and the existing dashboard-ownership bit. `full` is false throughout preview. The selected route uses its preview presentation without advancing the live gauge pulse. |

Send the usual `soloHud` request for every presented historical sample
using the same retained tree. Supply `bind` only for first use or a
genuine tree/template rebind. Omit `historical` with the first live
observation after exit. Rust republishes the current live HUD attributes
and suppresses one-shot signals on that return frame. Cancel holds the
previous live panel clock and continues existing handles. Confirm uses
the generation accepted by the existing restore observation control and
sends the usual live panel reset. World and checkpoint interpolation,
restore and lease release remain at the browser adapter. Destroying the
tree or the race releases both HUD caches.

At `race-stage.ts::planFrame`, extend the existing bound path to cover
preview. Retire the rewind-only `binding.invalidate()` /
`binding.presentationRequest()` branch and the historical
`modern.time` / classic `showTime` fallback for those bound nodes.
In `race-hud.ts::updateView`, the shared signal already bypasses
`tachometer.updateView`; also skip live tachometer resets in
`plan.reset` and `resetRacePresentation` when the ordinary binding
owns it. During preview route the historical panel signals separately
from the existing live `hud.applySolo` call. Use the returned
`historical.animationTimeMs` for portrait playback. Keep audio frozen
and gate consumption of live slot and gauge edges on the live path
before touching the renderer or audio queues. Existing minimap, slot
draw adapters, and the rewind overview keep their own platform handles.

## Local Time Attack ghost rank

For a solo race with recorded opponents, add `soloHud.bind.rankBoard`
as `{gap, rows}`. Supply the stable roster in slot order with the
local driver first. Each row has `{id, row, height, rank?, name?, nameText?, marker?}`.
Use native retained node IDs for `row`, `rank`, `name` and `marker`.
`height` is the authored row height and `gap` is the existing board gap.
Use `pack.classicRank` for the classic local badge and
`overlay.rankNumber` / `overlay.rankSuffix` for the modern local badge.
Bind each modern `rankStr` as `row.rank`. An optional classic
`row.name` receives the finish color. Supply `nameText` when there is
already a roster name and the row's text was not set on creation.

For a bound board, include `soloHud.observation.ghostRank` on each
presented frame. It contains `{timeMs, participants:[{id, distance, finished}]}`
in the same roster order. `timeMs` is the effective sample clock, including
any fraction, and must match the HUD frame. Use total route `distance`
and derive `finished` from the route lap and track laps. The live
local row reads the accepted frame route. For history, `race_practice_capture`
and `race_practice_presentation` include `route` in the captured
presentation. Carry this route through `RewindMotion`; interpolate
the captured total distance at the selected instant and use the selected
discrete capture's lap. Sample each ghost at that same selected instant
through the existing playback and GO clock conversion. Use separate
`GhostRouteProgress` handles and route keys during preview, and dispose
those handles when browsing ends. Keep the live playback route owner held.

Rust returns `soloHud.localRank` and the native patch for badge, rows,
name color, and markers. Row moves use
`hudPatch.nodes[*].metaPatch.motion.offset: [x,y]`. Apply them through
the existing native motion adapter and keep the source registry in sync
so a later tree sync preserves the patch. Keep one-time bitmap upload and
the authored texture assignment on the host. A classic rank marker can
use the existing static image binding for the tinted texture in place of
the legacy paint callback. Do not bind a board for no-ghost or multiplayer
paths. Ranks change at sample time. Seats change on the board's 500 ms
layout clock. Preview has its own seat clock and rebases at a landing.
Cancel republishes the held live seats and keeps their existing layout
deadline. Confirm handles the restored observation as a new generation.

`soloHud.bind.rewindOverview` binds the existing overview node. The
bound plan shows it during historical presentation and hides it on
return. Apply the patch before preparing the retained tree.

On the bound ordinary path, after NativeUI resolves its raster requests,
pass `hudBarriers: {version, wallTimeMs}` to the read of
`normal_race_frame_json` that supplies `retainedHudLayers`. Use the
compiled `uiTreeFrame` paint version (`state[1]`) and the current RAF
timestamp (`now`). Forward the same `historical` as the main request
and omit `soloHud` and `touchHud` on this read. Rust fetches the paint
barriers from the race-bound tree. A visible overview adds
`rewindOverview: {worldTimeMs, panelTimeMs}` to its existing
`{layer: "panel", segment}` entry. Keep every entry in order.
The selected clock (including fractions) samples the world and trail.
The mirror artwork uses the whole-millisecond render clock. The
rewind animation clock still serves the other historical HUD owners.

In Web `2cb513b4`, pass `state[1]` from `BevyUiTree.paint` through
the `RetainedHudOrder` callback. Preserve the prepended `rewindView`
as a NativeUI paint owner so it occupies its authored seam. Route
the annotated panel to the existing overview encoder, with the two
returned clocks and the selected pose. In the bound branch, remove
the `visible` attribute read and per-frame `overviewFrame` scheduling
from `encodeNativeUi`; the tagged panel alone schedules the draw.
Replace the count-keyed `retainedOrders` cache on this path with the
read for the compiled frame. Same-sized trees can have different
owners and every overview draw carries its own clocks. The browser
keeps panel geometry, the camera, clipping, textures, trail handles
and the hide-edge reset. Leave the unbound path and count-only
`hudBarriers` read available for its existing consumers.

In `race-stage.ts`, build the ghost observations before the bound frame
request and consume `localRank` instead of the ordinary solo
`ghostRankRows` branch. In `race-hud.ts`, bypass `rank.update` when
the shared frame has `localRank`. This lets the classic and modern
board loaders concentrate on constructing retained nodes and registering
textures. Remove the imperative rewind overview visibility write for a
bound overview. Keep the existing scene dispose/reset edge when that
node becomes hidden.

## Ordinary solo touch HUD

Send `touchHud: {}` in the existing **main** `normal_race_frame_json`
request when ordinary solo touch controls are enabled. Forward it at the
top level through `BevyRaceWorld.planNormalFrame`. Omit it from the
barriers-only query and from item, multiplayer, story, and replay paths.
The same frame already returns
`hud.timing.countdown.{visible,elapsedSeconds}`. Use those values for
`countdownVisible` and `countdownElapsedSeconds`. The authored GO tail
continues to use `controlStartMs`.

The optional response `touchHud` contains `nitroSlots: [boolean, boolean,
boolean]`, `nitroUsable: boolean`, and `minimapRect`. Pass the first two
directly to the touch controls. The array follows the latest committed
slot order, with an empty, unavailable, or disabled slot represented by
`false`. `nitroUsable` is the current driving gate, independent of the
slot contents. At pause and during rewind it is false. The bound HUD
already sends `soloHud.observation.{slots,slotDisabled,slotCount}`. The
touch plan reuses those fields from the same live or selected historical
observation. An unbound guest frame reads the resident slots. An unbound
historical frame has no captured slots to display.

At Web `705c2d8b` the shared-ordinary path calls `touch.update(touchState())`
before input drain and again after `session.update`, both before the
current `normalFrame` exists. Move that ordinary presentation call to
immediately after the main plan returns, before composition. Draw the
ordinary touch HUD from that return, including `racing` from
`touchHud.nitroUsable`. Keep input drain and native auto-boost assist
before simulation. They consume the contacts that were accepted under
the last presentation. Keep the existing cancellation edges for pause,
activity, settings, retry, release, and rewind. Withhold ordinary touch
input on entry or during transition until the active frame is published,
using the existing handoff and rewind gates. The DOM menu and activity
still participate in touch availability. Keep the existing accepted
physics observation for small-boost and secondary controls.

The optional `touchHud.minimap` takes the following measurements.

| Field | Web source |
| --- | --- |
| `toolbarSize: [width, height]` | `toolbar.clientWidth / clientHeight`, using the existing inner window fallbacks |
| `pad: [left, top, width, height]` | `padBounds()`, using the toolbar's CSS bounding rect |
| `canvas: [left, top, width, height]` | CSS bounding rect of `renderer.domElement` |
| `viewport: [width, height]` | `getRaceViewport(renderer)`, or the active logical HUD size when absent |
| `hudOrigin: [x, y]` | That viewport's `hudX / hudY`, or `[0, 0]` |
| `profile?: [xPercent, yPercent, scale]` | Raw minimap position and scale from the selected stored touch profile, using indices `[0, 1, 4]` |

Rust supplies the default dimensions shared by both touch modes, fits the
profile inside the canvas and pad intersection, then places it in logical
HUD units. `minimapRect` is `[left, top, width, height]` in the existing
top-down override coordinates, or `null` when the frame has no minimap
layer, measurements are unavailable, or the pad and canvas do not overlap.
Use the returned rectangle for the current `setMinimapOverride` callback
and clear the override when the rectangle disappears or the race releases.
Keep the renderer's existing viewport conversion and clipping. Omit the
geometry when the user hides the map. The authored minimap and its native
node, markers and draw layers keep their existing behavior.

For this ordinary path the Web adapter can drop the previous-frame
countdown branch and the slot-ID and disable checks in `touchState`, as
well as `prepareTouchMinimapOverride`'s placement callback and associated
rectangle cache. It can still cache CSS measurements on resize and read
toolbar preferences from the touch controller. The editor and special
race paths still use their existing TypeScript preview and input adapters.
