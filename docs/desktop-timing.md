# Desktop CPU timing

Build with `cargo build --release -p openkart-cli --features perf-timing`.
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
- The first `draw` reports CPU wall time through draw return. GPU execution
  and actual screen presentation require a separate measurement. Clock
  reads and stderr writes affect timings, especially on the first frame.
