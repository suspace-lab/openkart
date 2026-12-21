# Story missions

Use a local P3563 client pack. The following commands list chapters, show one chapter's steps, and start a driving mission. Use the step ID from the list. The optional last number selects the authored difficulty level and defaults to zero.

```sh
openkart run --client /path/to/Data --story list
openkart run --client /path/to/Data --story Castle_Episode1
openkart run --client /path/to/Data --story Castle_Episode1:5
openkart run --client /path/to/Data --story chapter3:15:0
```

The mission selects the track, laps and any required kart or character. The window title shows the goal. Drive through a box and press the boost key to use the first item. A loadout such as `{"balloonId":1}` can be supplied with `--race-equipment loadout.json`. Story runs use separate results and leave time-trial records untouched.

## Playing and testing

Use `--story play` to choose a chapter and a step in the terminal. Every driving step can be requested directly. Results live only for the current run. The final report is printed to stdout. A story ghost is a read-only opponent supplied by the client pack.

```sh
cargo build -p openkart-cli
python3 tools/check-story.py target/debug/openkart /path/to/Data
target/debug/openkart run --client /path/to/Data --story audit
printf 'chapter1:3:0\nchapter2:2:0\n' | target/debug/openkart run --client /path/to/Data --story sweep --headless --ticks 225
```

The test exercises 13 families with idle input and automated driving. It validates idle failures, checks the consistency of observed outcomes and requires a two-lap menu win on chapter_NewMoonhill step 1. A pilot loss or unfinished run is reported separately from assertion failures. Use `--all` to also attempt every driving entry, including unresolved assets. This check returns a nonzero exit status for any failed start. Multiplayer counters have no driving scene.

The audit only inspects references. A successful start does not verify all gameplay conditions. See [implementation notes](story-architecture.zh-CN.md) for assumptions and gaps.
