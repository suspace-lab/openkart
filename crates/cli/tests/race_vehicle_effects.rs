//! Real capture entry point with the original local pack and Metal or another desktop GPU.
#![cfg(feature = "capture-fixtures")]
use serde_json::Value;
use std::process::Command;
#[path = "support/clock.rs"]
mod clock;
mod support;
use clock::{capture_ranges, capture_tick};
use support::TempDir;

#[derive(Clone, Copy)]
struct Input<'a> {
    forward: &'a str,
    left: &'a str,
    right: &'a str,
    drift: &'a str,
    boost: &'a str,
    blur: bool,
}

const IDLE: Input<'static> = Input {
    blur: false,
    forward: "",
    left: "",
    right: "",
    drift: "",
    boost: "",
};
const MODERN_DRIFT: Input<'static> = Input {
    blur: false,
    forward: "187",
    left: "300:337",
    right: "420:460",
    drift: "300:435",
    boost: "",
};
const CLASSIC_DRIFT: Input<'static> = Input {
    blur: false,
    forward: "187",
    left: "300:312",
    right: "350:390",
    drift: "300:312,360:378",
    boost: "340:345",
};
// The drift grants a booster at tick 338, after that tick's input edges.
// Press it on a later frame so the request sees the occupied slot.
const SPEED_CONTROL: Input<'static> = Input {
    blur: true,
    forward: "187",
    left: "300:310",
    right: "313:325",
    drift: "300:310",
    boost: "",
};

fn frame(pack: &str, name: &str, tick: u32, expected_boost: u32, input: Input<'_>) -> Value {
    capture(pack, "village_R01", name, tick, expected_boost, input, &[])
}

fn capture(
    pack: &str,
    track: &str,
    name: &str,
    tick: u32,
    expected_boost: u32,
    input: Input<'_>,
    extra: &[(&str, &str)],
) -> Value {
    let data = std::env::var(format!("OPENKART_TEST_{pack}_DATA")).unwrap();
    let (kart, rider) = if pack == "P872" {
        ("practiceR4", "dao")
    } else {
        ("dragonSaberX", "bazzi")
    };
    let temp = TempDir::new(name);
    let tick = capture_tick(tick);
    let image = temp.path().join("frame.png");
    if input.blur {
        std::fs::write(
            temp.path().join("config.yaml"),
            "video:\n  boost_blur: true\n",
        )
        .unwrap();
    }
    let output = Command::new(env!("CARGO_BIN_EXE_openkart"))
        .arg("--config")
        .arg(temp.path().join("config.yaml"))
        .env("OPENKART_GHOST_DIR", temp.path().join("ghosts"))
        .args([
            "--client",
            &data,
            "--track",
            track,
            "--kart",
            kart,
            "--character",
            rider,
            "--mode",
            "infinite-boost",
            "--ghost",
            "off",
            "--windowed",
            "--fixture-capture",
        ])
        .arg(&image)
        .env("OPENKART_CAPTURE_TICKS", tick.to_string())
        .env("OPENKART_CAPTURE_FORWARD", capture_ranges(input.forward))
        .env("OPENKART_CAPTURE_LEFT", capture_ranges(input.left))
        .env("OPENKART_CAPTURE_RIGHT", capture_ranges(input.right))
        .env("OPENKART_CAPTURE_DRIFT", capture_ranges(input.drift))
        .env("OPENKART_CAPTURE_BOOST", capture_ranges(input.boost))
        .env_remove("OPENKART_CAPTURE_RESET")
        .env_remove("OPENKART_CAPTURE_FINISH")
        .env_remove("OPENKART_CAPTURE_REVERSE")
        // Blur opacity depends on consecutive presentation frames around the boost.
        .env(
            "OPENKART_CAPTURE_DRAW",
            capture_ranges(if input.blur { "338:400" } else { "" }),
        )
        .envs(
            extra
                .iter()
                .map(|(key, value)| (key, capture_ranges(value))),
        )
        .output()
        .unwrap();
    let log = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{pack}/{name}: {log}");
    assert!(image.metadata().unwrap().len() > 0);
    let prefix = format!("capture race vehicle tick={tick} boost={expected_boost} ");
    let values = log
        .lines()
        .find_map(|line| line.strip_prefix(&prefix))
        .unwrap_or_else(|| panic!("{pack}/{name} missing {prefix}: {log}"));
    let released = log.lines().find_map(|line| {
        line.strip_prefix("capture race vehicle release owners=")?
            .strip_suffix(" verified=true")?
            .parse::<usize>()
            .ok()
    });
    assert!(
        released.is_some_and(|owners| owners >= 2),
        "{pack}/{name} unreleased view: {log}"
    );
    serde_json::from_str(values).unwrap()
}

fn submitted(frame: &Value, kind: u32) -> u64 {
    frame["boosters"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|source| source["kind"] == kind)
        .map(|source| {
            let count = source["indices"].as_u64().unwrap();
            if count > 0 {
                assert_eq!(source["anchorVisible"], true);
                assert_eq!(source["visible"], true);
            }
            count
        })
        .sum()
}

fn assert_boosters_hidden(frame: &Value) {
    let boosters = frame["boosters"].as_array().unwrap();
    assert!(boosters.iter().any(|row| row["kind"] == 1));
    assert!(boosters
        .iter()
        .all(|row| row["visible"] == false && row["indices"] == 0));
}

#[test]
#[ignore = "requires a desktop GPU and local P3563 and P872 packs"]
fn race_vehicle_effects_submit_and_retire_on_both_packs() {
    for (pack, drift_tick, boost_tick, expiry_tick, input) in [
        (
            "P3563",
            320,
            478,
            700,
            Input {
                boost: "458:468",
                ..MODERN_DRIFT
            },
        ),
        ("P872", 311, 349, 650, CLASSIC_DRIFT),
    ] {
        let idle = frame(pack, "idle", 225, 0, IDLE);
        assert_eq!(idle["shadowIndices"], 6);
        assert_eq!(idle["zetAirIndices"], 0);
        assert_eq!(idle["driftIndices"], serde_json::json!([0, 0, 0, 0, 0, 0]));
        assert_boosters_hidden(&idle);
        let launch = frame(
            pack,
            "launch",
            240,
            1,
            Input {
                forward: "187",
                ..IDLE
            },
        );
        assert!(submitted(&launch, 1) > 0);
        assert!(submitted(&launch, 4) > 0);
        assert_eq!(submitted(&launch, 5), 0);
        assert!(
            launch["boostBlurOpacity"].is_null()
                || launch["boostBlurOpacity"] == serde_json::json!([])
        );

        let drift = frame(pack, "drift", drift_tick, 0, Input { ..input });
        assert!(drift["driftIndices"][0].as_u64().unwrap() > 0);
        assert!(drift["driftIndices"][1].as_u64().unwrap() > 0);
        assert_boosters_hidden(&drift);

        let ordinary = frame(pack, "ordinary", boost_tick, 3, Input { ..input });
        assert!(submitted(&ordinary, 1) > 0);
        assert!(submitted(&ordinary, 5) > 0);
        assert_eq!(submitted(&ordinary, 4), 0);
        if pack == "P3563" {
            assert_eq!(idle["kartAnimationSlot"], 0);
            assert_eq!(ordinary["kartAnimationSlot"], 1);
            assert_eq!(drift["kartAnimationSlot"], 2);
        }
        let expired = frame(pack, "expired", expiry_tick, 0, input);
        assert_boosters_hidden(&expired);
    }
    let grip = frame(
        "P3563",
        "grip",
        320,
        0,
        Input {
            drift: "",
            ..MODERN_DRIFT
        },
    );
    assert_eq!(grip["driftIndices"], serde_json::json!([0, 0, 0, 0, 0, 0]));
}

#[test]
#[ignore = "requires a desktop GPU and a local P3563 pack"]
fn speed_lines_and_boost_blur_have_independent_transitions() {
    let grip = frame("P3563", "high-speed-no-boost", 355, 0, SPEED_CONTROL);
    let wind = grip["zetAirIndices"]
        .as_u64()
        .expect("The player should have a registered ZetAir draw");
    assert!(wind > 0, "ZetAir draw is empty above the speed threshold");
    assert_eq!(grip["boostBlurOpacity"], serde_json::json!([]));
    assert_boosters_hidden(&grip);

    let input = Input {
        boost: "340:350",
        ..SPEED_CONTROL
    };
    let active = frame("P3563", "high-speed-boost", 355, 3, input);
    assert!(active["zetAirIndices"].as_u64().unwrap() > 0);
    assert!(submitted(&active, 1) > 0);
    assert!(submitted(&active, 5) > 0);
    let layers = active["boostBlurOpacity"].as_array().unwrap();
    assert_eq!(layers.len(), 2);
    assert!(layers.iter().all(|opacity| opacity.as_f64().unwrap() > 0.));

    let fading = frame("P3563", "boost-fading-below-wind-threshold", 390, 3, input);
    assert_eq!(fading["zetAirIndices"], 0);
    assert!(fading["boostBlurOpacity"]
        .as_array()
        .unwrap()
        .iter()
        .any(|opacity| opacity.as_f64().unwrap() > 0.));

    let expired = frame("P3563", "high-speed-boost-expired", 690, 0, input);
    assert_eq!(expired["boostBlurOpacity"], serde_json::json!([]));
    assert_eq!(effect(&expired, "tailLamp"), 0);
    assert_boosters_hidden(&expired);
}

fn effect(frame: &Value, name: &str) -> u64 {
    frame["vehicleFX"]["indices"][name]
        .as_u64()
        .unwrap_or_else(|| {
            panic!(
                "Expected registered draw for {name}: {}",
                frame["vehicleFX"]
            )
        })
}

#[test]
#[ignore = "requires a desktop GPU and local P3563 and P872 packs"]
fn stock_driving_effects_follow_collision_boost_and_dust() {
    let low = frame(
        "P3563",
        "low-grip",
        265,
        0,
        Input {
            forward: "213",
            ..IDLE
        },
    );
    assert!(effect(&low, "exhaust") > 0);
    assert_eq!(effect(&low, "crashSpark"), 0);
    assert_eq!(effect(&low, "landing"), 0);
    assert_eq!(low["zetAirIndices"], 0);

    let crash = frame("P3563", "collision", 380, 0, MODERN_DRIFT);
    for name in ["crash", "crashSpark", "crashCloud"] {
        assert!(effect(&crash, name) > 0, "{name}: {}", crash["vehicleFX"]);
    }
    let ordinary = frame("P872", "exhaust-while-boosting", 349, 3, CLASSIC_DRIFT);
    assert_eq!(effect(&ordinary, "exhaust"), 0);

    let dust = capture(
        "P872",
        "desert_I01",
        "dust-speed",
        300,
        0,
        Input {
            forward: "187",
            ..IDLE
        },
        &[],
    );
    assert!(effect(&dust, "roadDust") > 0);
    let settled = capture(
        "P872",
        "desert_I01",
        "dust-expired",
        430,
        0,
        Input {
            forward: "187",
            ..IDLE
        },
        &[],
    );
    assert_eq!(effect(&settled, "roadDust"), 0);
    assert_eq!(effect(&settled, "crashSpark"), 0);
    assert_eq!(effect(&settled, "crashCloud"), 0);
}

#[test]
#[ignore = "requires a desktop GPU and a local P3563 pack"]
fn tail_history_and_lamp_glare_follow_their_own_inputs() {
    let tail = capture(
        "P3563",
        "village_R01",
        "tail-history",
        355,
        3,
        Input {
            boost: "340:350",
            ..SPEED_CONTROL
        },
        &[("OPENKART_CAPTURE_DRAW", "338:355")],
    );
    assert!(effect(&tail, "tailLamp") > 0);
    assert_eq!(effect(&tail, "lampFlare"), 0);
    assert_eq!(effect(&tail, "exhaust"), 0);

    let reversing = capture(
        "P3563",
        "village_R01",
        "rear-lamps",
        252,
        0,
        IDLE,
        &[
            ("OPENKART_CAPTURE_REVERSE", "225:253"),
            ("OPENKART_CAPTURE_DRAW", "235:252"),
        ],
    );
    assert!(effect(&reversing, "lampFlare") > 0);
    assert_eq!(effect(&reversing, "tailLamp"), 0);
    let released = capture(
        "P3563",
        "village_R01",
        "rear-lamps-released",
        270,
        0,
        IDLE,
        &[
            ("OPENKART_CAPTURE_REVERSE", "225:253"),
            ("OPENKART_CAPTURE_DRAW", "245:270"),
        ],
    );
    assert_eq!(effect(&released, "lampFlare"), 0);
}

#[test]
#[ignore = "requires a desktop GPU and a local P872 pack"]
fn stock_downhill_landing_draws_then_retires_the_ground_wave() {
    let input = Input {
        forward: "187",
        ..IDLE
    };
    let landing = capture(
        "P872",
        "forest_R04",
        "downhill-landing",
        482,
        0,
        input,
        &[("OPENKART_CAPTURE_DRAW", "230:482")],
    );
    assert!(effect(&landing, "landing") > 0);
    assert_eq!(landing["vehicleFX"]["visibleSources"]["landing"], 1);
    let retired = capture(
        "P872",
        "forest_R04",
        "downhill-landing-expired",
        550,
        0,
        input,
        &[("OPENKART_CAPTURE_DRAW", "230:550")],
    );
    assert_eq!(effect(&retired, "landing"), 0);
    assert_eq!(retired["vehicleFX"]["visibleSources"]["landing"], 0);
}
