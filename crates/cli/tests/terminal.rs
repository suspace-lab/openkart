//! Exercise the actual executable and its printed child commands.
use std::{
    io::Write,
    path::Path,
    process::{Command, Output, Stdio},
};

fn cached_trial(home: &Path) -> serde_json::Value {
    let file = std::fs::read_dir(home.join(".openkart/cache"))
        .unwrap()
        .flatten()
        .map(|e| e.path().join("time-trial.json"))
        .find(|p| p.exists())
        .unwrap();
    serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap()
}

fn invoke(home: &Path, args: &[&str], input: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_openkart"))
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env("OPENKART_CONFIG", home.join("session.yaml"))
        .env("OPENKART_GHOST_DIR", home.join("ghost"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

#[test]
fn missing_data_reports_the_command_first_and_cancel_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let data = home.join("user's pack");
    std::fs::create_dir_all(data.join("Data")).unwrap();
    std::fs::write(data.join("Data/aaa.pk"), b"fixture").unwrap();
    let output = invoke(home, &["play"], &format!("{}\nq\n", data.display()));
    let trace = String::from_utf8(output.stderr).unwrap();
    assert!(output.status.success(), "{trace}");
    let config = trace.find("config show").unwrap();
    let check = trace.find("run --dry-run --one-shot --client").unwrap();
    let error = trace.find("Missing ").unwrap();
    assert!(
        config < check && check < error && trace.contains("Try "),
        "{trace}"
    );
    assert!(output.stdout.is_empty());
    assert!(!home.join("session.yaml").exists());
    assert!(!home.join(".openkart/progress").exists());
    let direct = invoke(
        home,
        &["lesson", "play", "--client", data.to_str().unwrap()],
        "q\n",
    );
    let trace = String::from_utf8(direct.stderr).unwrap();
    assert!(!direct.status.success());
    assert!(trace.find("lesson --client").unwrap() < trace.find("Missing ").unwrap());
    assert!(trace.contains("--json") && !trace.contains("--content"));
}

#[test]
fn no_terminal_keeps_help_and_new_commands_are_read_only_by_default() {
    let dir = tempfile::tempdir().unwrap();
    let out = invoke(dir.path(), &[], "");
    let help = String::from_utf8(out.stderr).unwrap();
    assert!(help.contains("Usage:") && !help.contains("config show"));
    for bad in ["--dry-run", "--one-shot", "--headless"] {
        let out = invoke(dir.path(), &["run", "--remember", bad, "--client", "x"], "");
        assert!(!out.status.success());
        assert!(String::from_utf8(out.stderr)
            .unwrap()
            .contains("cannot be used"));
    }
    assert!(!dir.path().join(".openkart").exists());
}

#[test]
#[ignore = "requires OPENKART_TEST_P872_DATA"]
fn guided_menu_queries_and_launches_are_reproducible() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let data = std::env::var("OPENKART_TEST_P872_DATA").unwrap();
    let config = home.join("driver one.yaml");
    let flags = ["--config", config.to_str().unwrap(), "play"];
    let out = invoke(
        home,
        &flags,
        &format!(
            "“{data}”\nmaybe\nyes\n１\n１\n高速公路\nvillage_R01\nc\nb\n5\n5\nb\n3\n1\n4\nq\nq\n"
        ),
    );
    let trace = String::from_utf8(out.stderr).unwrap();
    assert!(out.status.success() && config.exists(), "{trace}");
    let mut next = trace.as_str();
    for item in [
        "config show",
        "run --dry-run --one-shot",
        "Enter y or n",
        "config init --client",
        "list tracks --json",
        "城镇高速公路",
        "--track village_R01 --dry-run",
        "progress --client",
        "progress --story-only --json",
        "run --story list --client",
        "run --story list:Castle_Episode4",
        "multiplayer history",
    ] {
        next = next
            .split_once(item)
            .unwrap_or_else(|| panic!("Missing {item} in {trace}"))
            .1;
    }
    assert!(String::from_utf8(out.stdout)
        .unwrap()
        .contains("Recorded courses passed"));
    let out = invoke(
        home,
        &[
            "--config",
            config.to_str().unwrap(),
            "run",
            "--story=play",
            "--headless",
            "--ticks",
            "1",
        ],
        "1\n1\n",
    );
    let trace = String::from_utf8(out.stderr).unwrap();
    assert!(out.status.success(), "{trace}");
    assert!(
        trace.contains("--story=Castle_Episode4:1 --headless --ticks 1"),
        "{trace}"
    );
    assert!(String::from_utf8(out.stdout)
        .unwrap()
        .contains("Castle_Episode4:1"));
    assert!(!home.join(".openkart/progress").exists());
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn menu_uses_catalog_search_and_keeps_the_resolved_preview_visible() {
    let root = tempfile::tempdir().unwrap();
    let data = std::env::var("OPENKART_TEST_P3563_DATA").unwrap();
    let inputs=format!("\"{data}\"\nn\n1\n1\n城镇高速公路\nvillage_R01\n2\n棉花糖9\ncotton_9th\n3\n皮蛋\ndao\nc\nb\nq\n");
    let result = invoke(root.path(), &["play"], &inputs);
    let log = String::from_utf8(result.stderr).unwrap();
    assert!(
        result.status.success() && !log.contains("invalid selection"),
        "{log}"
    );
    for (query, item) in [
        ("城镇高速公路", "village_R01"),
        ("棉花糖9", "cotton_9th"),
        ("皮蛋", "dao"),
    ] {
        let (_, tail) = log.split_once(&format!("--search={query}")).unwrap();
        assert!(tail.contains(item));
    }
    assert!(log.contains("--track village_R01 --kart cotton_9th --character dao --dry-run"));
    let (_, tail) = log.split_once("Resolved race settings").unwrap();
    assert!(!tail.contains("沿用默认 / default") && !tail.contains("Current choices"));
    assert!(!root.path().join("session.yaml").exists());
}

#[test]
#[ignore = "requires OPENKART_TEST_P872_DATA"]
fn filtered_mission_rejects_hidden_step_and_launches_visible_id() {
    let root = tempfile::tempdir().unwrap();
    let data = std::env::var("OPENKART_TEST_P872_DATA").unwrap();
    let out = invoke(
        root.path(),
        &[
            "run",
            "--client",
            &data,
            "--story",
            "play",
            "--headless",
            "--ticks",
            "1",
        ],
        "Castle_Episode4\n失踪\n1\n2\n",
    );
    let trace = String::from_utf8(out.stderr).unwrap();
    assert!(
        out.status.success() && trace.contains("Outside current results"),
        "{trace}"
    );
    let result: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(result["story"]["mission"], "Castle_Episode4:2");
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn cancelling_or_failing_join_does_not_enable_next_round() {
    let root = tempfile::tempdir().unwrap();
    let data = std::env::var("OPENKART_TEST_P3563_DATA").unwrap();
    let bad = root.path().join("missing invite.json");
    let input = format!(
        "4\n6\n\nvillage_R01\n\nb\n4\n4\n4\n6\n\nvillage_R01\n\n'{}'\n{}\n4\n4\nq\n",
        bad.display(),
        "0".repeat(64)
    );
    let out = invoke(root.path(), &["play", "--client", &data], &input);
    let trace = String::from_utf8(out.stderr).unwrap();
    assert!(out.status.success(), "{trace}");
    assert_eq!(trace.matches("Host or join first").count(), 2, "{trace}");
    assert_eq!(trace.matches("--connect ").count(), 1);
    assert!(
        trace.contains("Check invitation file (--invite)") && trace.contains("missing invite.json")
    );
    assert!(trace.find("--connect ").unwrap() < trace.find("Check invitation file").unwrap());
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn menu_numbers_follow_api_offsets_and_search_keeps_the_original_number() {
    let root = tempfile::tempdir().unwrap();
    let data = std::env::var("OPENKART_TEST_P3563_DATA").unwrap();
    let home = root.path();
    let catalog = |args: &[&str]| {
        let mut words = vec![
            "api", "catalog", "list", "--client", &data, "--region", "cn",
        ];
        words.extend_from_slice(args);
        let out = invoke(home, &words, "");
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap()
    };
    let mut input = String::from("1\n");
    let mut expected = String::new();
    let mut characters = Vec::new();
    for (choice, kind, number, flag) in [
        ("1", "tracks", 410, "--track"),
        ("2", "karts", 345, "--kart"),
        ("3", "characters", 81, "--character"),
    ] {
        let page = catalog(&[
            "--kind",
            kind,
            "--limit",
            "1",
            "--offset",
            &(number - 1).to_string(),
        ]);
        let id = page["items"][0]["id"].as_str().unwrap();
        let out = invoke(
            home,
            &["list", kind, "--json", "--region", "cn", "--client", &data],
            "",
        );
        let items: Vec<serde_json::Value> = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(items[number - 1]["id"], id);
        if kind == "characters" {
            characters = items;
        }
        input.push_str(&format!("{choice}\n{number}\n"));
        expected.push_str(&format!("{flag} {id} "));
    }
    let page = catalog(&["--kind", "characters", "--search", "皮蛋", "--limit", "10"]);
    input.push_str("c\n3\n皮蛋\nb\nb\nq\n");
    let out = invoke(home, &["play", "--client", &data], &input);
    let trace = String::from_utf8(out.stderr).unwrap();
    assert!(out.status.success() && out.stdout.is_empty(), "{trace}");
    assert!(trace.contains(&format!("{expected}--dry-run")), "{trace}");
    assert!(trace.contains("Resolved race settings"), "{trace}");
    let (_, hits) = trace.split_once("--search=皮蛋").unwrap();
    let mut rows = hits.lines().skip(1);
    assert_eq!(page["items"].as_array().unwrap().len(), 10);
    for item in page["items"].as_array().unwrap() {
        let line = rows.next().unwrap();
        let mut columns = line.split_whitespace();
        let index = columns
            .next()
            .unwrap()
            .trim_end_matches('.')
            .parse::<usize>()
            .unwrap();
        assert_eq!(columns.next(), item["id"].as_str(), "{line}");
        assert_eq!(characters[index - 1]["id"], item["id"], "{line}");
    }
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA and Python 3.9+"]
fn developer_example_follows_pages_and_matches_player_preflight() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path();
    let data = std::env::var("OPENKART_TEST_P3563_DATA").unwrap();
    let out = Command::new(if cfg!(windows) { "python" } else { "python3" })
        .args([
            "-B",
            "../../examples/catalog_race.py",
            "--binary",
            env!("CARGO_BIN_EXE_openkart"),
            "--client",
            &data,
            "--region",
            "cn",
            "--track",
            "village_R01",
            "--kart",
            "cotton4",
            "--character",
            "皮蛋",
        ])
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env("OPENKART_CONFIG", home.join("missing.yaml"))
        .env("OPENKART_GHOST_DIR", home.join("records"))
        .env("PYTHONUTF8", "1")
        .output()
        .unwrap();
    let trace = String::from_utf8(out.stderr).unwrap();
    assert!(out.status.success(), "{trace}");
    assert!(
        trace.contains("--offset 20") || trace.contains("'--offset' '20'"),
        "{trace}"
    );
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["result"]["hostCalls"], 300);
    assert_eq!(report["result"]["records"], "off");
    let api = &report["resolved"];
    let out = invoke(
        home,
        &[
            "run",
            "--dry-run",
            "--client",
            &data,
            "--region",
            "cn",
            "--track",
            "village_R01",
            "--kart",
            "cotton4",
            "--character",
            "dao",
        ],
        "",
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let preview: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let race = &preview["race"];
    assert_eq!(api["trackId"], race["track"]);
    assert_eq!(api["kartId"], race["profile"]["kart"]);
    assert_eq!(api["characterId"], race["profile"]["character"]);
    for key in ["region", "mode", "laps", "speed"] {
        assert_eq!(api[key], race[key], "{key}");
    }
    assert!(!home.join("records").exists());
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn p3563_browsing_follows_the_track_tabs_and_item_dictionary() {
    let root = tempfile::tempdir().unwrap();
    let data = std::env::var("OPENKART_TEST_P3563_DATA").unwrap();
    // These include non-monotonic pairs from the localized track list and
    // balloon dictionary. Neither ID sort nor reversing it can reproduce them.
    for (kind, expected) in [
        (
            "tracks",
            &["tomb_F01", "tomb_I01", "tomb_I10", "tomb_I02"][..],
        ),
        ("karts", &["magmaXUN", "rabbit2XUN"][..]),
        ("characters", &["lora", "elizabeth"][..]),
        ("equipment", &["1493", "1492", "1490", "1491"][..]),
    ] {
        for api in [false, true] {
            let mut args = if api {
                vec!["api", "catalog", "list", "--kind", kind]
            } else {
                vec!["list", kind, "--json"]
            };
            args.extend(["--client", &data, "--region", "cn"]);
            if kind == "equipment" {
                args.extend(["--category", "balloon"]);
            }
            let output = invoke(root.path(), &args, "");
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            let result: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
            let rows = if api { &result["items"] } else { &result };
            let ids: Vec<_> = rows
                .as_array()
                .unwrap()
                .iter()
                .take(expected.len())
                .map(|row| row["id"].as_str().unwrap())
                .collect();
            assert_eq!(ids, expected, "{args:?}");
        }
    }
}

#[test]
fn code_join_retries_without_echoing_input_or_requesting_a_track() {
    let home = tempfile::tempdir().unwrap();
    let data = home.path().join("Data");
    std::fs::create_dir(&data).unwrap();
    std::fs::write(data.join("aaa.pk"), b"fixture").unwrap();
    let out = invoke(
        home.path(),
        &["play", "--client", data.to_str().unwrap()],
        "4\n3\nOK1-malformed-private-value\nb\nb\nq\n",
    );
    let log = String::from_utf8(out.stderr).unwrap();
    assert!(out.status.success());
    assert_eq!(log.matches("Paste room code").count(), 2);
    assert!(log.contains("Invalid or expired room code"));
    assert!(!log.contains("malformed-private-value"));
    assert!(!log.contains("list tracks") && !log.contains("--connect "));
    assert!(out.stdout.is_empty());
}

#[cfg(unix)]
#[test]
fn bare_terminal_restores_input_and_keeps_setup_optional() {
    let home = tempfile::tempdir().unwrap();
    let mut test = Command::new("python3");
    test.current_dir(home.path()).args([
        "-c",
        include_str!("support/play_menu.py"),
        env!("CARGO_BIN_EXE_openkart"),
    ]);
    if let Some(data) = std::env::var_os("OPENKART_TEST_P3563_DATA") {
        test.arg(std::fs::canonicalize(data).unwrap());
    }
    let output = test.output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn trial_remembers_each_edit_without_a_profile_or_save_action() {
    let root = tempfile::tempdir().unwrap();
    let data = std::env::var("OPENKART_TEST_P3563_DATA").unwrap();
    let menu = |input| {
        let out = invoke(root.path(), &["play", "--client", &data], input);
        let trace = String::from_utf8(out.stderr).unwrap();
        assert!(out.status.success(), "{trace}");
        trace
    };
    let saved = menu("1\n5\n4\n7\n2\nb\nq\n");
    assert!(
        !saved.contains("保存为默认") && !saved.contains("Save as default"),
        "{saved}"
    );
    assert!(!root.path().join("session.player.json").exists());
    assert!(!root.path().join("session.yaml").exists());
    assert_eq!(
        cached_trial(root.path()),
        serde_json::json!({"laps":4,"ghost":true})
    );
    assert!(menu("1\nc\nb\nq\n").contains("--ghost best --laps 4 --dry-run"));
    let disabled = menu("1\n7\n1\nc\nb\nq\n");
    assert!(
        disabled.contains("--ghost off --laps 4 --dry-run"),
        "{disabled}"
    );
    let changed = menu("1\n5\n2\nb\n1\n4\ninvalid-speed\nb\nq\n");
    assert!(
        changed.contains("invalid-speed") && !changed.contains("profile edit"),
        "{changed}"
    );
    let loaded = menu("1\nc\nb\nq\n");
    assert!(
        loaded.contains("--ghost off --laps 2 --dry-run")
            && loaded.contains("Resolved race settings"),
        "{loaded}"
    );
    menu("1\n4\nauto\n7\n0\nb\nq\n");
    assert_eq!(
        cached_trial(root.path()),
        serde_json::json!({"laps":2,"speed":"auto"})
    );
    menu("1\n0\nb\nq\n");
    assert_eq!(cached_trial(root.path()), serde_json::json!({}));
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn saving_free_race_updates_profile_gear_and_keeps_other_slots() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path();
    let data = std::env::var("OPENKART_TEST_P3563_DATA").unwrap();
    std::fs::write(home.join("session.yaml"), "profile: player.json\n").unwrap();
    let profile = home.join("player.json");
    let initial = r#"{"format":"openkart.profile/1","nickname":"player","kart":"waveX","character":"brodi","equipment":{"balloonId":1}}"#;
    std::fs::write(&profile, initial).unwrap();
    let play = |input| {
        let out = invoke(home, &["play", "--client", &data], input);
        let trace = String::from_utf8(out.stderr).unwrap();
        assert!(
            out.status.success() && !trace.contains("openkart:"),
            "{trace}"
        );
        trace
    };
    let trace = play("1\n6\n1\n黄金沙痕\n1\n2\n1\n9\n1\nb\nc\nb\nq\n");
    assert!(trace.contains("Equipment saved to profile"), "{trace}");
    assert!(
        !trace.contains("修改昵称") && trace.contains("Resolved race settings"),
        "{trace}"
    );
    let preset: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&profile).unwrap()).unwrap();
    assert_eq!(preset["equipment"]["skidMarkId"], 57);
    assert!(!home.join("player.json.garage.json").exists());
    assert_eq!(preset["equipment"]["goggleId"], 258);
    assert!(preset.get("freeRace").is_none());
    assert!(!home.join(".openkart/cache").exists());
    let trace = play("4\n7\ncotton4\n8\ndao\n9\n-2\n12\n6\n13\n8\n14\n5\nb\nb\nq\n");
    assert!(!trace.contains("修改昵称"), "{trace}");
    assert!(trace.contains("Equipment saved to profile"), "{trace}");
    let updated: serde_json::Value =
        serde_json::from_slice(&std::fs::read(profile).unwrap()).unwrap();
    assert_eq!(updated["nickname"], "player");
    assert_eq!(updated["kart"], "cotton4");
    assert_eq!(updated["character"], "dao");
    assert_eq!(
        updated["equipment"],
        serde_json::json!({"skidMarkId":57,"balloonId":1,"petId":200,"ridColorId":6,"specialKitId":8,"rpLucciBonusId":5})
    );
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn garage_saves_one_slot_at_a_time_and_resets_only_vehicle_fields_on_swap() {
    let home = tempfile::tempdir().unwrap();
    let data = std::env::var("OPENKART_TEST_P3563_DATA").unwrap();
    let run = |input: &str| {
        let out = invoke(home.path(), &["play", "--client", &data], input);
        let log = String::from_utf8(out.stderr).unwrap();
        assert!(
            out.status.success()
                && !log.contains("exit status")
                && !log.contains("Switch kart")
                && !log.contains("确认换车")
                && !log.contains("invalid selection"),
            "{log}"
        );
        log
    };
    let path = home.path().join("session.player.json");
    let read =
        || serde_json::from_slice::<serde_json::Value>(&std::fs::read(&path).unwrap()).unwrap();
    let log = run("6\nGstormXUN\ny\ndao\n1\ntop\n1\nengine\n1\n2\n2\nc\nb\nq\n");
    assert!(log.contains("Resolved race settings"), "{log}");
    // Paint and skid marks are cabin gear across swaps and garage resets.
    let mut player = read();
    let personal = serde_json::json!({"colorId":1,"skidMarkId":57});
    player["equipment"] = personal.clone();
    std::fs::write(&path, player.to_string()).unwrap();
    let saved = read();
    let file = home.path().join("session.player.json.garage.json");
    let archive =
        || serde_json::from_slice::<serde_json::Value>(&std::fs::read(&file).unwrap()).unwrap();
    let initial_archive = archive();
    let eq = &initial_archive["GstormXUN"]["equipment"];
    assert_eq!(saved["equipment"], personal);
    assert_eq!(eq["xunParts"]["wheel"], 30, "{log}");
    assert!(eq["xunParts"]["engine"].is_null());
    assert_eq!(eq["xunProgression"]["level"], 1);
    assert!(eq.get("colorId").is_none());
    let log = run("6\n\nb\nq\n");
    assert!(
        log.contains("Profile kart") && log.contains("Wheels  #30"),
        "{log}"
    );
    assert_eq!(read(), saved);
    let log = run("1\n2\ncotton_9th\nc\nb\nq\n");
    assert!(log.contains("Resolved race settings"), "{log}");
    assert_eq!(read()["kart"], "cotton_9th");
    assert_eq!(archive(), initial_archive);
    run("1\n2\nGstormXUN\nb\nq\n");
    assert_eq!(read()["kart"], "GstormXUN");
    let log = run("6\ncotton_9th\nc\nb\nq\n");
    let swapped = read();
    assert_eq!(swapped["kart"], "cotton_9th", "{log}");
    assert_eq!(swapped["character"], "dao");
    // The menu explicitly pins a row. Stock cars have no garage entry to hold it.
    let mut stock = personal.clone();
    stock["kartItemId"] = serde_json::json!(849);
    assert_eq!(swapped["equipment"], stock);
    assert!(log.contains("Resolved race settings"), "{log}");
    assert_eq!(archive().as_object().unwrap().len(), 1);
    assert_eq!(archive(), initial_archive);
    let log = run("5\n2\nGstormXUN\nb\nq\n");
    assert_eq!(read()["kart"], "GstormXUN", "{log}");
    assert_eq!(read()["equipment"], personal);
    assert_eq!(archive(), initial_archive);
    let log = run("6\n\nb\nq\n");
    assert!(log.contains("Wheels  #30"), "{log}");
    run("6\n\n0\ny\nb\nq\n");
    assert_eq!(archive(), serde_json::json!({}));
    stock["kartItemId"] = eq["kartItemId"].clone();
    assert_eq!(read()["equipment"], stock);
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn story_menu_inherits_only_the_saved_driver_for_a_fixed_kart() {
    let root = tempfile::tempdir().unwrap();
    let data = std::env::var("OPENKART_TEST_P3563_DATA").unwrap();
    let home = root.path();
    std::fs::write(home.join("session.yaml"), "profile: player.json\n").unwrap();
    let profile = home.join("player.json");
    let initial = r#"{"format":"openkart.profile/1","kart":"cotton_9th","character":"dao"}"#;
    std::fs::write(&profile, initial).unwrap();
    let saved = invoke(home, &["play", "--client", &data], "1\n3\nbrodi\nb\nq\n");
    assert!(
        saved.status.success() && !String::from_utf8_lossy(&saved.stderr).contains("openkart:"),
        "{}",
        String::from_utf8_lossy(&saved.stderr)
    );
    let story = invoke(
        home,
        &[
            "run",
            "--client",
            &data,
            "--story",
            "play",
            "--headless",
            "--ticks",
            "1",
        ],
        "extra1\n11\n",
    );
    let trace = String::from_utf8_lossy(&story.stderr);
    assert!(story.status.success(), "{trace}");
    let result: serde_json::Value = serde_json::from_slice(&story.stdout).expect(&trace);
    assert_eq!(result["story"]["mission"], "extra1:11");
    assert_eq!(result["kart_item_id"], 8);
    assert_eq!(result["character"], "brodi");
    let account: serde_json::Value =
        serde_json::from_slice(&std::fs::read(profile).unwrap()).unwrap();
    assert_eq!(account["character"], "brodi");
    assert_eq!(account["kart"], "cotton_9th");
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn room_edits_the_same_profile_and_keeps_progress() {
    let root = tempfile::tempdir().unwrap();
    let data = std::env::var("OPENKART_TEST_P3563_DATA").unwrap();
    let home = root.path();
    let path = home.join("player.json");
    std::fs::write(home.join("session.yaml"), "profile: player.json\n").unwrap();
    let initial = serde_json::json!({"format":"openkart.profile/1","kart":"cotton_9th","character":"dao","equipment":{"balloonId":1,"goggleId":258},"progress":{"old":{"story":{"last":"extra1:11","passed":["extra1:11"]},"lessons":{"exams":{},"school":{"1":800},"license_grade":null}}}});
    std::fs::write(&path, initial.to_string()).unwrap();
    let run = |args: &str| {
        let out = invoke(home, &["play", "--client", &data], args);
        let log = String::from_utf8_lossy(&out.stderr);
        assert!(
            out.status.success() && !log.contains("openkart:") && !log.contains("exit status"),
            "{log}"
        );
        serde_json::from_slice::<serde_json::Value>(&std::fs::read(&path).unwrap()).unwrap()
    };
    let saved=run("5\n1\n青柠\n2\nwaveX\n3\nbrodi\n4\n-2\n12\n6\nb\nb\n1\n1\nvillage_R01\n4\ns1\n5\n4\n7\n1\n6\nb\nb\nq\n");
    assert_eq!(saved["nickname"], "青柠");
    assert_eq!(saved["kart"], "waveX");
    assert_eq!(saved["character"], "brodi");
    assert_eq!(
        saved["equipment"],
        serde_json::json!({"balloonId":1,"ridColorId":6})
    );
    assert_eq!(
        cached_trial(home),
        serde_json::json!({"track":"village_R01","speed":"s1","laps":4,"ghost":false})
    );
    assert!(saved.get("freeRace").is_none());
    assert!(saved["progress"]["old"]["story"].get("last").is_none());
    assert_eq!(
        saved["progress"]["old"]["story"]["passed"],
        initial["progress"]["old"]["story"]["passed"]
    );
    assert_eq!(
        saved["progress"]["old"]["lessons"],
        initial["progress"]["old"]["lessons"]
    );
    assert_eq!(run("7\n1\n5\n5\nb\n1\nc\nb\nq\n"), saved);
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn clearing_local_cache_keeps_account_progress_and_garage() {
    use serde_json::{json, Value};
    use sha2::{Digest, Sha256};
    use std::fs;
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let data = std::env::var("OPENKART_TEST_P3563_DATA").unwrap();
    let pack = format!(
        "{:x}",
        Sha256::digest(fs::read(Path::new(&data).join("aaa.pk")).unwrap())
    );
    let profile = home.join("session.player.json");
    let garage = home.join("session.player.json.garage.json");
    let config = home.join("session.yaml");
    let yaml = "profile: session.player.json\n";
    fs::write(&config, yaml).unwrap();
    let old = json!({"format":"openkart.profile/1","nickname":"Kai","kart":"GstormXUN","character":"brodi",
        "equipment":{"kartItemId":1602,"xunParts":{"engine":30},"colorId":1,"skidMarkId":57},
        "freeRace":{"track":"village_R01","speed":"standard","laps":4,"ghost":true},
        "progress":{&pack:{"story":{"last":"extra1:11","passed":["chapter1:1"]},
        "lessons":{"exams":{},"school":{"1":800},"license_grade":null}}}});
    fs::write(&profile, old.to_string()).unwrap();
    let open = || {
        assert!(invoke(home, &["play", "--client", &data], "q\n")
            .status
            .success())
    };
    let history = || {
        let out = invoke(
            home,
            &["progress", "--client", &data, "--story-only", "--json"],
            "",
        );
        assert!(out.status.success(), "{out:?}");
        serde_json::from_slice::<Value>(&out.stdout).unwrap()
    };
    open();
    assert_eq!(history()["last"], "extra1:11");
    assert_eq!(cached_trial(home), old["freeRace"]);
    let saved = fs::read(&profile).unwrap();
    let clean: Value = serde_json::from_slice(&saved).unwrap();
    assert!(clean.get("freeRace").is_none());
    assert!(clean["progress"][&pack]["story"].get("last").is_none());
    assert_eq!(clean["progress"][&pack]["lessons"]["school"]["1"], 800);
    assert_eq!(clean["equipment"], json!({"colorId":1,"skidMarkId":57}));
    let build = fs::read(&garage).unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&build).unwrap()["GstormXUN"]["equipment"]["xunParts"]
            ["engine"],
        30
    );
    fs::rename(home.join(".openkart/cache"), home.join("discarded-cache")).unwrap();
    open();
    assert_eq!(history(), json!({"last":null,"passed":["chapter1:1"]}));
    assert!(!home.join(".openkart/cache").exists());
    assert_eq!(fs::read(&profile).unwrap(), saved);
    assert_eq!(fs::read(&garage).unwrap(), build);
    assert_eq!(fs::read_to_string(config).unwrap(), yaml);
}

#[test]
#[ignore = "requires OPENKART_TEST_P872_DATA and OPENKART_TEST_P3563_DATA"]
fn engine_filters_resolve_early_models_with_and_without_grades() {
    let root = tempfile::tempdir().unwrap();
    for pack in ["OPENKART_TEST_P872_DATA", "OPENKART_TEST_P3563_DATA"] {
        let data = std::env::var(pack).unwrap();
        let out = invoke(
            root.path(),
            &[
                "list",
                "karts",
                "--client",
                &data,
                "--region",
                "cn",
                "--menu-data",
                "--json",
            ],
            "",
        );
        assert!(out.status.success(), "{out:?}");
        let rows: Vec<serde_json::Value> = serde_json::from_slice(&out.stdout).unwrap();
        for row in &rows {
            let tags = row["tags"].as_array().unwrap();
            for axis in ["mode", "series", "engine"] {
                let values: Vec<_> = tags.iter().filter(|tag| tag[0] == axis).collect();
                assert_eq!(values.len(), 1, "{pack} {axis} {row}");
                assert!(!values[0][1].as_str().unwrap().is_empty());
            }
        }
        let engine = |id: &str| {
            let row = rows.iter().find(|r| r["id"] == id).unwrap();
            row["tags"]
                .as_array()
                .unwrap()
                .iter()
                .find(|tag| tag[0] == "engine")
                .and_then(|tag| tag[1].as_str())
        };
        for (id, expected) in [
            ("burst1", "C1"),
            ("octopus1", "E2"),
            ("panda1", "G3"),
            ("cotton4", "R4"),
            ("saber5", "PRO"),
        ] {
            assert_eq!(engine(id), Some(expected), "{pack} {id}");
        }
        assert_ne!(engine("cotton7"), Some("9"));
        assert_ne!(engine("miniCooper8"), Some("X"));
        if pack == "OPENKART_TEST_P3563_DATA" {
            assert_eq!(engine("GstormXUN"), Some("迅"));
            assert_eq!(engine("cotton_9th"), Some("9"));
            assert_eq!(engine("cotton30"), Some("New"));
        }
    }
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn garage_allocates_refunds_and_preserves_performance_points() {
    use serde_json::{json, Value};
    let root = tempfile::tempdir().unwrap();
    let home = root.path();
    let data = std::env::var("OPENKART_TEST_P3563_DATA").unwrap();
    std::fs::write(home.join("session.yaml"), "profile: player.json\n").unwrap();
    std::fs::write(
        home.join("player.json"),
        json!({"format":"openkart.profile/1","kart":"GstormXUN","character":"dao"}).to_string(),
    )
    .unwrap();
    let file = home.join("player.json.garage.json");
    let run = |keys: &str| {
        let out = invoke(
            home,
            &["play", "--client", &data],
            &format!("6\n\n{keys}b\nq\n"),
        );
        let log = String::from_utf8_lossy(&out.stderr);
        assert!(
            out.status.success()
                && !log.contains("openkart:")
                && !log.contains("invalid selection"),
            "{log}"
        );
        let cars: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        (
            cars["GstormXUN"]["equipment"]["xunProgression"].clone(),
            log.into_owned(),
        )
    };
    let (first, log) = run("2\n6\n4\n1\n5\n4\n3\n5\n4\n4\n5\nn\n");
    assert!(log.contains("10/15"), "{log}");
    assert_eq!(first["research"], 1);
    assert_eq!(first["skills"][2]["id"], 0);
    let (full, log) = run("4\n4\n5\ny\n");
    assert!(log.contains("15/15"), "{log}");
    assert_eq!(
        full,
        json!({"level":5,"research":2,"skills":[{"id":1,"points":5},{"id":3,"points":5},{"id":4,"points":5}]})
    );
    let (unchanged, log) = run("4\n2\nb\n2\n1\nb\n");
    assert!(
        log.contains("Remove one") && log.contains("Reduce allocated"),
        "{log}"
    );
    assert_eq!(unchanged, full);
    let (removed, _) = run("4\n3\n1\n");
    assert_eq!(removed["skills"][1], json!({"id":0,"points":0}));
    assert_eq!(removed["skills"][2], full["skills"][2]);
    let (replaced, _) = run("4\n7\n5\ny\n");
    assert_eq!(replaced["research"], 4);
    assert_eq!(replaced["skills"][1], json!({"id":7,"points":5}));
    assert_eq!(replaced["skills"][0], full["skills"][0]);
    assert_eq!(replaced["skills"][2], full["skills"][2]);
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn garage_edits_preserve_parked_slots_and_selected_row() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let data = std::env::var("OPENKART_TEST_P3563_DATA").unwrap();
    let player = home.join("player.json");
    let garage = home.join("player.json.garage.json");
    std::fs::write(home.join("session.yaml"), "profile: player.json\n").unwrap();
    let play = |input| {
        let out = invoke(home, &["play", "--client", &data], input);
        let log = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success() && !log.contains("openkart:"), "{log}");
        serde_json::from_slice::<serde_json::Value>(&std::fs::read(&garage).unwrap()).unwrap()
    };
    std::fs::write(
        &player,
        r#"{"format":"openkart.profile/1","character":"dao"}"#,
    )
    .unwrap();
    std::fs::write(
        &garage,
        r#"{"GstormXUN":{"equipment":{"kartItemId":1602,"xunParts":{"engine":30,"wheel":30}}}}"#,
    )
    .unwrap();
    let saved = play("6\nGstormXUN\n1\nengine\n1\nb\nq\n");
    let parts = &saved["GstormXUN"]["equipment"]["xunParts"];
    assert_eq!(parts["wheel"], 30);
    assert!(parts["engine"].is_null());
    std::fs::write(&player,r#"{"format":"openkart.profile/1","character":"dao","kart":"cottonXUN_20year","equipment":{"kartItemId":1604}}"#).unwrap();
    let saved = play("6\ncottonXUN_20year\n2\n2\nb\nq\n");
    assert_eq!(saved["cottonXUN_20year"]["equipment"]["kartItemId"], 1604);
    assert_eq!(
        saved["cottonXUN_20year"]["equipment"]["xunProgression"]["level"],
        1
    );
    std::fs::write(&player,r#"{"format":"openkart.profile/1","character":"dao","equipment":{"kartItemId":1602,"xunParts":{"wheel":30}}}"#).unwrap();
    std::fs::write(&garage, "{}").unwrap();
    let saved = play("6\nGstormXUN\n2\n2\nb\nq\n");
    assert_eq!(saved.as_object().unwrap().len(), 1);
    let equipment = &saved["GstormXUN"]["equipment"];
    assert_eq!(equipment["xunParts"]["wheel"], 30);
    assert_eq!(equipment["xunProgression"]["level"], 1);
    std::fs::write(&player,r#"{"format":"openkart.profile/1","character":"dao","kart":"Gstorm 迅","equipment":{"kartItemId":1602,"xunParts":{"wheel":30}}}"#).unwrap();
    std::fs::write(&garage, "{}").unwrap();
    let saved = play("5\n2\nGstormXUN\n2\nwaveX\n2\nGstormXUN\nb\nq\n");
    assert_eq!(saved.as_object().unwrap().len(), 1);
    assert_eq!(saved["GstormXUN"]["equipment"]["xunParts"]["wheel"], 30);
    let player: serde_json::Value =
        serde_json::from_slice(&std::fs::read(player).unwrap()).unwrap();
    assert_eq!(player["kart"], "GstormXUN");
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn cabin_can_remove_missing_and_named_items_without_touching_the_kart() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let data = std::env::var("OPENKART_TEST_P3563_DATA").unwrap();
    let player = home.join("player.json");
    std::fs::write(home.join("session.yaml"), "profile: player.json\n").unwrap();
    std::fs::write(&player,r#"{"format":"openkart.profile/1","character":"dao","kart":"GstormXUN","equipment":{"balloonId":65534,"goggleId":"258","petId":"old pet","xunParts":{"wheel":30}}}"#).unwrap();
    let out = invoke(
        home,
        &["play", "--client", &data],
        "5\n4\n-6\n0\ny\nb\nb\nq\n",
    );
    let log = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success()
            && log.contains("goggle:258")
            && log.contains("pet:old pet")
            && !log.contains("openkart:"),
        "{log}"
    );
    let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(player).unwrap()).unwrap();
    assert_eq!(saved["equipment"], serde_json::json!({}));
    let garage: serde_json::Value =
        serde_json::from_slice(&std::fs::read(home.join("player.json.garage.json")).unwrap())
            .unwrap();
    assert_eq!(garage["GstormXUN"]["equipment"]["xunParts"]["wheel"], 30);
}

#[test]
fn compat_v54_history_and_v60_resume_are_isolated_by_profile() {
    use serde_json::{json, Value};
    use sha2::{Digest, Sha256};
    use std::fs;
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let config = home.join("session.yaml");
    let a = home.join("a.json");
    let b = home.join("b.json");
    fs::write(&config, "profile: a.json\n").unwrap();
    fs::write(home.join("aaa.pk"), "fixture").unwrap();
    let pack = Sha256::digest(b"fixture");
    // v5.4 keyed history by the profile (or guest config) and pack.
    for (file, mission) in [(Some(&b), "chapter1:1"), (None, "chapter1:2")] {
        let mut key = Sha256::new();
        key.update([u8::from(file.is_some())]);
        key.update(file.unwrap_or(&config).as_os_str().as_encoded_bytes());
        key.update(pack);
        let old = home
            .join(".openkart/progress")
            .join(format!("{:x}", key.finalize()));
        fs::create_dir_all(&old).unwrap();
        fs::write(
            old.join("story-v1.json"),
            json!({"last":mission,"passed":[mission]}).to_string(),
        )
        .unwrap();
    }
    fs::write(&a,json!({"format":"openkart.profile/1","progress":{format!("{pack:x}"):{"story":{"last":"extra1:11","passed":[]},"lessons":{"exams":{},"school":{}}}}}).to_string()).unwrap();
    fs::write(&b, r#"{"format":"openkart.profile/1"}"#).unwrap();
    let data = home.to_str().unwrap();
    let play = invoke(home, &["play", "--client", data], "q\n");
    assert!(play.status.success(), "{play:?}");
    let cache = fs::read_dir(home.join(".openkart/cache"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    fs::write(cache.join("last-story.json"), r#""unknown:99""#).unwrap();
    let history = |args: &[&str]| {
        let mut flags = vec!["progress", "--client", data, "--story-only", "--json"];
        flags.extend_from_slice(args);
        let out = invoke(home, &flags, "");
        assert!(out.status.success(), "{out:?}");
        serde_json::from_slice::<Value>(&out.stdout).unwrap()
    };
    assert_eq!(history(&[])["last"], "extra1:11");
    assert_eq!(
        history(&["--profile", b.to_str().unwrap()])["last"],
        "chapter1:1"
    );
    assert_eq!(history(&["--no-profile"])["last"], "chapter1:2");
    assert!(
        serde_json::from_slice::<Value>(&fs::read(a).unwrap()).unwrap()["progress"]
            [format!("{pack:x}")]["story"]
            .get("last")
            .is_none()
    );
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn compat_v60_invalid_garage_does_not_block_history_or_course_queries() {
    use std::fs;
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let data = std::env::var("OPENKART_TEST_P3563_DATA").unwrap();
    let config = home.join("session.yaml");
    let file = home.join("p.json");
    let garage = home.join("p.json.garage.json");
    fs::write(
        &file,
        r#"{"format":"openkart.profile/1","kart":"waveX","character":"dao"}"#,
    )
    .unwrap();
    fs::write(&garage, "{").unwrap();
    fs::write(&config, "profile: p.json\n").unwrap();
    for args in [
        vec!["progress", "--story-only", "--json"],
        vec!["progress", "--json"],
        vec!["lesson", "--json"],
        vec!["run", "--story", "list"],
    ] {
        let mut flags = args;
        flags.extend(["--client", &data]);
        let out = invoke(home, &flags, "");
        assert!(out.status.success(), "{flags:?} {out:?}");
        serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap();
    }
    assert!(!invoke(home, &["profile", "show"], "").status.success());
    fs::write(&config, "profile: other.json\n").unwrap();
    assert!(!invoke(
        home,
        &["profile", "use", "--profile", file.to_str().unwrap()],
        ""
    )
    .status
    .success());
    assert_eq!(fs::read_to_string(config).unwrap(), "profile: other.json\n");
    assert_eq!(fs::read_to_string(garage).unwrap(), "{");
}
