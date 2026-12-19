# Ordinary solo race entry and display recovery

Use the existing `BrowserNormalRaceDisplay` export and
`NormalRaceDisplay::event_json`. Keep one owner from before the ordinary
race's resource load through exit. The desktop window is the platform
adapter for this contract. Device, surface, presentation handles,
resources, async tasks, audio, route activation and DOM stay with the host.

## Entry and ownership

Construct with `previous_frame=true` when the host can keep a mounted
previous presentation or a usable snapshot. Read `plan()`, then send
`{"event":"beginEntry","previousOwnsSimulation":true}` if that predecessor
has an exclusive simulation. Send the event with `false` otherwise. The
one-time `releasePreviousSimulation` edge tells the host to free the old
simulation before starting the load. Continue presenting the predecessor
while the plan says `retainPrevious`. A previous presentation can be
retained even when it has no simulation.

- `loadResources(attempt)` admits one load for that attempt. Echo
  `resourcesReady(attempt)` once the candidate can draw, or
  `resourceFailed(attempt,retryable)` for the original task, even if the
  current action temporarily changed to `wait` or `restoreDevice`.
  A stale attempt cannot open or close the current candidate.
- Apply `releaseCandidate` to the resources for the failed or exited
  attempt once. Resource failure with the retry prompt preserves the
  previous presentation. Route the user's retry choice to
  `promptInput {intent:"accept"}` and start the new attempt from its
  returned plan. Route the leave choice to `promptInput {intent:"dismiss"}`.
- `draw(advanceClock:false)` submits the candidate's current observation
  without advancing its clock. Send `framePresented` only after the device
  accepts the candidate. Warm-up draws and successful mount are separate
  platform milestones. `releasePrevious` is emitted at first actual
  acceptance, after which the plan uses `retainRace`.
- If the host loses the retained content, send
  `backdropUnavailable(backdrop)` with the affected `retainPrevious` or
  `retainRace`. When the old presentation becomes unusable,
  `releasePrevious` tells the host to dispose that retained owner once.
- Render the returned `noticeText` in the existing notice surface and
  use `prompt` for controls. `retryOrLeave` offers retry and exit,
  `dismiss` offers exit on either prompt intent, and `null` has no prompt
  controls. Use `promptText` for the prompt's keyboard hint. Managed
  terminal failures wait with the notice until dismissal. Then
  execute `returnToPrevious` or `exit`. When returning to a previously
  retained presentation, `restartPreviousSimulation:true` tells the
  host to re-enter the prior route so it can recover its simulation.
- A caller using the previous protocol can keep its immediate terminal
  action by omitting `beginEntry`.

## Surface and frame reports

| Event | Host report |
| --- | --- |
| `focusChanged {focused}` | Window focus only. |
| `visibilityChanged {visible}` | Page visibility or the desktop window's occlusion state. |
| `surfaceAvailable {available}` | Effective target availability changed, such as zero viewport, visibility, or reappearance. An unavailable target does not acquire a new load or draw. Existing asynchronous resource attempts may still report their result. |
| `surfaceRetry` | A submitted frame should be retried after a transient target failure. Keep the same accepted observation and rebase the platform wall-clock sampling point. |
| `deviceLost` | Current device became unavailable. Dispatch replacement once on `restoreDevice`. Keep the current observation and retain whatever presentation is usable. |
| `deviceRestored`, `deviceFailed` | Report the result of the current replacement, after the native renderer has finished recreation. The host owns cancellation of obsolete replacement promises. |
| `framePresented`, `frameFailed` | Accepted surface submission or terminal frame error. Echo the dispatch plan's `frameEpoch` in asynchronous replies, including for `surfaceRetry`, so late callbacks from before a surface, device or restart change are ignored. Resource attempts and replacement tasks use their own identities. |
| `raceRestarted` | The existing in-race retry command successfully returned to countdown. Submit that observation as a held frame and start the new clock after it is accepted. |
| `finishPresented` | After actual presentation report `stage`, `resultsVisible`, `lifecycleComplete`, `cueComplete`, `settlementComplete` and the dispatch `frameEpoch`. |
| `dismissResults` | User wishes to dismiss results. Pass `cueComplete` and `settlementComplete`; Rust can exit after results reached the surface and both are ready. |
| `exit` | User cancels a load, dismisses a terminal failure, or leaves the race. Follow the returned edges and action. |

Callbacks use camelCase event names, for example
`{"event":"framePresented","frameEpoch":3}`. The initial
`beginEntry` is for route entry, never for a pause-menu retry. Observe
`frameEpoch` from the plan that dispatched the work, before updating the
locally cached plan. Existing synchronous hosts may omit the epoch.

## Activity, pause and prompt input

Forward raw focus and visibility independently, including their initial
values. `inputActive` is true only when the two are active. An active
ordinary stage emits one `suspendInput` edge when input becomes inactive.
On that edge clear host-held input and call
`normal_race_pause_command_json(session,race,"suspend")`. A driving race
returns `pause`; a paused race returns null so its frozen observation is
preserved; other ordinary stages can return `cancelInput`. Apply only the
returned action. Regaining focus or visibility emits no resume command.

Forward hardware loss through the device events and suspend presentation
under the returned action. A loss, a resize without a drawable, and a
device replacement do not send an activity pause intent. Once a replacement
frame is accepted, continue the existing lifecycle at its held time.

In Web `src/race-stage.ts`, replace the ordinary branch of `suspend()`
with the shared edge and intent. At `src/input/browser-activity.ts` and
`ordinary-race-transition.ts::watchSurface`, keep the browser event
adapters and send both raw activity events and surface availability.
Keep Escape's host interception for touch controls, rewind and results
before asking for the ordinary `toggle` intent. Desktop Escape keeps
its existing `escape` intent. For a visible managed prompt, translate
Enter to `accept` and Escape or the leave control to `dismiss`.
`promptInput` checks both the current prompt and `inputActive`.
Existing `retryResources` and `exit` events remain available.

## Web adoption from cf827b03

- In `src/main.ts::show` and `race()`, ordinary solo routes can supply the
  owner before `open()` and pass it into `raceStage`. Use the existing
  mount, ownership assignment, rollback and disposal operations. Replace
  the generic retry loop and `StageTransition`'s early simulation
  release, early prior-presentation disposal and abort decision for
  this path with the shared actions/edges. Keep stage generation,
  platform asset errors and recoverability classification, routing,
  music, and resource disposal functions.
- In `web-host/src/rendering/normal-race-display.ts`, allow an actual
  previous presentation in the constructor and consume the whole update.
  The existing helper returns only `releaseCandidate`. Forward notice,
  backdrop, release of the previous simulation and presentation, and the
  restore/return/exit actions to the platform adapter.
- In `src/race-stage.ts`, remove the extra ordinary owner allocated
  inside the loader, route `restart()` to `raceRestarted`, and use
  `advanceClock` plus a rebased wall sample for the held frame. The
  ordinary path can remove the outage subtraction and manual
  `single.origin` / `frameClockWall` compensation from
  `graphicsRestored` when the plan drives those samples. Keep the
  platform loss/restored subscriptions and actual device rebuild.
- Use `stageGraphicsCommit` for the acceptance edge and its captured
  epoch. Add the missing surface, frame, replacement-failure, results
  dismissal and exit reports. The existing global error and resource
  surfaces remain the consumers of text and user intent; remove the
  ordinary path's duplicate retry/return decisions once bound.
  Special stages and nonordinary paths can keep the existing transition.
## Ordinary race camera adapters

Web `83ca2e1d` can omit the `axisGate` callback in `race-stage.ts`
for ordinary native solo races. Pass `false` in the existing
`bindRaceEnvironment` slot, and use the default zero in
`BevyWorldEffects` for the ordinary Drift path. The native camera
preparation reads the lifecycle and the kart's admitted lens profile
for all four ordinary bands. The other environment paths still use
their previous inputs. Paused frames still skip camera FX advancement.

For the ordinary `remainingCamera` path in `race-stage.ts`, keep
the accepted ten-number `RaceSnapshotView` observation and pass
`nativeRaceCameraPacket(view)` with `[display.width, display.height]`
to `race_camera_binding::race_camera_projection`. A thin browser
export can forward these two arrays. Rust returns the 16 column-major
projection entries from the same 4:3 source lens and viewport fit used
in historical sampling. Keep the browser pose and 4:3 lens metadata
for its overlay adapters. Assign the returned projection and rebuild
its inverse after applying the pose. Remove the additional
`display.fitCamera` from this ordinary overlay path. The native
world preparation and the compatibility consumers outside ordinary
solo keep their existing entry points. This projection read does
not resample a camera, step a frame, or modify the archived packet.

For ordinary Drift, replace the `ReadyCamera` descriptor construction
in `loadDriftRaceWorld` and the `configureNativeReadyCamera` call in
`BevyRaceWorld` with `map_authored_ready_camera(view, ready, far)`.
Continue acquiring the required stock `READY_CAMERA_PATH` through
the existing library and pass its parsed scene asset. Use the existing
resolved Drift course `cameraFar` for `far`, including the pack
loader's 4200 m fallback when the manifest supplies no value. Rust
selects and validates the authored perspective camera, uses the
greater of its far clip and the optional override, and installs the
scene on the race view. Without an override it uses the authored far
clip. No track source, warp node, or warp configuration is needed for
this binding. Missing or invalid required opening resources still
fail entry. Release the temporary parsed asset through the existing
load scope. The installed camera scene is released with the race
view, so the Web adapter need not register it in `ownedScenes`.

## World look and animation time

Use `RaceWorldLook::from_scene` for the authored track's camera far,
clear color, and classic fog. Pass its optional seven-number fog
packet to the existing `map_fog` adapter. Keep the default clear
and no fog for a scene with no authored fog. The plan converts
linear start/end fractions to distances and divides exponential
density by the same far plane. An invalid fog packet leaves fog
unconfigured, while the clear color still comes from the track
settings. A pre-packed Drift PBR packet supplies its own fog.

Resolve `RaceWorldLook::SKYDOME_NAME` next to the admitted track
through the existing resource lookup. For an available sky, use
`RaceWorldLook::skydome_variant` before texture binding.
`RaceWorldLook::SKYDOME_PARENT` describes the authored axis
conversion, 1:100 scale, and camera-centered source. The view still
prepares and submits the geometry. A track without a sky skips the
upload.

Web `71c3ebed` can substitute these decisions in
`bevy-track-world.ts::packBevyTrack` and the classic sky load in
`race-world.ts`. Keep the renderer's already encoded fog when
packing over a base packet. The classic raw scene can use the
prepared sky variant through its existing native source binding.
Other `disableSceneDepthTest` consumers keep their own paths.

`NormalRaceFrame::world_time_ms` samples the accepted race
observation relative to the world animation origin. Desktop supplies a
bounded fixed-step remainder as a device input, or zero during
deterministic capture. The frame plan applies the remainder during
live ready/driving presentation and uses the accepted time during pause,
history, and finish. The simulation accumulator, device retry events,
and draw submission stay in their existing owners. Web already uses
the accepted session time and the separate historical playback clock.
It has no desktop remainder to supply.
