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

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn story_queries_never_start_a_race() {
    let pack = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let dir = tempfile::tempdir().unwrap();
    let query = |selector: &str| {
        Command::new(env!("CARGO_BIN_EXE_openkart"))
            .current_dir(dir.path())
            .args([
                "run",
                "--config",
                "empty.yaml",
                "--region",
                "cn",
                "--story",
                selector,
                "--client",
            ])
            .arg(&pack)
            .output()
            .unwrap()
    };
    let rows = |selector: &str| -> Vec<serde_json::Value> {
        let output = query(selector);
        assert!(
            output.status.success() && output.stderr.is_empty(),
            "{output:?}"
        );
        serde_json::from_slice(&output.stdout).unwrap()
    };
    let chapters = rows("list");
    let tomb = chapters.iter().find(|r| r["id"] == "chapter_tomb").unwrap();
    let steps = rows(tomb["querySelector"].as_str().unwrap());
    let second = steps.iter().find(|r| r["id"] == "2").unwrap();
    let single = rows(second["querySelector"].as_str().unwrap());
    assert_eq!(single, vec![second.clone()]);
    assert_eq!(second["status"], "defined");
    assert_eq!(second["levels"][0]["launchSelector"], "chapter_tomb:2:0");
    let bad = query("list:chapter_tomb:unknown");
    assert!(!bad.status.success());
    assert!(String::from_utf8_lossy(&bad.stderr).contains("unknown story step"));
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn temporary_kart_swap_keeps_the_saved_build_and_distinguishes_item_ids_from_tiers() {
    let pack = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let dir = tempfile::tempdir().unwrap();
    let preview = |args: &[&str]| -> serde_json::Value {
        let output = Command::new(env!("CARGO_BIN_EXE_openkart"))
            .current_dir(dir.path())
            .args([
                "run",
                "--dry-run",
                "--one-shot",
                "--region",
                "cn",
                "--client",
            ])
            .arg(&pack)
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        serde_json::from_slice(&output.stdout).unwrap()
    };
    let original = preview(&[
        "--kart",
        "GstormXUN",
        "--kart-item-id",
        "1602",
        "--character",
        "dao",
        "--level",
        "max",
        "--parts",
        "top",
    ]);
    let profile = &original["race"]["profile"];
    for slot in ["engine", "handle", "wheel", "booster"] {
        assert_eq!(
            original["selectedParts"][slot]["itemId"],
            profile["equipment"]["xunParts"][slot]
        );
        assert_eq!(original["selectedParts"][slot]["itemId"], 30);
        assert_eq!(original["selectedParts"][slot]["tier"], 10);
    }
    let path = dir.path().join("test driver.json");
    let bytes = serde_json::to_vec(profile).unwrap();
    std::fs::write(&path, &bytes).unwrap();
    let swapped = preview(&[
        "--profile",
        "test driver.json",
        "--kart",
        "cotton1",
        "--no-inherited-performance",
    ]);
    assert_eq!(swapped["race"]["profile"]["kart"], "cotton1");
    assert_eq!(swapped["race"]["profile"]["character"], "dao");
    assert_eq!(
        swapped["race"]["profile"]["equipment"],
        serde_json::json!({})
    );
    assert!(swapped["selectedParts"].is_null());
    assert_eq!(std::fs::read(path).unwrap(), bytes);
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn mixed_config_and_cli_selectors_match_explicit_ids() {
    let pack = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("race.yaml"),
        "region: cn\ndefaults:\n  track: village_I01\n  kart: dragonSaberX\n  character: bazzi\n",
    )
    .unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_openkart"))
            .current_dir(dir.path())
            .env("CI", "1")
            .args(["--config", "race.yaml", "--client"])
            .arg(&pack)
            .args(["--headless", "--records", "off", "--ticks", "1"])
            .args(args)
            .output()
            .unwrap()
    };
    let explicit = run(&[
        "--track",
        "abyss_I01",
        "--kart",
        "dragonSaberX",
        "--character",
        "bazzi",
    ]);
    assert!(explicit.status.success(), "{explicit:?}");
    for args in [
        &["--track", "abyss_I01"][..],
        &["--track", "abyss_I01", "--character", "bazzi"],
    ] {
        let mixed = run(args);
        assert!(mixed.status.success(), "{mixed:?}");
        assert_eq!(mixed.stdout, explicit.stdout);
    }
    // The explicit row overrides the configured kart and needs the full catalog.
    let swapped = run(&["--track", "abyss_I01", "--kart-item-id", "1602"]);
    assert!(swapped.status.success(), "{swapped:?}");
    let summary: serde_json::Value = serde_json::from_slice(&swapped.stdout).unwrap();
    assert_eq!(summary["kart"], "GstormXUN");
    let fuzzy = run(&["--kart", "dragonSab"]);
    assert!(!fuzzy.status.success());
    let error = String::from_utf8_lossy(&fuzzy.stderr);
    assert!(
        error.contains("dragonSaberX") && error.contains("dragonSaberV1"),
        "{error}"
    );
}

#[cfg(unix)]
#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn mixed_selectors_report_same_size_sibling_corruption() {
    use std::{
        fs,
        os::unix::fs::{symlink, PermissionsExt},
        path::PathBuf,
    };

    let source = PathBuf::from(std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap())
        .canonicalize()
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let sibling = "track_village_R02.rho";
    // Preserve metadata size while making the archive directory unreadable.
    let replacement = fs::File::create_new(dir.path().join(sibling)).unwrap();
    replacement
        .set_len(fs::metadata(source.join(sibling)).unwrap().len())
        .unwrap();
    for entry in fs::read_dir(source).unwrap() {
        let entry = entry.unwrap();
        if entry.file_name() != sibling {
            symlink(entry.path(), dir.path().join(entry.file_name())).unwrap();
        }
    }
    fs::write(
        dir.path().join("race.yaml"),
        "region: cn\ndefaults:\n  kart: dragonSaberX\n  character: bazzi\n",
    )
    .unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_openkart"))
            .current_dir(dir.path())
            .env("CI", "1")
            .args(["--config", "race.yaml", "--client"])
            .arg(dir.path())
            .args([
                "--headless",
                "--records",
                "off",
                "--ticks",
                "1",
                "--track",
                "village_R01",
            ])
            .args(args)
            .output()
            .unwrap()
    };
    let compare = || {
        // A row override always requires the full catalog.
        let full = run(&["--kart-item-id", "1602"]);
        assert_eq!(full.status.code(), Some(1));
        assert!(String::from_utf8_lossy(&full.stderr).contains(sibling));
        let mixed = run(&[]);
        assert_eq!(mixed.status, full.status);
        assert_eq!(mixed.stderr, full.stderr);
    };
    compare();

    // Exercise open failure as well as directory validation. Privileged
    // processes may still read this file and repeat the corruption check.
    replacement
        .set_permissions(fs::Permissions::from_mode(0))
        .unwrap();
    compare();
}
