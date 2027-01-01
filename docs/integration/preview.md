# Shared GPU preview

[简体中文](preview.zh-CN.md) · [Events](session.md) · [Wire header](../../examples/preview/openkart_preview.h) · [Metal viewer](../../examples/preview/metal.m) · [Vulkan viewer](../../examples/preview/vulkan.c) · [DX12 viewer](../../examples/preview/windows/src/main.rs)

For direct rendering without a game window, see [hosted sessions and viewers](viewers.md). The following mirror mode keeps the game window.

Embed the current desktop race and HUD in a launcher. The renderer repeats its
final presentation pass into a dedicated GPU texture, then signals availability
after GPU completion. This adds a GPU draw without mapping frames to CPU memory
or encoding video. Linux adds one GPU copy in the same submission to isolate
the shared allocation from the internal texture pool. The original game window keeps focus and input responsibility.

## Try the standalone viewer

From an archive containing this interface, set your own config path and isolate
records for testing. On a unified-memory Mac or Linux with Vulkan and SDL2,
run the following commands.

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
   runtime support. The desktop candidates are `metalIOSurface` on macOS,
   `dx12SharedHandle` on Windows and `vulkanOpaqueFd` on Linux. Windows prefers
   DX12 for preview. If only Vulkan runs there, use events alone. Fixed-tick `--headless` has no GPU preview.
2. Create one private endpoint per child and launch
   `openkart session --preview-v1 ENDPOINT [run options]`. Optionally add
   `--events-v1 PIPE` on a separate endpoint. Use null stdin and concurrently
   drain redirected standard streams. Race events and frame traffic are independent.
3. Validate the sender, length, version, slot, dimensions and format before import.
   Cache by process, generation and slot. Recheck the adapter and rebuild views
   on generation changes. Return stale frames without displaying them. Correlate
   with events using episode and simulation time. Sequence numbers are independent.
4. Sample as top-left, physical-pixel UNORM color. Preserve aspect ratio, ignore
   alpha for race frames and avoid a second vertical flip or color conversion. Treat the export as
   read-only. Return it only after the consumer GPU finishes reading. For longer
   retention copy into a private texture and return after that copy completes.
5. At most three slots are retained. With all slots busy the game skips preview
   frames. More than five seconds of continuous saturation observed during drawing
   stops sharing. Invalid endpoints fail before launch. Runtime export failure,
   disconnect or timeout leaves play running and can emit `previewUnavailable`
   on the event stream. No final frame or shutdown message is guaranteed. Release
   imported objects and endpoints on child exit. Reconnect only on a new launch.

### Showroom compositing

Read `preview.hosted.showroomAlpha` from `openkart schema --command session --json`.
With `premultiplied`, hosted `--showroom` textures already have a transparent
background. No extra switch is required. If the field is missing or
`unspecified`, verify the imported pixels before relying on alpha. The BGRA
or RGBA format alone does not establish how to composite the frame.

On macOS Metal, preserve the imported texture’s alpha channel.
Composite the frame over the host background with premultiplied alpha. Use `One`
for the source and `OneMinusSourceAlpha` for the destination, giving
`src.rgb + dst.rgb * (1 - src.a)`. Multiplying source color by alpha again
darkens translucent edges. For a solid background, draw the background first,
then blend the showroom frame. A direct copy to an opaque window overwrites it.

The [Metal receiver test](viewers.md) checks the first imported frame.
Compositing on Windows and Linux remains unverified. `openkart.preview/1`
does not guarantee meaningful alpha across all backends and modes.

## Binary contract

Each common frame header is 64 bytes, little-endian. See the [header](../../examples/preview/openkart_preview.h).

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
| 56 | u64 | handle | DX12 handle in the child, zero on Metal and Vulkan |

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

### Linux

Create a private `socketpair(AF_UNIX, SOCK_SEQPACKET | SOCK_CLOEXEC, 0, pair)`.
Enable `SO_PASSCRED` on the receiving end before launch. Inherit only the child
end as a decimal descriptor above 2. Close the parent's copy of that end.
Use `recvmsg(MSG_CMSG_CLOEXEC)` and verify `SCM_CREDENTIALS` against the child.
Reject truncation, unexpected descriptors or malformed metadata. Close every
received descriptor you do not import, including duplicate or stale frames.

Each `unixSeqpacket` frame carries one `SCM_RIGHTS` file descriptor of type
`VK_EXTERNAL_MEMORY_HANDLE_TYPE_OPAQUE_FD_BIT` and a 112-byte `OKVulkanFrame`.
The first 64 bytes are the common header. The rest are as follows.

| Byte offset | Type | Meaning |
|---|---|---|
| 64, 80 | 16 bytes each | Vulkan device UUID and driver UUID |
| 96 | u64 | Dedicated allocation size in bytes |
| 104 | u32 | Memory type index |
| 108 | u32 | Reserved, zero |

Match both UUIDs and require Vulkan 1.1 or newer with `VK_KHR_external_memory_fd`.
Recreate the same 2D optimal-tiling UNORM image, one layer, mip and sample,
exclusive sharing, no create flags, usage `TRANSFER_SRC | TRANSFER_DST | SAMPLED`.
Check size and memory type against image requirements. Import the FD with
`VkImportMemoryFdInfoKHR` and `VkMemoryDedicatedAllocateInfo`, binding at offset
zero. A successful allocation transfers the FD to Vulkan. Cache the image by
process, generation and slot. Trust only the launcher and child you selected.

Acquire from `VK_QUEUE_FAMILY_EXTERNAL` in `GENERAL`, transition locally for
reading, restore `GENERAL`, then release to the external family. Each ownership
barrier uses `GENERAL` on both sides. Wait for the reader fence before sending
one 24-byte `OKA1` packet without a descriptor. A frame skipped before GPU
access can be returned immediately. The game never waits for the viewer.
The sample uses an SDL2 Vulkan surface with UNORM blit support.

## Independent build and acceptance

Copy only `examples/preview`. On macOS compile as follows. On Windows run
`cargo build --locked --release --manifest-path windows/Cargo.toml` in the same directory.
On Linux install the SDL2 and Vulkan development packages and run
`cc -std=c11 -O2 vulkan.c -lSDL2 -lvulkan -o openkart-preview`.

```sh
clang -fobjc-arc -framework AppKit -framework QuartzCore -framework IOSurface \
  -framework Metal metal.m -o openkart-preview
```

For an asset-free smoke test, run
`cargo build --locked -p openkart-renderer --example preview_pattern` at the
repository root. Pass the resulting `target/debug/examples/preview_pattern`
(with `.exe` on Windows) to the viewer in place of the game. Expect two cycles
of red, green and blue, a change in aspect ratio and six confirmed releases.
The second cycle uses RGBA on Linux and Windows. A software Vulkan driver can
test the protocol under Xvfb. Test performance separately on physical GPUs.

Verify HUD orientation and color, resize, pause, retry, viewer close and stall,
device replacement and simultaneous events. Check for leaked handles after exit.
Remote transport, hidden rendering, recording and external control are outside v1.
