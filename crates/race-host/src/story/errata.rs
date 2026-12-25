//! Bundled scenario exceptions documented in docs/engine/story-architecture.zh-CN.md.
//! Keep these scoped to story loading and story-owned events.

pub(crate) const DEVIL_TRACK: &str = "village_C114";
pub(crate) const DEVIL_EVENTS: [&str; 3] = ["event:devil0", "event:devil1", "event:devil2"];

pub(crate) fn owns_devil_event(track: &str, tag: &str) -> bool {
    track == DEVIL_TRACK && DEVIL_EVENTS.contains(&tag)
}

// The mecha_1 scenario folders bundle these exact I01 KSVs for I08.
// Start poses agree, but the complete routes have not been verified equivalent.
const VILLAGE_RECORDINGS: [(&str, &str); 2] = [
    ("6", "6\u{b2e8}\u{acc4}_result_20101216_1722"),
    ("8", "8\u{b2e8}\u{acc4}_village_I01_1"),
];

pub(super) fn legacy_village(
    chapter: &str,
    step: &str,
    name: &str,
    track: &str,
    recorded: &str,
) -> bool {
    chapter == "mecha_1"
        && track == "village_I08"
        && recorded == "village_I01"
        && VILLAGE_RECORDINGS.contains(&(step, name))
}

#[test]
fn recording_exception_requires_exact_scenario_and_route_pair() {
    for (step, name) in [
        ("6", "6\u{b2e8}\u{acc4}_result_20101216_1722"),
        ("8", "8\u{b2e8}\u{acc4}_village_I01_1"),
    ] {
        let other_step = if step == "6" { "8" } else { "6" };
        let track = "village_I08";
        let recorded = "village_I01";
        assert!(legacy_village("mecha_1", step, name, track, recorded));
        for (chapter, step, name, track, recorded) in [
            ("mecha_2", step, name, track, recorded),
            ("mecha_1", other_step, name, track, recorded),
            ("mecha_1", step, &name[1..], track, recorded),
            ("mecha_1", step, name, "village_I02", recorded),
            ("mecha_1", step, name, track, "village_I02"),
        ] {
            assert!(!legacy_village(chapter, step, name, track, recorded));
        }
    }
}
