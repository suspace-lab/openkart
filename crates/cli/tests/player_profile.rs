//! Process-level checks keep config, keyword mappings and ghost files isolated.
use serde_json::Value;
use std::{fs, process::Command};

#[test]
fn partial_profile_blocks_before_pack_discovery_and_edits_are_atomic() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let config = root.join("config.yaml");
    let file = root.join("player.json");
    fs::write(&config, "profile: player.json\nclient: missing-pack\n").unwrap();
    let invoke = |args: &[&str], success: bool| {
        let result = Command::new(env!("CARGO_BIN_EXE_openkart"))
            .env("OPENKART_CONFIG", &config)
            .env("OPENKART_GHOST_DIR", root.join("ghosts"))
            .current_dir(root)
            .args(args)
            .output()
            .unwrap();
        assert_eq!(result.status.success(), success, "{result:?}");
        String::from_utf8(if success {
            result.stdout
        } else {
            result.stderr
        })
        .unwrap()
    };
    invoke(&["profile", "init", "player.json"], true);
    assert!(invoke(&["run", "--headless"], false).contains("missing kart"));
    assert!(
        invoke(&["run", "--headless", "--kart", "vehicle"], false).contains("missing character")
    );
    invoke(
        &[
            "profile",
            "edit",
            "--profile",
            "player.json",
            "--set",
            r#"kart="vehicle""#,
            "--set",
            r#"character="driver""#,
            "--set",
            r#"equipment.skidMarkId="stripe""#,
        ],
        true,
    );
    let before = fs::read(&file).unwrap();
    invoke(
        &[
            "profile",
            "edit",
            "--profile",
            "player.json",
            "--set",
            r#"kart="other""#,
            "--set",
            "invalid=1",
        ],
        false,
    );
    invoke(&["profile", "init", "player.json"], false);
    assert_eq!(fs::read(&file).unwrap(), before);
    invoke(
        &[
            "profile",
            "edit",
            "--profile",
            "player.json",
            "--unset",
            "character",
        ],
        true,
    );
    let profile: Value = serde_json::from_str(&invoke(&["profile", "show"], true)).unwrap();
    assert_eq!(profile["kart"], "vehicle");
    assert_eq!(profile["equipment"]["skidMarkId"], "stripe");
    assert!(profile.get("character").is_none());
    assert!(invoke(&["check"], false).contains("missing character"));
    assert!(invoke(&["run", "--headless", "--no-profile"], false).contains("missing-pack"));
    assert!(!root.join("ghosts").exists());
}

#[test]
fn misplaced_and_empty_edits_fail_before_config_or_pack_access() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("invalid.yaml"), "[broken").unwrap();
    let before = r#"{ "format":"openkart.profile/1", "kart":"vehicle", "equipment":{} }"#;
    let file = root.join("file.json");
    fs::write(&file, before).unwrap();
    let invoke = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_openkart"))
            .env("OPENKART_CONFIG", root.join("invalid.yaml"))
            .env("OPENKART_GHOST_DIR", root.join("ghosts"))
            .current_dir(root)
            .args(args)
            .output()
            .unwrap()
    };
    for args in [
        &["--client", "missing", "list", "karts"][..],
        &["--profile", "other", "tune", "set", "--reset"],
        &["--track=run", "run"],
        &["--config", "a", "profile", "use", "--config=b", "--clear"],
        &["--track", "run", "run", "--track", "other"],
        &["--headless", "run", "--headless"],
        &["profile", "set", "file.json", "kart=vehicle"],
        &["profile", "unset", "file.json", "kart"],
        &["profile", "check"],
        &["profile", "decode", "token"],
        &["tune", "set", "--reset"],
        &["list", "skid-marks"],
        &["list", "exhausts"],
        &["list", "tail-lights"],
        &["list", "wraps"],
        &["list", "equipment", "color"],
    ] {
        let result = invoke(args);
        assert_eq!(result.status.code(), Some(2), "{args:?}: {result:?}");
        assert!(result.stdout.is_empty());
        assert!(!String::from_utf8_lossy(&result.stderr).contains("invalid.yaml"));
    }
    assert_eq!(fs::read_to_string(&file).unwrap(), before);
    assert_eq!(fs::read_dir(root).unwrap().count(), 2);
}

#[test]
fn profile_use_only_changes_the_reference_and_refuses_unsafe_yaml() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let config = root.join("settings").join("config.yaml");
    fs::create_dir(config.parent().unwrap()).unwrap();
    let profile = root.join("new # file.json");
    fs::write(&profile, r#"{"format":"openkart.profile/1"}"#).unwrap();
    let invoke = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_openkart"))
            .env("OPENKART_CONFIG", config.strip_prefix(root).unwrap())
            .env("OPENKART_GHOST_DIR", root.join("ghosts"))
            .current_dir(root)
            .args(["profile", "use"])
            .args(args)
            .output()
            .unwrap()
    };
    let choose = ["--profile", "new # file.json"];
    let original = "# retain\nclient: sample\nloadout:\n  default: {}\n# end\n";
    assert!(!invoke(&choose).status.success());
    assert!(!config.exists());
    fs::write(&config, original).unwrap();
    let preview = invoke(&["--profile", "new # file.json", "--dry-run"]);
    assert!(preview.status.success(), "{preview:?}");
    assert_eq!(fs::read_to_string(&config).unwrap(), original);
    assert_eq!(fs::read_dir(config.parent().unwrap()).unwrap().count(), 1);
    for args in [
        &[][..],
        &["--profile", "missing"],
        &["--clear", "--profile", "new # file.json"],
    ] {
        assert!(!invoke(args).status.success());
        assert_eq!(fs::read_to_string(&config).unwrap(), original);
    }
    let update = invoke(&choose);
    assert!(update.status.success(), "{update:?}");
    let after = fs::read_to_string(&config).unwrap();
    assert!(after.starts_with(original));
    let doc: serde_yaml::Value = serde_yaml::from_str(&after).unwrap();
    let resolved = std::path::Path::new(doc["profile"].as_str().unwrap());
    assert!(resolved.is_absolute());
    assert_eq!(
        resolved.canonicalize().unwrap(),
        profile.canonicalize().unwrap()
    );
    assert!(String::from_utf8(invoke(&choose).stdout)
        .unwrap()
        .contains("Unchanged"));
    assert!(invoke(&["--clear", "--dry-run"]).status.success());
    assert_eq!(fs::read_to_string(&config).unwrap(), after);
    assert!(invoke(&["--clear"]).status.success());
    assert_eq!(fs::read_to_string(&config).unwrap(), original);
    for text in [
        "profile: old\nprofile: duplicate",
        "profile: |\n  a\n",
        "client: &key pack\nprofile: *key",
        "{profile: old}",
        "client: pack\n---\nprofile: other",
        "profile: [",
        "'profile': quoted",
    ] {
        fs::write(&config, text).unwrap();
        let result = invoke(&choose);
        assert!(!result.status.success(), "{text}");
        assert!(String::from_utf8_lossy(&result.stderr).contains("manually"));
        assert_eq!(fs::read_to_string(&config).unwrap(), text);
    }
}
