//! Exercises the real desktop renderer and both rider controllers on local packs.
#![cfg(feature = "capture-fixtures")]
use std::process::Command;
#[path = "support/clock.rs"]
mod clock;
mod support;
use clock::{capture_ranges, capture_tick};
use support::TempDir;

#[test]
#[ignore = "requires a desktop GPU and local P3563 and P872 packs"]
fn render_motion_transitions_and_reset_on_both_packs() {
    for (pack, kart, character, expected) in [
        (
            "P3563",
            "dragonSaberX",
            "bazzi",
            [(3, 0), (4, 0), (14, 2), (10, 2), (12, 0)],
        ),
        (
            "P872",
            "practiceR4",
            "dao",
            [(3, 0), (4, 0), (14, 2), (10, 0), (12, 1)],
        ),
        (
            "P3563",
            "snowBoardX",
            "bazzi",
            [(25, 0), (26, 0), (36, 0), (32, 0), (34, 1)],
        ),
    ] {
        let data = std::env::var(format!("OPENKART_TEST_{pack}_DATA")).unwrap();
        let temp = TempDir::new("race-motion");
        let image = temp.path().join("frame.png");
        let (left, right, drift, boost) = if pack == "P872" {
            ("300:312", "350:390", "300:312,360:378", "340:345")
        } else {
            ("300:337", "420:460", "300:435", "490:500")
        };
        let output = Command::new(env!("CARGO_BIN_EXE_openkart"))
            .arg("--config")
            .arg(temp.path().join("config.yaml"))
            .env("OPENKART_GHOST_DIR", temp.path().join("ghosts"))
            .args([
                "--client",
                &data,
                "--track",
                "village_R01",
                "--kart",
                kart,
                "--character",
                character,
                "--mode",
                "infinite-boost",
                "--windowed",
                "--fixture-capture",
            ])
            .arg(&image)
            .env("OPENKART_CAPTURE_TICKS", capture_tick(555).to_string())
            .env("OPENKART_CAPTURE_FORWARD", capture_tick(187).to_string())
            .env("OPENKART_CAPTURE_LEFT", capture_ranges(left))
            .env("OPENKART_CAPTURE_RIGHT", capture_ranges(right))
            .env("OPENKART_CAPTURE_DRIFT", capture_ranges(drift))
            .env("OPENKART_CAPTURE_BOOST", capture_ranges(boost))
            .env("OPENKART_CAPTURE_RESET", capture_tick(550).to_string())
            .env("OPENKART_CAPTURE_FINISH", capture_tick(553).to_string())
            .output()
            .unwrap();
        let log = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{pack}/{kart}: {log}");
        let checkpoints: Vec<_> = log
            .lines()
            .filter(|line| line.starts_with("capture checkpoint"))
            .collect();
        for (index, (motion, face)) in expected.into_iter().enumerate() {
            let finished = index == expected.len() - 1;
            let accepted = format!("rider_motion={motion} rider_face={face} finished={finished}");
            assert!(
                checkpoints.iter().any(|line| line.contains(&accepted)),
                "{pack}/{kart} missing accepted motion/face {accepted}: {checkpoints:#?}"
            );
        }
        assert!(checkpoints.iter().any(|line| line.contains("reset=true")));
        assert!(checkpoints.iter().any(|line| line.contains("slots=[6.0")));
        assert!(image.metadata().unwrap().len() > 0);
    }
}
