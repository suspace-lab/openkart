//! Compile through the original package names, including when defaults are disabled.
use openkart_renderer::HeadlessRaceHost;
use openkart_runtime::{HeadlessSession, NativeSession, PreparedRace, RolloutFrame};

#[test]
fn race_types_preserve_thread_safety_with_or_without_desktop() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<openkart_runtime::Race>();
    assert_send_sync::<PreparedRace>();
}

#[test]
fn training_accepts_the_public_runtime_types() {
    let _: fn(PreparedRace, u32) -> Result<openkart_rl::Env, String> = openkart_rl::Env::new;
    let _: fn(HeadlessSession) -> NativeSession<HeadlessRaceHost> = std::convert::identity;
    let _: fn(RolloutFrame) -> openkart_renderer::RolloutFrame = std::convert::identity;
    let _: fn(openkart_rl::Action) -> openkart_runtime::session::Action = std::convert::identity;
}
