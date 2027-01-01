# Desktop retest guide

Compare release builds on the same machine with the same pack, track,
equipment, resolution, refresh rate, [race arguments](../cli/reference.md#openkart-run)
and input sequence. Alternate revisions across fresh processes. Separate
loading, first draw, steady driving and first boost. Report sample counts,
medians and P95 by run. Check matching race state before comparing costs.

Build with `cargo build --locked --release -p openkart-cli --features perf-timing`.
Run the resulting binary with the usual race arguments and redirect stderr
to a file. For isolated captures, set `OPENKART_GHOST_DIR` to a fresh
temporary directory and use `--ghost off`. Filter lines beginning with
`perf `. Default builds omit the instrumentation.

- `t_us` measures microseconds since the first event at CLI entry. Loader
  progress, resource parsing, receipt of the loaded race, scene construction,
  HUD preparation and draw completion use the same clock. Durations end at
  the logged event. Nested and concurrent durations overlap.
- `pipeline_key` records a material key on its first local lookup miss.
  `base_ns` measures assembly of the base key before any outline override.
  The two depth variants can share this measurement.
- `pipeline_create` measures a classic material lease miss including shader
  preparation. `pipeline_bind` marks the first encoding of that lease.
  Keys can recur across layouts, generations and lease lifetimes.
  A key unused in one capture may be needed later.
- With a shared preview, match `queued` to `callback` by `seq` within one
  process. The first timestamp precedes completion callback registration.
  The second records when wgpu runs that callback, before texture delivery.
  The gap includes any delay until a subsequent poll or submission. It does
  not measure GPU execution time. Compare consecutive timestamps within
  each series to locate uneven frame delivery.
- For per-frame CPU stage totals in a hosted race, build with
  `cargo build --locked --release -p openkart-cli -p openkart-race-host --features openkart-cli/perf-timing,openkart-race-host/capture-placement --bin openkart`.
  Each `stages` vector alternates inclusive milliseconds and call count
  in the order of `LABELS` in `crates/race-engine/src/diagnostics.rs`.
  Timers are thread-local and nested, so do not sum them.
- For a native window, `surface` records the configured physical size, present
  mode and requested maximum frame latency. `surface_acquire` measures the CPU
  wait for the next drawable. `surface_present` measures the CPU call to
  `present()`. Both intervals are included in the surrounding draw when
  rendering a race. Neither timestamp signals a completed display refresh.
- The first `draw` reports CPU wall time through draw return. GPU execution
  and actual screen presentation require a separate measurement. Clock
  reads and stderr writes affect timings, especially on the first frame.

For native window tests, hold `--vsync off` constant and compare
`--fps-limit 120`, `--fps-limit 180` and `--fps-limit unlimited`. A capped
window waits for a monotonic deadline in the event loop. A late draw can
start immediately. Long stalls reset the deadline to prevent catch-up bursts.
Measure successive draw timestamps including time spent outside `draw`.

Compare `--vsync on` and `--vsync off` separately. A refresh cap or waiting for
a drawable can hide changes in CPU work. Check presentation intervals and GPU
work with platform tools and repeat without instrumentation. See the
[Apple M5 results](desktop-metal.zh-CN.md) for an example.
