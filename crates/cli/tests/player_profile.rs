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
            "set",
            "player.json",
            "kart=vehicle",
            "character=driver",
            "skidMarkId=stripe",
        ],
        true,
    );
    let before = fs::read(&file).unwrap();
    invoke(&["profile", "set", "player.json"], false);
    assert!(invoke(
        &[
            "profile",
            "set",
            "player.json",
            "character=other",
            "--wrap",
            "synthetic",
        ],
        false,
    )
    .contains("missing-pack"));
    assert_eq!(fs::read(&file).unwrap(), before);
    invoke(
        &[
            "profile",
            "set",
            "player.json",
            "kart=other",
            "invalid=field",
        ],
        false,
    );
    invoke(&["profile", "init", "player.json"], false);
    assert_eq!(fs::read(&file).unwrap(), before);
    invoke(&["profile", "unset", "player.json", "character"], true);
    let profile: Value = serde_json::from_str(&invoke(&["profile", "show"], true)).unwrap();
    assert_eq!(profile["kart"], "vehicle");
    assert_eq!(profile["equipment"]["skidMarkId"], "stripe");
    assert!(profile.get("character").is_none());
    assert!(invoke(&["profile", "check"], false).contains("missing character"));
    assert!(invoke(&["run", "--headless", "--no-profile"], false).contains("missing-pack"));
    assert!(!root.join("ghosts").exists());
}
