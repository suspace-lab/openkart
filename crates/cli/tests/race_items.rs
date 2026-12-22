//! The inventory is scripted. Aiming, projectiles, impact, AI and rendering
//! run through the same desktop session as an unscripted race.
#![cfg(feature = "capture-fixtures")]
use serde_json::Value;
use std::process::Command;
mod support;
use support::TempDir;

fn capture(
    grants: &str,
    ticks: u32,
    boost: &str,
    forward: &str,
    extra: &str,
    [left, right]: [&str; 2],
) -> String {
    let temp = TempDir::new("race-items");
    let frame = temp.path().join("frame.png");
    let output = Command::new(env!("CARGO_BIN_EXE_openkart"))
        .arg("--config")
        .arg(temp.path().join("config.yaml"))
        .env("OPENKART_GHOST_DIR", temp.path().join("ghosts"))
        .arg("--client")
        .arg(std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap())
        .args([
            "--story",
            "Castle_Episode1:5:0",
            "--windowed",
            "--width",
            "800",
            "--height",
            "600",
            "--fixture-capture",
        ])
        .arg(&frame)
        .env("OPENKART_CAPTURE_TICKS", ticks.to_string())
        .env("OPENKART_CAPTURE_ITEMS", grants)
        .env("OPENKART_CAPTURE_BOOST", boost)
        .env("OPENKART_CAPTURE_FORWARD", forward)
        .env("OPENKART_CAPTURE_DRAW", extra)
        .env("OPENKART_CAPTURE_LEFT", left)
        .env("OPENKART_CAPTURE_RIGHT", right)
        .output()
        .unwrap();
    let log = String::from_utf8(output.stderr).unwrap();
    assert!(output.status.success(), "{log}");
    assert!(frame.metadata().unwrap().len() > 0);
    log
}

fn submission(log: &str, tick: u32) -> &str {
    let prefix = format!("capture race vehicle tick={tick} ");
    log.lines().find(|line| line.starts_with(&prefix)).unwrap()
}

fn rendered(log: &str, name: &str) -> Vec<Value> {
    let mut result = Vec::new();
    for line in log
        .lines()
        .filter(|l| l.starts_with("capture race vehicle tick="))
    {
        let frame: Value = serde_json::from_str(&line[line.find('{').unwrap()..]).unwrap();
        for model in frame["items"].as_array().unwrap() {
            if model["item"] == name && model["indices"].as_u64().unwrap() > 0 {
                result.push(model.clone());
            }
        }
    }
    assert!(
        !result.is_empty(),
        "{name} missing from desktop submissions"
    );
    result
}

fn lift(log: &str, racer: usize, from: u32, to: u32) -> f64 {
    let heights = log
        .lines()
        .filter_map(|line| {
            let (tick, values) = line
                .strip_prefix("capture item heights tick=")?
                .split_once(" y=")?;
            let tick = tick.parse::<u32>().unwrap();
            (from..=to)
                .contains(&tick)
                .then(|| serde_json::from_str::<Vec<f64>>(values).unwrap()[racer])
        })
        .collect::<Vec<_>>();
    heights.iter().copied().fold(f64::NEG_INFINITY, f64::max) - heights[0]
}

#[test]
#[ignore = "requires a desktop GPU and OPENKART_TEST_P3563_DATA"]
fn race_items_reach_gpu_and_move_both_drivers() {
    // Four seconds of presentation, then three of countdown. Hold the local
    // kart at the start so the opponent enters the original targeting cone.
    let shot = capture("480:0:Rocket", 610, "481:483", "", "581:583", ["", ""]);
    assert!(shot.contains("owner=0 target=1 item=Rocket outcome=Hit"));
    let missile = rendered(&shot, "rocket");
    assert!(missile
        .windows(2)
        .any(|w| w[0]["position"] != w[1]["position"]));
    rendered(&shot, "rocket-hit");
    assert!(lift(&shot, 1, 570, 600) > 4.);

    // Pull ahead and have the same opponent fire back. Check for an incoming
    // warning before impact and independent draws for the splash and bubble.
    let incoming = capture(
        "480:1:WaterFly",
        655,
        "",
        "437",
        "580:584,636:638",
        ["607:609,613:615,619:621,625:627", "610:612,616:618,622:624"],
    );
    assert!(
        incoming.find("waterFly-warn").unwrap()
            < incoming
                .find("owner=1 target=0 item=WaterFly outcome=Hit")
                .unwrap()
    );
    let fly = rendered(&incoming, "waterFly");
    assert!(fly.windows(2).any(|w| w[0]["basis"] != w[1]["basis"]));
    rendered(&incoming, "waterFly-hit");
    // Seven fresh steering presses can pop the bubble at half of the
    // normal one-second hit. At 16 ms per tick this is tick 605 + 32.
    rendered(submission(&incoming, 636), "waterFly-hit:1");
    assert!(!submission(&incoming, 637).contains("waterFly-hit"));
    assert!(lift(&incoming, 0, 600, 630) > 2.);

    // The road turns uphill before the authored 200 m bomb destination.
    // The first opponent enters the blast while the sphere is still active.
    let bomb = capture(
        "664:0:WaterBomb,674:0:WaterBomb,684:0:WaterBomb",
        787,
        "665:667,675:677,685:687",
        "",
        "746:748",
        ["", ""],
    );
    // Three simultaneous projectiles on a two-seat grid require two new
    // animated instances after the race world has been sealed.
    let scenes = rendered(submission(&bomb, 685), "waterBomb")
        .into_iter()
        .map(|item| item["scene"].as_u64().unwrap())
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(scenes.len(), 3);
    assert!(bomb.contains("owner=0 target=1 item=WaterBomb outcome=Hit"));
    for name in ["waterBomb", "waterBomb-set", "waterBomb-hit"] {
        rendered(&bomb, name);
    }
    assert!(lift(&bomb, 1, 746, 780) > 2.);
}
