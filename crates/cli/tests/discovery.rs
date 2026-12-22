//! Opt-in regression checks against a local pack, without touching user settings.
use std::process::Command;

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn list_search_and_nonliteral_race_selectors_keep_the_full_catalog() {
    let pack = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let dir = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_openkart"))
            .current_dir(dir.path())
            .args(["--config", "empty.yaml"])
            .env("CI", "1")
            .args(args)
            .arg("--client")
            .arg(&pack)
            .output()
            .unwrap()
    };
    let list = run(&["list", "karts", "--search", "dragonSab", "--json"]);
    assert!(list.status.success(), "{list:?}");
    let rows: Vec<serde_json::Value> = serde_json::from_slice(&list.stdout).unwrap();
    assert_eq!(rows[0]["id"], "dragonSaberX");
    assert_eq!(rows[1]["id"], "dragonSaberV1");
    let race = |kart: &str| {
        run(&[
            "--no-profile",
            "--no-loadout-defaults",
            "--headless",
            "--ticks",
            "1",
            "--track",
            "village_R01",
            "--kart",
            kart,
            "--character",
            "bazzi",
            "--bypass-param-confirm",
        ])
    };
    let exact = race("dragonSaberX");
    assert!(exact.status.success(), "{exact:?}");
    let alias = race(rows[0]["name"].as_str().unwrap());
    assert!(alias.status.success(), "{alias:?}");
    assert_eq!(alias.stdout, exact.stdout);
    let fuzzy = race("dragonSab");
    assert!(!fuzzy.status.success());
    let error = String::from_utf8(fuzzy.stderr).unwrap();
    assert!(
        error.contains("ambiguous --kart")
            && error.contains("dragonSaberX")
            && error.contains("dragonSaberV1"),
        "{error}"
    );
}
