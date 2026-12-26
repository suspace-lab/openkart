# openkart-rl

`openkart-rl` is the resident, CPU-only Rust API for stepping OpenKart races
from a trainer. It shares the desktop race session through `openkart-race-host` without the
CLI process, desktop window loop, or an external game client. Pass a local
pack `Data` directory and explicit asset IDs; the crate does not read
`~/.openkart` configuration or write best times and ghosts there.

Add the workspace crate to a Rust project with
`openkart-rl = { path = "crates/rl" }`, then load a race and step it in-process:

```rust
use openkart_rl::{Action, Env, PreparedRace, RaceOptions, Region};
use std::path::Path;

fn rollout(data: &Path) -> Result<(), String> {
    let race = PreparedRace::load(
        data,
        "YOUR_TRACK",
        "YOUR_KART",
        "YOUR_CHARACTER",
        RaceOptions::new(1),
        Region::Auto,
    )?;
    let mut env = Env::new(race, 12_000)?;
    let start = env.last();
    let step = env.step(Action::from_axes(0.0, 1.0))?;
    println!("start {:?}; after one tick {:?}", start.status, step.status);
    env.reset()?;
    Ok(())
}
```

`RaceOptions::new(1)` selects one lap, standard speed, automatic era selection, time attack, and
`GhostMode::Off`. `RaceMode::InfiniteBoost` is the other supported training
mode. `Env::reset` reuses the loaded session. For fixed-thread batches, use
`VecEnv`; see the [full RL environment guide](../../docs/integration/rl-env.md) for the
48-column observation layout, action semantics, episode status, thread model,
determinism limits, and benchmark procedure.

The local pack integration and replay checks require `OPENKART_TEST_P3563_DATA`
to point to a P3563 `Data` directory. A pack is not required to type-check the
library and throughput example:

```sh
cargo check -p openkart-rl --examples
```

For static-course snapshots, cached neutral starts and the optional
[C and NumPy interfaces](../../docs/integration/rl-env.md#python-and-c), see the guide.
Build the binding with `cargo build --release -p openkart-rl-ffi`.
