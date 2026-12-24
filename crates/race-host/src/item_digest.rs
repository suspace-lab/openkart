//! Canonical item inputs for room admission. Preserve field order and wire tags.
use crate::item_motion::MotionBank;
use openkart_rules::race_items::{ItemParameters, ItemRules};
use openkart_simulation::race_driver::StartBoost;
use sha2::{Digest, Sha256};

/// World-space positions in pickup resolution order, shared by physics and display.
pub(crate) fn layout_digest(points: impl IntoIterator<Item = [f64; 3]>) -> [u8; 32] {
    let mut hash = Sha256::new();
    hash.update(b"openkart.layout/1\0");
    for point in points {
        for x in point {
            hash.update(x.to_le_bytes());
        }
    }
    hash.finalize().into()
}

pub(crate) fn rules_fingerprint(rules: &ItemRules, motion: &MotionBank) -> Result<Vec<u8>, String> {
    let timings = rules
        .defs
        .iter()
        .map(|(name, d)| {
            (
                name,
                &d.duration,
                d.radius,
                d.blast,
                d.raised_fly_launch,
                motion.0[name].fingerprint(),
            )
        })
        .collect::<Vec<_>>();
    let gear = rules
        .karts
        .iter()
        .map(|k| (k, rules.bonuses.get(k)))
        .collect::<Vec<_>>();
    serde_json::to_vec(&(
        rules.mode,
        rules.siren_resistance,
        rules.rocket_rules,
        &rules.draws,
        timings,
        gear,
        &rules.gear,
        rules.balloon,
        rules.balloon_lives,
        rules.radius,
        rules.cube_ms,
    ))
    .map_err(|e| e.to_string())
}

pub(crate) fn digest(
    rules: &ItemRules,
    motion: &MotionBank,
    parameters: ItemParameters,
    start: StartBoost,
) -> Result<[u8; 32], String> {
    // The grid installs these item-specific words after the common speed
    // vehicle digest was frozen. Hash exactly the values sent to the grid.
    let mut hash = Sha256::new();
    hash.update(b"openkart.items/1\0");
    hash.update(layout_digest(rules.cubes.iter().copied()));
    hash.update(start.duration_ms.to_le_bytes());
    hash.update(start.forward_accel.to_le_bytes());
    hash.update(serde_json::to_vec(&parameters).map_err(|e| e.to_string())?);
    hash.update(Sha256::digest(rules_fingerprint(rules, motion)?));
    Ok(hash.finalize().into())
}

/// Independent grids append every seat in roster order, including the driver.
pub(crate) fn grid_digest(
    digest: [u8; 32],
    starts: &[StartBoost],
    parameters: &[ItemParameters],
    balloons: &[Option<(u32, u32)>],
) -> Result<[u8; 32], String> {
    let mut hash = Sha256::new()
        .chain_update(b"openkart.items.grid/1\0")
        .chain_update(digest);
    for (&start, (param, balloon)) in starts.iter().zip(parameters.iter().zip(balloons)) {
        hash.update(start.duration_ms.to_le_bytes());
        hash.update(start.forward_accel.to_le_bytes());
        hash.update(serde_json::to_vec(&(param, balloon)).map_err(|e| e.to_string())?);
    }
    Ok(hash.finalize().into())
}

#[test]
fn independent_grid_digest_includes_the_driver_and_preserves_seat_order() {
    let starts = [
        StartBoost::default(),
        StartBoost {
            duration_ms: 120.5,
            forward_accel: 1.2,
        },
    ];
    let parameters = [
        ItemParameters::new(2., 3000., 3000.).unwrap(),
        ItemParameters::new(3., 2000., 3300.).unwrap(),
    ];
    let balloons = [None, Some((40, 1))];
    // Independently encoded with little-endian doubles and compact JSON.
    let actual = grid_digest([7; 32], &starts, &parameters, &balloons).unwrap();
    assert_eq!(
        actual.map(|b| format!("{b:02x}")).concat(),
        "894042e5f450113ef7f88f0d4b6c318c658299131fe2975227e6dbcfcf2ea063"
    );
}
