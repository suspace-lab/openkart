# Shared GPU preview

[简体中文](preview.zh-CN.md) · [Events](session.md) · [Wire header](../examples/preview/openkart_preview.h) · [Metal viewer](../examples/preview/metal.m) · [DX12 viewer](../examples/preview/windows/src/main.rs)

Embed the current desktop race and HUD in a launcher. The renderer repeats its
final presentation pass into a dedicated GPU texture, then signals availability
after GPU completion. This adds a GPU draw without mapping frames to CPU memory
or encoding video. The original game window keeps focus and input responsibility.

## Try the standalone viewer

From an archive containing this interface, set your own config path and isolate
records for testing. On a unified-memory Mac run the following commands.

```sh
./openkart schema --command session --json
export OPENKART_GHOST_DIR="$(mktemp -d)"
./examples/openkart-preview ./openkart --config "$CONFIG" --windowed
```

Windows PowerShell users can try the experimental DX12 path. Native Windows
runtime verification is still pending.

```powershell
.\openkart.exe schema --command session --json
$env:OPENKART_GHOST_DIR = Join-Path $env:TEMP ([guid]::NewGuid().ToString())
.\examples\openkart-preview.exe .\openkart.exe --config $env:CONFIG --windowed
```

The viewer launches a game and displays a second window. You can supply explicit
`--client`, `--region`, `--track`, `--kart` and `--character` selectors instead.
Race configuration and records follow `run`. Closing the viewer leaves the race
running. Use the event stream alone to avoid allocating any preview textures.

## Integration

1. Probe `preview.schema` for `openkart.preview/1` and inspect `preview.backends`.
   A listed backend is a build candidate. The first delivered frame confirms
   runtime support. Linux and Vulkan currently support events only. A preview
   requires a desktop window.
2. Create one private endpoint per child and launch
   `openkart session --preview-v1 ENDPOINT [run options]`. Optionally add
   `--events-v1 PIPE` on a separate endpoint. Use null stdin and concurrently
   drain redirected standard streams. Race events and frame traffic are independent.
3. Validate the sender, length, version, slot, dimensions and format before import.
   Cache by process, generation and slot. Recheck the adapter and rebuild views
   on generation changes. Return stale frames without displaying them. Correlate
   with events using episode and simulation time. Sequence numbers are independent.
4. Sample as top-left, physical-pixel UNORM color. Preserve aspect ratio, ignore
   alpha and avoid a second vertical flip or color conversion. Treat the export as
   read-only. Return it only after the consumer GPU finishes reading. For longer
   retention copy into a private texture and return after that copy completes.
5. At most three slots are retained. With all slots busy the game skips preview
   frames. More than five seconds of continuous saturation observed during drawing
   stops sharing. Invalid endpoints fail before launch. Runtime export failure,
   disconnect or timeout leaves play running and can emit `previewUnavailable`
   on the event stream. No final frame or shutdown message is guaranteed. Release
   imported objects and endpoints on child exit. Reconnect only on a new launch.

## Binary contract

Each frame payload is 64 bytes, little-endian. See the [header](../examples/preview/openkart_preview.h).

| Byte offset | Type | Field | Meaning |
|---|---|---|---|
| 0 | 4 bytes | magic | ASCII `OKP1` |
| 4 | u32 | slot | 0 through 2 |
| 8 | u64 | generation | Starts at 1, changes with device, extent or format |
| 16 | u64 | sequence | Starts at 1, gaps allowed, increases across retries |
| 24 | u64 | episode | Starts at 0, same as events |
| 32 | f64 | sim_ms | Host simulation time in milliseconds |
| 40, 44 | 2 × u32 | width, height | Physical pixels |
| 48 | u32 | format | 1 for BGRA8Unorm, 2 for RGBA8Unorm |
| 52 | u32 | pid | Child process ID |
| 56 | u64 | handle | DX12 handle in the child, zero on Metal |

Return a 24-byte release by copying the first 24 bytes and replacing the magic
with `OKA1`. Only a ready slot with matching generation, slot and sequence can
be released. Duplicate or stale releases cannot free a newer frame. There are
no input commands, memory access requests or asset exports.

### macOS

Register a private Mach service named `org.openkart.preview.` followed by 32
random hex digits and pass that name as the endpoint. Receive `OKFrameMessage`,
verify the kernel audit PID, import the IOSurface port and return an
`OKReleaseMessage` on the supplied reply right. Dispose of all per-message
rights. The sample uses legacy bootstrap registration outside the App Sandbox
on a unified-memory Metal device with BGRA output. Restricted environments may
require a launchd-managed service.

### Windows

If the preferred DX12 adapter cannot configure the surface or create a
device, the renderer tries the default adapter policy once with preview
disabled. The game can continue without a viewer if that succeeds.

Create a local-only duplex message pipe. Pass the decimal inherited synchronous
client HANDLE. Restrict inheritance and close the parent's client copy after
launch. The game uses nonblocking mode with one message per frame or release.
Use DuplicateHandle with the child process handle retained at launch, then
OpenSharedHandle on the same adapter and close the duplicate. The resource
starts in COMMON. Restore COMMON and wait for the viewer fence before release.
The incoming handle value is valid only in the child. Launch trusted binaries only.

## Independent build and acceptance

Copy only `examples/preview`. On macOS compile as follows. On Windows run
`cargo build --locked --release --manifest-path windows/Cargo.toml` in the same directory.

```sh
clang -fobjc-arc -framework AppKit -framework QuartzCore -framework IOSurface \
  -framework Metal metal.m -o openkart-preview
```

Verify HUD orientation and color, resize, pause, retry, viewer close and stall,
device replacement and simultaneous events. Check for leaked handles after exit.
Remote transport, hidden rendering, recording and external control are outside v1.
