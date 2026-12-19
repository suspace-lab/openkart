//! Explicit disposition for fields in the checked-in original vehicle
//! parameter snapshots. The bootstrap has a matching typed runtime row whose
//! full destructure makes updates compile-time visible.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldDisposition {
    Parsed,
    Ignored(&'static str),
    RepairPending(&'static str),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FieldCoverage {
    pub name: &'static str,
    pub disposition: FieldDisposition,
}

/// Fields observed in the checked-in original P872, P1141/P1616, and P2626
/// vehicle tables. Entries outside the three snapshots are included when the
/// audit report found a related desktop driving parameter.
pub const BODY_PARAM_FIELD_COVERAGE: &[FieldCoverage] = &[
    FieldCoverage { name: "airFriction", disposition: FieldDisposition::Parsed },
    FieldCoverage { name: "animalBoosterTime", disposition: FieldDisposition::Ignored("animal booster only runs in item races; this suite covers Time Attack and Infinite Boost") },
    FieldCoverage { name: "antiCollideBalance", disposition: FieldDisposition::RepairPending("vehicle-to-vehicle collision consumer is being added on fix/per-kart-driving-wiring") },
    FieldCoverage { name: "backwardAccel", disposition: FieldDisposition::Parsed },
    FieldCoverage { name: "boostAccelFactor", disposition: FieldDisposition::Parsed },
    FieldCoverage { name: "boostAccelFactorOnlyItem", disposition: FieldDisposition::Ignored("item-only boost acceleration is outside the supported solo modes") },
    FieldCoverage { name: "chargeBoostBySpeed", disposition: FieldDisposition::Parsed },
    FieldCoverage { name: "cornerDrawFactor", disposition: FieldDisposition::Parsed },
    FieldCoverage { name: "draftMulAccelFactor", disposition: FieldDisposition::RepairPending("the follow-car acceleration consumer is being added on fix/per-kart-driving-wiring") },
    FieldCoverage { name: "draftTick", disposition: FieldDisposition::Parsed },
    FieldCoverage { name: "dragFactor", disposition: FieldDisposition::Parsed },
    FieldCoverage { name: "driftBoostMulAccelFactor", disposition: FieldDisposition::Parsed },
    FieldCoverage { name: "driftBoostTick", disposition: FieldDisposition::Parsed },
    FieldCoverage { name: "driftEscapeForce", disposition: FieldDisposition::Parsed },
    FieldCoverage { name: "driftGaguePreservePercent", disposition: FieldDisposition::Parsed },
    FieldCoverage { name: "driftLeanFactor", disposition: FieldDisposition::Parsed },
    FieldCoverage { name: "driftMaxGauge", disposition: FieldDisposition::Parsed },
    FieldCoverage { name: "driftSlipFactor", disposition: FieldDisposition::Parsed },
    FieldCoverage { name: "driftTrigFactor", disposition: FieldDisposition::Parsed },
    FieldCoverage { name: "driftTrigTime", disposition: FieldDisposition::Parsed },
    FieldCoverage { name: "dualBoosterTickMax", disposition: FieldDisposition::Parsed },
    FieldCoverage { name: "dualBoosterSetAuto", disposition: FieldDisposition::Parsed },
    FieldCoverage { name: "dualBoosterTickMin", disposition: FieldDisposition::Parsed },
    FieldCoverage { name: "dualMulAccelFactor", disposition: FieldDisposition::Parsed },
    FieldCoverage { name: "dualTransLowSpeed", disposition: FieldDisposition::Parsed },
    FieldCoverage { name: "forwardAccel", disposition: FieldDisposition::Parsed },
    FieldCoverage { name: "frontGripFactor", disposition: FieldDisposition::Parsed },
    FieldCoverage { name: "gripBrake", disposition: FieldDisposition::Parsed },
    FieldCoverage { name: "itemBoosterTime", disposition: FieldDisposition::Ignored("item booster timing is not used in Time Attack or Infinite Boost") },
    FieldCoverage { name: "itemSlotCapacity", disposition: FieldDisposition::Ignored("item slots are outside the supported solo modes") },
    FieldCoverage { name: "mass", disposition: FieldDisposition::Parsed },
    FieldCoverage { name: "maxSteerDeg", disposition: FieldDisposition::Parsed },
    FieldCoverage { name: "motorcycleType", disposition: FieldDisposition::Parsed },
    FieldCoverage { name: "normalBoosterTime", disposition: FieldDisposition::Parsed },
    FieldCoverage { name: "rearGripFactor", disposition: FieldDisposition::Parsed },
    FieldCoverage { name: "slipBrake", disposition: FieldDisposition::Parsed },
    FieldCoverage { name: "specialSlotCapacity", disposition: FieldDisposition::Ignored("special/item slots are outside the supported solo modes") },
    FieldCoverage { name: "speedSlotCapacity", disposition: FieldDisposition::Parsed },
    FieldCoverage { name: "startBoosterTimeItem", disposition: FieldDisposition::Ignored("item-race start boost timing is outside the supported solo modes") },
    FieldCoverage { name: "startBoosterTimeSpeed", disposition: FieldDisposition::Parsed },
    FieldCoverage { name: "startForwardAccelItem", disposition: FieldDisposition::Ignored("item-race start force is outside the supported solo modes") },
    FieldCoverage { name: "startForwardAccelSpeed", disposition: FieldDisposition::Parsed },
    FieldCoverage { name: "steerConstraint", disposition: FieldDisposition::Parsed },
    FieldCoverage { name: "steerLeanFactor", disposition: FieldDisposition::Parsed },
    FieldCoverage { name: "superBoosterTime", disposition: FieldDisposition::Ignored("super-item boost timing is outside the supported solo modes") },
    FieldCoverage { name: "teamBoosterTime", disposition: FieldDisposition::Ignored("team boost timing and team gauge are outside the supported modes") },
    FieldCoverage { name: "transAccelFactor", disposition: FieldDisposition::Parsed },
    FieldCoverage { name: "useExtendedAfterBooster", disposition: FieldDisposition::Ignored("extended item recovery is outside the supported solo modes") },
    FieldCoverage { name: "useTransformBooster", disposition: FieldDisposition::Parsed },
    FieldCoverage { name: "chargeAntiCollideBalance", disposition: FieldDisposition::RepairPending("charged vehicle-to-vehicle collision consumer is being added on fix/per-kart-driving-wiring") },
];

/// Driving inputs in the audit report that are outside the checked-in
/// BodyParam field-name snapshots. The stacked wiring repair supplies the
/// P3563 ModelMax extents from its clean-room table.
pub const EXTRA_DRIVING_FIELD_COVERAGE: &[FieldCoverage] = &[
    FieldCoverage {
        name: "autoChargeLowSpeed",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "chargeBoostBySpeedAdded",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "chargeInstAccelGaugeByBoost",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "chargeInstAccelGaugeByBoostAdded",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "chargeInstAccelGaugeByGrip",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "chargeInstAccelGaugeByWall",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "chargeInstAccelGaugeByWallAdded",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "chargerSystemBoosterUseCount",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "chargerSystemUseTime",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "driftGaugeFactor",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "driftGaugeReset",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "footprintExtent0",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "footprintExtent1",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "instAccelFactor",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "instAccelGaugeCooldownTime",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "instAccelGaugeLength",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "instAccelGaugeMinUsable",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "instAccelGaugeMinVelBound",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "instAccelGaugeMinVelLoss",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "wallCollGaugeCooldownTime",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "wallCollGaugeMaxVelLoss",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "wallCollGaugeMinVelBound",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "wallCollGaugeMinVelLoss",
        disposition: FieldDisposition::Parsed,
    },
];

/// Raw BodyParam spelling used by original packs where a normalized table key
/// differs only by case. Keep aliases in the coverage gate as well.
pub const BODY_PARAM_ATTRIBUTE_ALIASES: &[(&str, &str)] = &[
    ("DriftGaguePreservePercent", "driftGaguePreservePercent"),
    ("DriftGaugeReset", "driftGaugeReset"),
];

/// Speed baseline columns read by `body_spec`. The three `add*` columns are
/// present in the checked-in table but no desktop Time Attack consumer is
/// established; they must remain named, reasoned exclusions until proven.
pub const IGNORED_SPEED_BASELINE_FIELDS: &[FieldCoverage] = &[
    FieldCoverage {
        name: "addDriftEscapeForce",
        disposition: FieldDisposition::Ignored(
            "not consumed by the supported desktop Time Attack or Infinite Boost assembly",
        ),
    },
    FieldCoverage {
        name: "addSteerConstraint",
        disposition: FieldDisposition::Ignored(
            "not consumed by the supported desktop Time Attack or Infinite Boost assembly",
        ),
    },
    FieldCoverage {
        name: "addTransAccelFactor",
        disposition: FieldDisposition::Ignored(
            "not consumed by the supported desktop Time Attack or Infinite Boost assembly",
        ),
    },
];

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    use std::collections::{BTreeMap, BTreeSet};

    const ORIGINAL_PARAMETER_SNAPSHOTS: &[(&str, &str)] = &[
        (
            "P872",
            include_str!("parameters/p872_time_attack_stock.json"),
        ),
        (
            "P1141/P1616",
            include_str!("parameters/legacy_time_attack.json"),
        ),
        ("P2626", include_str!("parameters/p2626_stock.json")),
    ];

    fn collect_fields(value: &Value, fields: &mut BTreeSet<String>) {
        match value {
            Value::Object(object) => {
                if let Some(Value::Array(rows)) = object.get("fields") {
                    fields.extend(rows.iter().filter_map(Value::as_str).map(str::to_owned));
                }
                for child in object.values() {
                    collect_fields(child, fields);
                }
            }
            Value::Array(rows) => {
                for child in rows {
                    collect_fields(child, fields);
                }
            }
            _ => {}
        }
    }

    fn dispositions<'a>(
        entries: &'a [FieldCoverage],
    ) -> impl Iterator<Item = (&'a str, FieldDisposition)> + 'a {
        entries.iter().map(|entry| (entry.name, entry.disposition))
    }

    #[test]
    fn checked_in_original_body_fields_have_a_parsed_ignored_or_pending_owner() {
        let mut observed = BTreeSet::new();
        for (version, source) in ORIGINAL_PARAMETER_SNAPSHOTS {
            collect_fields(&serde_json::from_str(source).unwrap(), &mut observed);
            assert!(!observed.is_empty(), "{version} has no field inventory");
        }
        assert_eq!(observed.len(), 48, "review the source snapshot inventory");

        let owners = dispositions(BODY_PARAM_FIELD_COVERAGE).collect::<BTreeMap<_, _>>();
        assert_eq!(
            owners.len(),
            BODY_PARAM_FIELD_COVERAGE.len(),
            "duplicate coverage key"
        );
        let unknown = observed
            .difference(&owners.keys().map(|name| (*name).to_owned()).collect())
            .cloned()
            .collect::<Vec<_>>();
        assert!(
            unknown.is_empty(),
            "unclassified original fields: {unknown:?}"
        );

        let pending = owners
            .values()
            .filter(|status| matches!(status, FieldDisposition::RepairPending(_)))
            .count()
            + EXTRA_DRIVING_FIELD_COVERAGE
                .iter()
                .filter(|entry| matches!(entry.disposition, FieldDisposition::RepairPending(_)))
                .count();
        assert_eq!(
            pending, 3,
            "remove the anti-collision and draft pending entries after fix/per-kart-driving-wiring merges"
        );
    }

    #[test]
    fn speed_baseline_columns_are_known_or_reasoned_exclusions() {
        let actual = crate::static_tables::speed_baselines::field_names()
            .into_iter()
            .collect::<BTreeSet<_>>();
        let known = BODY_PARAM_FIELD_COVERAGE
            .iter()
            .map(|entry| entry.name)
            .chain(EXTRA_DRIVING_FIELD_COVERAGE.iter().map(|entry| entry.name))
            .chain(IGNORED_SPEED_BASELINE_FIELDS.iter().map(|entry| entry.name))
            .collect::<BTreeSet<_>>();
        let unknown = actual.difference(&known).copied().collect::<Vec<_>>();
        assert!(
            unknown.is_empty(),
            "unclassified baseline fields: {unknown:?}"
        );
    }

    #[test]
    fn raw_attribute_aliases_are_covered_by_the_parser() {
        let aliases = BODY_PARAM_ATTRIBUTE_ALIASES
            .iter()
            .copied()
            .collect::<BTreeMap<_, _>>();
        assert_eq!(aliases.len(), BODY_PARAM_ATTRIBUTE_ALIASES.len());
        for (raw, normalized) in aliases {
            assert!(
                BODY_PARAM_FIELD_COVERAGE
                    .iter()
                    .chain(EXTRA_DRIVING_FIELD_COVERAGE.iter())
                    .any(|field| {
                        field.name == normalized && field.disposition == FieldDisposition::Parsed
                    }),
                "raw attribute {raw} has no parsed owner for {normalized}"
            );
        }
    }
}
