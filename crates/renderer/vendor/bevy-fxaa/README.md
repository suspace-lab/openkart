# Bevy FXAA

Fixed Bevy `v0.17.3` FXAA and fullscreen vertex shader, MIT OR Apache-2.0.
Source identity, upstream hashes and the small Port adaptation are recorded in
[sources.json](sources.json); license texts are included in this directory.

The committed WGSL is the runtime source. The renderer embeds it directly.

High/High thresholds, 12 search iterations, .75 subpixel quality and center alpha
follow the official shader. Interpolated UV isolates each viewport's capture.
The final RGB is bounded by center alpha or existing center emission for premultiplied targets;
without this boundary adaptation, a transparent pixel emits color over black.

This is consumed by the existing shared-device Rust Port, rather than installing
the official Core2d/Core3d camera graph plugin. See
[render graph integration](../../../../docs/architecture.md#render-graph-and-single-submission-owner).
