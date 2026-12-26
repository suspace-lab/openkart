//! Complete driving-character motion clip binding table shared by native and
//! web hosts. The state ids, blend times, return rules and optional-clip
//! fallbacks mirror the authored character controller families.

/// Clip names required by the driving controller, in the exact authored load
/// order. Optional clips (`f52`, `f53`, `f54`) may be absent in older packs and
/// are listed separately.
pub const DRIVING_MOTION_NAMES: [&str; 14] = [
    "f00", "f40", "f41", "f42", "f45", "f46", "f47", "f48", "f49", "f50", "f51", "f52", "f53",
    "f54",
];

/// One authored motion row for the renderer transition descriptor:
/// `[state, clip_slot, enter_blend_ms, return_blend_ms, span_override_ms]`.
/// Negative return/span values mean "no override" (`-1` in the wire format).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MotionBinding {
    pub state: u32,
    pub clip: &'static str,
    pub enter_ms: u32,
    pub return_ms: Option<u32>,
    pub span_ms: Option<u32>,
    pub optional: bool,
}

/// Source clip for the driving controller (`f00`) and the initial state (`3`).
pub const DRIVING_SOURCE_CLIP: &str = "f00";
pub const DRIVING_INITIAL_STATE: u32 = 3;

/// Both win and loss poses hold for this long before returning to idle.
pub const RESULT_MOTION_MS: u32 = 5000;

/// Complete authored driving motion table. State 3 is the initial straight
/// drive, 4/5 are steering turns, 8/9 are reverse, 10/11 are collision/landing
/// return motions, 12/13 are finish return motions with a 5 s span override,
/// 14 is boost, 15/16/17 are item/aim/use states, and 19 is the optional
/// motorcycle/extra motion.
pub const DRIVING_MOTIONS: [MotionBinding; 13] = [
    MotionBinding {
        state: 3,
        clip: "f40",
        enter_ms: 250,
        return_ms: None,
        span_ms: None,
        optional: false,
    },
    MotionBinding {
        state: 4,
        clip: "f41",
        enter_ms: 400,
        return_ms: None,
        span_ms: None,
        optional: false,
    },
    MotionBinding {
        state: 5,
        clip: "f42",
        enter_ms: 400,
        return_ms: None,
        span_ms: None,
        optional: false,
    },
    MotionBinding {
        state: 8,
        clip: "f45",
        enter_ms: 250,
        return_ms: None,
        span_ms: None,
        optional: false,
    },
    MotionBinding {
        state: 9,
        clip: "f46",
        enter_ms: 250,
        return_ms: None,
        span_ms: None,
        optional: false,
    },
    MotionBinding {
        state: 10,
        clip: "f47",
        enter_ms: 50,
        return_ms: Some(150),
        span_ms: None,
        optional: false,
    },
    MotionBinding {
        state: 11,
        clip: "f48",
        enter_ms: 50,
        return_ms: Some(150),
        span_ms: None,
        optional: false,
    },
    MotionBinding {
        state: 12,
        clip: "f49",
        enter_ms: 250,
        return_ms: Some(250),
        span_ms: Some(RESULT_MOTION_MS),
        optional: false,
    },
    MotionBinding {
        state: 13,
        clip: "f50",
        enter_ms: 250,
        return_ms: Some(250),
        span_ms: Some(RESULT_MOTION_MS),
        optional: false,
    },
    MotionBinding {
        state: 14,
        clip: "f51",
        enter_ms: 100,
        return_ms: None,
        span_ms: None,
        optional: false,
    },
    MotionBinding {
        state: 15,
        clip: "f52",
        enter_ms: 50,
        return_ms: Some(50),
        span_ms: None,
        optional: true,
    },
    MotionBinding {
        state: 16,
        clip: "f53",
        enter_ms: 250,
        return_ms: None,
        span_ms: None,
        optional: true,
    },
    MotionBinding {
        state: 17,
        clip: "f50",
        enter_ms: 250,
        return_ms: Some(250),
        span_ms: None,
        optional: false,
    },
];

/// Optional extra state 19 mapped to `f54` when the clip exists.
pub const EXTRA_MOTIONS: [MotionBinding; 1] = [MotionBinding {
    state: 19,
    clip: "f54",
    enter_ms: 100,
    return_ms: None,
    span_ms: None,
    optional: true,
}];

/// Resolve and load the character and award controllers together. Clip zero is the source
/// pose. Shared clips are opened once and both controllers refer to their index.
pub fn bind_character<T>(
    root: &str,
    animation_type: u8,
    mut load: impl FnMut(&str) -> Result<Option<T>, String>,
) -> Result<(Vec<T>, Vec<[i32; 5]>, Vec<[i32; 5]>, Vec<String>), String> {
    let names: &[&str] = match animation_type {
        0 => &DRIVING_MOTION_NAMES,
        1 => &[
            "f00", "f10", "f22", "f23", "f54", "f40", "f41", "f42", "f49", "f50",
        ],
        _ => {
            return Err(format!(
                "Unsupported character animation type {animation_type}"
            ))
        }
    };
    let (clips, paths, slots) = load_clips(root, names, &mut load)?;
    let mut driving = Vec::new();
    if animation_type == 0 {
        driving = driving_rows(&slots, false);
    } else {
        for state in [25, 26, 27, 30, 31, 32, 33, 36] {
            driving.push([state, slots["f10"], 250, -1, -1]);
        }
        driving.extend([
            [34, slots["f22"], 300, 300, 6000],
            [35, slots["f23"], 300, 300, 6000],
        ]);
        if let Some(index) = slots.get("f54") {
            driving.push([19, *index, 100, -1, -1]);
        }
    }
    let mut award = vec![if animation_type == 1 {
        [42, slots["f10"], 250, -1, -1]
    } else {
        [20, slots["f00"], 250, -1, -1]
    }];
    for binding in DRIVING_MOTIONS
        .iter()
        .filter(|b| matches!(b.state, 3 | 4 | 5 | 12 | 13))
    {
        award.push([
            binding.state as i32,
            slots[binding.clip],
            binding.enter_ms as i32,
            binding.return_ms.map_or(-1, |n| n as i32),
            binding.span_ms.map_or(-1, |n| n as i32),
        ]);
    }
    Ok((clips, driving, award, paths))
}
fn load_clips<T>(
    root: &str,
    names: &[&'static str],
    mut load: impl FnMut(&str) -> Result<Option<T>, String>,
) -> Result<
    (
        Vec<T>,
        Vec<String>,
        std::collections::BTreeMap<&'static str, i32>,
    ),
    String,
> {
    let mut clips = Vec::new();
    let mut paths = Vec::new();
    let mut slots = std::collections::BTreeMap::new();
    for &name in names {
        for path in clip_candidates(root, name) {
            if let Some(asset) = load(&path)? {
                slots.insert(name, clips.len() as i32);
                clips.push(asset);
                paths.push(path);
                break;
            }
        }
        if !slots.contains_key(name) && !matches!(name, "f52" | "f53" | "f54") {
            return Err(format!(
                "Missing required character motion clip {name} in {root}"
            ));
        }
    }
    Ok((clips, paths, slots))
}

fn driving_rows(slots: &std::collections::BTreeMap<&str, i32>, linked: bool) -> Vec<[i32; 5]> {
    let mut driving = Vec::new();
    if linked {
        driving.push([0, slots["f08"], 250, -1, -1]);
    }
    for binding in DRIVING_MOTIONS.into_iter().chain(EXTRA_MOTIONS) {
        if linked && binding.state < 8 {
            continue;
        }
        if let Some(index) = slots.get(binding.clip) {
            driving.push([
                binding.state as i32,
                *index,
                binding.enter_ms as i32,
                binding.return_ms.map_or(-1, |n| n as i32),
                binding.span_ms.map_or(-1, |n| n as i32),
            ]);
        }
    }
    if linked {
        driving.push([18, slots["f11"], 250, -1, -1]);
    }
    driving
}

/// Linked controllers start in state zero. Their idle and moving clips
/// replace the steering states of a seated rider.
pub fn bind_linked<T>(
    root: &str,
    load: impl FnMut(&str) -> Result<Option<T>, String>,
) -> Result<(Vec<T>, Vec<[i32; 5]>, Vec<String>), String> {
    let (clips, paths, slots) = load_clips(
        root,
        &[
            "f00", "f08", "f45", "f46", "f47", "f48", "f49", "f50", "f51", "f52", "f53", "f11",
            "f54",
        ],
        load,
    )?;
    Ok((clips, driving_rows(&slots, true), paths))
}

#[test]
fn linked_controller_has_its_own_idle_and_moving_states() {
    let (clips, rows, _) = bind_linked("rider", |path| Ok(Some(path.to_owned()))).unwrap();
    assert_eq!(rows[0][0], 0);
    for (state, clip) in [(0, "f08"), (18, "f11"), (14, "f51"), (17, "f50")] {
        let index = rows.iter().find(|r| r[0] == state).unwrap()[1];
        assert_eq!(clips[index as usize], format!("rider/{clip}.1s"));
    }
}

/// Builds candidate resource paths for an authored clip name. Character-local
/// path wins, then the shared `character_/common` fallback. Both modern and
/// classic mount roots are searched by the host when the logical path matches.
pub fn clip_candidates(character_root: &str, name: &str) -> Vec<String> {
    let mut out = Vec::new();
    if !character_root.is_empty() {
        out.push(format!("{character_root}/{name}.1s"));
    }
    out.push(format!("character_/common/{name}.1s"));
    out.push(format!("character/common/{name}.1s"));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn optional_clips_and_shared_faces_have_stable_bindings() {
        let (clips, driving, award, _) = bind_character("rider", 0, |path| {
            if path.ends_with("f54.1s") || (path.ends_with("f50.1s") && path.starts_with("rider/"))
            {
                return Ok(None);
            }
            Ok(Some(path.to_owned()))
        })
        .unwrap();
        assert_eq!(clips[0], "rider/f00.1s");
        assert_eq!(driving[0], [3, 1, 250, -1, -1]);
        assert!(!driving.iter().any(|row| row[0] == 19));
        let result = driving.iter().find(|r| r[0] == 13).unwrap();
        let item = driving.iter().find(|r| r[0] == 17).unwrap();
        assert_eq!(result[1], item[1]);
        assert_eq!(clips[result[1] as usize], "character_/common/f50.1s");
        assert!(award.contains(result));
    }
    #[test]
    fn driving_and_alternate_binders_publish_authored_transition_rows() {
        for (family, expected) in [
            (
                0,
                &[
                    (3, "f40", 250, -1, -1),
                    (4, "f41", 400, -1, -1),
                    (9, "f46", 250, -1, -1),
                    (10, "f47", 50, 150, -1),
                    (11, "f48", 50, 150, -1),
                    (12, "f49", 250, 250, 5000),
                    (14, "f51", 100, -1, -1),
                ][..],
            ),
            (
                1,
                &[
                    (25, "f10", 250, -1, -1),
                    (26, "f10", 250, -1, -1),
                    (31, "f10", 250, -1, -1),
                    (32, "f10", 250, -1, -1),
                    (33, "f10", 250, -1, -1),
                    (34, "f22", 300, 300, 6000),
                    (36, "f10", 250, -1, -1),
                ][..],
            ),
        ] {
            let (clips, rows, _, _) =
                bind_character("fixture/rider", family, |path| Ok(Some(path.to_owned()))).unwrap();
            for &(state, clip, enter, ret, span) in expected {
                let row = rows.iter().find(|row| row[0] == state).unwrap();
                assert_eq!(&row[2..], &[enter, ret, span], "motion {state}");
                assert_eq!(clips[row[1] as usize], format!("fixture/rider/{clip}.1s"));
            }
        }
    }

    #[test]
    fn alternate_rider_uses_own_driving_and_award_idle() {
        let (clips, motions, award, _) =
            bind_character("rider", 1, |p| Ok(Some(p.to_owned()))).unwrap();
        for (row, clip) in [
            (motions[0], "f10"),
            (*motions.iter().find(|r| r[0] == 34).unwrap(), "f22"),
            (*award.iter().find(|r| r[0] == 12).unwrap(), "f49"),
        ] {
            assert_eq!(clips[row[1] as usize], format!("rider/{clip}.1s"));
        }
        assert_eq!(motions[0][0], 25);
        assert_eq!(award[0], [42, motions[0][1], 250, -1, -1]);
    }
}
