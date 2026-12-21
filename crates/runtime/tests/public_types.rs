//! Compile through the original package names, including when defaults are disabled.
use openkart_renderer::HeadlessRaceHost;
use openkart_runtime::{HeadlessSession, NativeSession, PreparedRace, RolloutFrame};

#[test]
fn training_accepts_the_public_runtime_types() {
    let _: fn(PreparedRace, u32) -> Result<openkart_rl::Env, String> = openkart_rl::Env::new;
    let _: fn(HeadlessSession) -> NativeSession<HeadlessRaceHost> = std::convert::identity;
    let _: fn(RolloutFrame) -> openkart_renderer::RolloutFrame = std::convert::identity;
    let _: fn(openkart_rl::Action) -> openkart_runtime::session::Action = std::convert::identity;
}
