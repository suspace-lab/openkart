# Track sweep

Set one or more `OPENKART_TEST_P*_DATA` variables to local pack Data directories.
The runtime test uses the same pack gates and resource read recorder as the
equipment sweep. With no configured pack, the test returns successfully and
prints a skip message under `--nocapture`.

```sh
OPENKART_TEST_P3563_DATA=/path/to/p3563/Data \
OPENKART_TEST_P872_DATA=/path/to/p872/Data \
cargo test -p openkart-race-host --features desktop --lib original_pack_track_sweep -- --nocapture
```

The default report is `/tmp/openkart-track-sweep.md`. Set
`OPENKART_TEST_TRACK_REPORT` to write it elsewhere. The scanner opens packs
read-only and retains one course graph at a time per scan thread. It covers
the forward courses selected by the desktop loader and the explicit seasonal
models present in the pack. The course geometry and admission mode are shared
between solo time attack and infinite boost.

Item-race boxes, coin objectives, AI opponents, story and license objectives and
team rules require other race modes. Their gameplay is outside this sweep.
Reverse model files use a separate traversal direction and are counted in the
report as intentional omissions.

The P3563 and P872 scans apply these course and placement rules.

- Time attack and infinite boost omit `ToLucci` pickups in ordinary races, including
  `beach_R05`, `jurassic_R02` and `moonhill_R06`. The `forest_B01`, `ice_B01`
  and `village_B01`–`village_B04` packages contain `bonusItem` rules for coin
  and jewel rounds. `village_C101` is the license coin course.
- `village_C108`, `village_C114` and `village_C116` belong to the license stage.
  Their route tags drive water-bomb objectives, devil encounters and traps
  through the license listeners.
- `abyss_I02` has seven `mineHidden` placements without an `onlyItemGame`
  flag. The common race stage loads them in solo play. They use profile 6
  of `item/mine/item.bml`, including the Set and Affect scenes and the
  `firedkart` attachment.
- P3563 `pirate_P01` is a fishing scene. Its original course XML names
  `RoadObj02`, while its placement table has no `ToRoad`. The race route
  compiler still requires every referenced road to exist.
- The two `nymph_I03` models refer to `pong01_2`, `pong02` and `pong03`, and
  P3563 `tomb_I11` refers to `EMP`. These events can affect the vehicle in
  time attack. The packs lack the named templates in `item/eventObject`.
  The report records this as `optional event template absent`. The event
  retains its placement and vehicle response. It plays neither the missing
  model nor its attached effect sound. Standalone ambient audio is independent.

The pack test checks the route graph and the start, finish and lap target
installed into the route kernel. It opens track resources through the same
candidate selection, scene, environment and audio plans used by desktop
assembly, then compares the reference inventory with the successful reads.
The CPU-only host ends each race after the first frame. Finish-line
reachability comes from the authored checkpoint graph.

Each entry in `keys.tsv` records the disposition and reason for one authored
property path. `baseline.tsv` identifies diagnostics by pack, course, category
and symptom. Review new lines against the runtime owner before adding them.
Keep both files free of local filesystem locations and asset contents.

The combined texture, advertisement, and track assembly fixes yielded the
following diagnostic counts in the read-only pack sweep, compared with
`ee700e2`.

| Pack | Before | After |
| --- | ---: | ---: |
| P3563 | 2,964 | 308 |
| P872 | 600 | 582 |
| Total | 3,564 | 890 |

Texture diagnostics fell from 3,514 to 883. The merged scan cleared 17
additional advertisement diagnostics on `abyss_I02`, `beach_R05`,
`jurassic_R02`, and `moonhill_R06`. Load diagnostics fell from 22 to zero,
admission diagnostics from 21 to zero, and unopened references from seven to
zero. The missing optional event templates account for seven known diagnostics.
The sweep found zero unclassified property keys and zero new diagnostics
against the refreshed baseline.

The fixed-input tests cover the contact and presentation owners separately
from the pack scan.

```sh
cargo test -p openkart-simulation --lib track_sweep
cargo test -p openkart-simulation --features app-world --lib hidden_mine
cargo test -p openkart-race-engine --features desktop --lib track_sweep
cargo test -p openkart-race-engine --features desktop --lib route_environment_enables_real_draws
cargo test -p openkart-race-engine --features desktop --lib ambient_route_sound_starts_at_range
cargo test -p openkart-race-engine --features desktop --lib driver_triggers_publish_resident_frames_once
```
