# Story missions

Use a local P3563 client pack. The following commands list chapters, show one chapter's steps, and start a driving mission. Use the step ID from the list. The optional last number selects the authored difficulty level and defaults to zero.

```sh
openkart run --client /path/to/Data --story list
openkart run --client /path/to/Data --story Castle_Episode1
openkart run --client /path/to/Data --story Castle_Episode1:5
openkart run --client /path/to/Data --story chapter3:15:0
```

The mission selects the track, laps and any required kart or character. The window title shows the goal. The desktop HUD shows the remaining time, pursuit distance, collision allowance and checkpoint feedback when applicable. Drive through a box and press the boost key to use the first item. A loadout such as `{"balloonId":1}` can be supplied with `--race-equipment loadout.json`. Story runs use separate results and leave time-trial records untouched.

## Playing and testing

Use `--story play` to choose a chapter and a step in the terminal. It prints a copyable command to stderr, runs just that step and exits. Edit the mission ID to play another step. Run each command separately. The regression script below starts its own headless races. Results live only for the current run. The final report is printed to stdout. A story ghost is a read-only opponent supplied by the client pack.

```sh
cargo build -p openkart-cli
python3 tools/check-story.py target/debug/openkart /path/to/Data
python3 tools/check-story.py target/debug/openkart /path/to/Data --scripted
target/debug/openkart run --client /path/to/Data --story audit
printf 'chapter1:3:0\nchapter2:2:0\n' | target/debug/openkart run --client /path/to/Data --story sweep --headless --ticks 225
```

The test exercises 13 families with idle input and automated driving. It validates idle failures, checks the consistency of observed outcomes and requires a two-lap win by direct mission ID on chapter_NewMoonhill step 1. A pilot loss or unfinished run is reported separately from assertion failures. Use `--all` to also attempt every driving entry, including unresolved assets. This check returns a nonzero exit status for any failed start. Multiplayer counters have no driving scene.

Use `--scripted` for the Rust integration tests. They load the pack, start a native headless session, then feed simulated vehicle observations to the same mission update used by the desktop runner. A test controls position, lap, crossing time, speed and use of items. It checks both the verdict and its reason. There is no in-game override. The sample includes both AI variants, the previous losses and checkpoint regressions.

With `--scripted --all`, all resolved driving missions are tested. The seven scenarios with missing course assets are exercised separately on a test course and labeled RULE_ONLY. These results do not count as starts on their authored tracks. Missing assets still cause the full audit to exit nonzero. The original tracks must be present in the client pack for regular play.

The audit only inspects references. A successful start does not verify all gameplay conditions. See [implementation notes](../engine/story-architecture.zh-CN.md) for assumptions and gaps.
