# Third-party notices

OpenKart uses third-party components under their own licenses.

- The Linux direct server uses [mimalloc](https://github.com/microsoft/mimalloc)
  and the [Rust bindings](https://github.com/purpleprotocol/mimalloc_rust).
  Both use the MIT license. The source packages include the
  [allocator license](https://docs.rs/crate/libmimalloc-sys/0.1.49/source/c_src/mimalloc/v3/LICENSE)
  and [bindings license](https://docs.rs/crate/mimalloc/0.1.52/source/LICENSE.txt).
- Bevy FXAA is distributed under MIT or Apache-2.0. The retained notices and
  source information are in [the source vendor directory](crates/race-engine/vendor/bevy-fxaa/).
  Binary archives include `LICENSE-bevy-MIT` and `LICENSE-bevy-APACHE`.
- The vendored zlib sources use the zlib license. The retained license and
  source information are in [the source vendor directory](crates/race-engine/vendor/zlib-1.3.2/).
  Binary archives include `LICENSE-zlib`.
- The SMAA pixel reference in the source tests was generated using the
  upstream AreaTex generator. Its [upstream license and copyright
  notice](crates/race-engine/tests/fixtures/smaa/LICENSE.txt) are included with
  the reference. [SMAA project](https://github.com/iryoku/smaa)
- The executable includes Symphonia MP3 support. The Symphonia components
  listed below are available under the [Mozilla Public License 2.0](https://www.mozilla.org/en-US/MPL/2.0/).
  The links provide the source of the versions used in this release.
  - [symphonia-bundle-mp3 0.5.5 source](https://static.crates.io/crates/symphonia-bundle-mp3/symphonia-bundle-mp3-0.5.5.crate)
  - [symphonia-core 0.5.5 source](https://static.crates.io/crates/symphonia-core/symphonia-core-0.5.5.crate)
  - [symphonia-metadata 0.5.5 source](https://static.crates.io/crates/symphonia-metadata/symphonia-metadata-0.5.5.crate)
