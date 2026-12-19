//! Commit classification for successful bound-mode commands. Outbox consumption
//! does not create a simulation commit, but a Giant command can also settle
//! pending booster compensation in the actual Driver.
use crate::race_modes::BoundModeKind;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ModeMutation {
    None,
    Mutation,
    Discontinuity,
}

pub(crate) fn classify(kind: BoundModeKind, op: &str, compensations: u64) -> Option<ModeMutation> {
    use ModeMutation::*;
    let effect = match (kind, op) {
        (BoundModeKind::Lifecycle, "reset") => Discontinuity,
        (BoundModeKind::Lifecycle, "timing" | "authoritative" | "update") => Mutation,
        (BoundModeKind::Warp, "view") => None,
        (BoundModeKind::Warp, "reset" | "enter" | "tick") => Mutation,
        (BoundModeKind::Ability, "ready" | "label") => None,
        (BoundModeKind::Ability, "press" | "result" | "settle" | "cancel" | "dispose") => Mutation,
        (BoundModeKind::Random, "contact") => None,
        (BoundModeKind::Random, "dispose" | "update" | "gauge") => Mutation,
        (BoundModeKind::Magnet, "target" | "force" | "inventory" | "misfire" | "effects") => None,
        (BoundModeKind::Magnet, "authoritative-use" | "press" | "update" | "cancel") => Mutation,
        (BoundModeKind::Lte, "interrupted") => None,
        (
            BoundModeKind::Lte,
            "begin" | "cancel" | "interrupt" | "dispose" | "availability" | "update-input"
            | "cancel-input" | "dispatch" | "start" | "step",
        ) => Mutation,
        (BoundModeKind::Giant, "scale" | "packets" | "visuals") => None,
        (
            BoundModeKind::Giant,
            "rank" | "driving" | "flatten" | "restore" | "flatten-mode" | "gate" | "wall"
            | "contact" | "grow" | "stage" | "receive" | "press-visual" | "press-timed" | "vehicle"
            | "effects" | "reset" | "dispose",
        ) => Mutation,
        _ => return Option::None,
    };
    Some(if kind == BoundModeKind::Giant && compensations != 0 {
        Mutation
    } else {
        effect
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reads_and_consumption_do_not_advance_simulation() {
        for (kind, ops) in [
            (BoundModeKind::Warp, &["view"][..]),
            (BoundModeKind::Ability, &["ready", "label"][..]),
            (BoundModeKind::Random, &["contact"][..]),
            (
                BoundModeKind::Magnet,
                &["target", "force", "inventory", "misfire", "effects"][..],
            ),
            (BoundModeKind::Lte, &["interrupted"][..]),
            (BoundModeKind::Giant, &["scale", "packets", "visuals"][..]),
        ] {
            for op in ops {
                assert_eq!(classify(kind, op, 0), Some(ModeMutation::None));
            }
        }
    }
    #[test]
    fn actual_giant_settlement_is_a_driver_mutation() {
        for op in ["scale", "packets", "visuals", "gate", "reset"] {
            assert_eq!(
                classify(BoundModeKind::Giant, op, 1),
                Some(ModeMutation::Mutation)
            );
        }
        assert_eq!(
            classify(BoundModeKind::Warp, "view", 1),
            Some(ModeMutation::None)
        );
    }
    #[test]
    fn policy_advancement_is_not_confused_with_reading() {
        for (kind, op) in [
            (BoundModeKind::Giant, "effects"),
            (BoundModeKind::Giant, "gate"),
            (BoundModeKind::Giant, "vehicle"),
            (BoundModeKind::Random, "gauge"),
            (BoundModeKind::Lte, "availability"),
            (BoundModeKind::Lifecycle, "update"),
        ] {
            assert_eq!(classify(kind, op, 0), Some(ModeMutation::Mutation));
        }
        assert_eq!(
            classify(BoundModeKind::Lifecycle, "reset", 0),
            Some(ModeMutation::Discontinuity)
        );
        assert_eq!(classify(BoundModeKind::Giant, "unknown", 3), Option::None);
    }
    #[test]
    fn every_accepted_production_switch_arm_has_a_classification() {
        // Read wire operation names from the real dispatch and decoder switches.
        // Only top-level arms have exactly 12 spaces.
        for (kind, source, owner) in [
            (
                BoundModeKind::Lifecycle,
                include_str!("../../../../rules/src/race_lifecycle.rs"),
                "impl LifecycleCommand {\n    pub fn from_wire(",
            ),
            (
                BoundModeKind::Warp,
                include_str!("../../../../rules/src/warp.rs"),
                "impl WarpCommand {\n    pub fn from_wire(",
            ),
            (
                BoundModeKind::Ability,
                include_str!("../../../../rules/src/ability.rs"),
                "impl AbilityCommand {\n    pub fn from_wire(",
            ),
            (
                BoundModeKind::Random,
                include_str!("../../../../rules/src/ability.rs"),
                "impl<'a> RandomAbilityCommand<'a> {",
            ),
            (
                BoundModeKind::Magnet,
                include_str!("../../../../rules/src/magnet.rs"),
                "impl<'a> MagnetCommand<'a> {",
            ),
            (
                BoundModeKind::Giant,
                include_str!("../mode_physics.rs"),
                "impl Giant {",
            ),
            (
                BoundModeKind::Lte,
                include_str!("../mode_physics.rs"),
                "impl Lte {",
            ),
        ] {
            // The owner markers span lines, so normalize Windows checkout line endings.
            let source = source.replace("\r\n", "\n");
            let implementation = source.split_once(owner).expect("production owner").1;
            let switch = implementation
                .split_once("match text_or_empty(")
                .expect("production wire switch")
                .1;
            let mut accepted = std::collections::BTreeSet::new();
            for line in switch.lines().skip(1) {
                if line == "        }" {
                    break;
                }
                let Some(arm) = line.strip_prefix("            ") else {
                    continue;
                };
                if !arm.starts_with('"') {
                    continue;
                }
                let Some((patterns, _)) = arm.split_once("=>") else {
                    continue;
                };
                let patterns = patterns.split(" if ").next().unwrap();
                for op in patterns.split('"').skip(1).step_by(2) {
                    accepted.insert(op);
                    assert!(
                        classify(kind, op, 0).is_some(),
                        "unclassified {kind:?}/{op}"
                    );
                }
            }
            assert!(
                accepted.len() >= 3,
                "production switch extraction changed for {kind:?}"
            );
        }
    }
}
