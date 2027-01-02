//! Exercise both old and versioned streams in a directory with no client or home.
use serde_json::{json, Value};
use std::{fs, path::Path, process::Command};

fn invoke(dir: &Path, args: &[&str], status: i32) -> Value {
    let result = Command::new(env!("CARGO_BIN_EXE_openkart"))
        .env_remove("HOME")
        .env_remove("USERPROFILE")
        .env_remove("CI")
        .env("OPENKART_CONFIG", dir.join("broken.yaml"))
        .env("OPENKART_GHOST_DIR", dir.join("records"))
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap();
    assert_eq!(result.status.code(), Some(status), "{args:?}: {result:?}");
    let (output, empty) = if status == 0 {
        (result.stdout, result.stderr)
    } else {
        (result.stderr, result.stdout)
    };
    assert!(empty.is_empty(), "{empty:?}");
    assert!(output.ends_with(b"\n"));
    let parsed: Value = serde_json::from_slice(&output).unwrap();
    if status != 0 {
        assert_eq!(parsed["schema"], "openkart.error/1");
        assert_eq!(parsed["exitCode"], status);
        assert_eq!(parsed["committed"], false);
        assert!(!parsed.to_string().contains("private-placeholder"));
    }
    parsed
}

#[test]
fn offline_index_and_implemented_leaf_schemas_only() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("broken.yaml"), "[").unwrap();
    let index = invoke(root, &["schema", "--json"], 0);
    assert_eq!(index["schema"], "openkart.cli/1");
    assert_eq!(
        index["exitCodes"],
        json!([
            "success",
            "internal",
            "usage",
            "lookup",
            "validation",
            "conflict",
            "io"
        ])
    );
    let commands = index["commands"].as_array().unwrap();
    assert!(commands.iter().any(|item| item["path"] == "profile.use"));
    assert_eq!(
        commands
            .iter()
            .filter(|item| item["path"].as_str().unwrap().starts_with("api."))
            .count(),
        20
    );
    let pack = invoke(root, &["schema", "--command", "api.catalog.pack"], 0);
    for item in commands {
        let path = item["path"].as_str().unwrap();
        let leaf = invoke(root, &["--json", "schema", "--command", path], 0);
        assert_eq!(leaf["command"], json!(path.split('.').collect::<Vec<_>>()));
        assert_eq!(leaf["protocol"], item["protocol"]);
        assert_eq!(leaf["summary"], item["summary"]);
        assert!(
            leaf["summary"]
                .as_str()
                .is_some_and(|s| !s.trim().is_empty()),
            "missing /// for {path}"
        );
        for flag in leaf["flags"].as_array().unwrap() {
            assert!(
                flag["description"]
                    .as_str()
                    .is_some_and(|s| !s.trim().is_empty()),
                "missing /// for {path} {}",
                flag["name"]
            );
        }
        if path == "api.catalog.pack" {
            assert!(leaf["summary"].as_str().unwrap().contains("defaultSpeed"));
            assert_eq!(
                leaf["output"]["properties"]["eras"]["items"]["enum"],
                json!(openkart_runtime::Era::ALL)
            );
        }
        if matches!(path, "run" | "session" | "share.make") {
            let flags = leaf["flags"].as_array().unwrap();
            let source =
                |name: &str| &flags.iter().find(|f| f["name"] == name).unwrap()["valuesFrom"];
            let props = &pack["output"]["properties"];
            for (flag, key, default) in [
                ("--speed", "speeds", Some("defaultSpeed")),
                ("--era", "eras", Some("defaultEra")),
                ("--mode", "modes", None),
            ] {
                let link = source(flag);
                assert_eq!(link["command"], "api.catalog.pack");
                assert_eq!(link["field"], key);
                assert_eq!(props[key]["type"], "array");
                assert_eq!(link["defaultField"].as_str(), default);
                if let Some(key) = default {
                    assert!(props.get(key).is_some());
                }
            }
        }
        if matches!(path, "run" | "session") {
            let flags = leaf["flags"].as_array().unwrap();
            assert_eq!(
                flags.iter().any(|f| f["name"] == "--screenshot"),
                path == "run"
            );
            assert!(flags.iter().any(|f| f["name"] == "--ticks"));
            let era = flags.iter().find(|f| f["name"] == "--era").unwrap();
            assert_eq!(era["default"], "auto");
            assert!(era.get("acceptedAliases").is_none());
            assert_eq!(
                era["enum"],
                json!([
                    "auto",
                    "peak",
                    "origin",
                    "classic",
                    "wide-pack",
                    "wide",
                    "dual",
                    "modern"
                ])
            );
            for name in [
                "--skid-mark",
                "--exhaust",
                "--tail-light",
                "--wrap",
                "--color",
                "--plate",
                "--decal",
            ] {
                assert!(flags.iter().any(|f| f["name"] == name), "{path} {name}");
            }
        }
        if path == "api.profile.read" {
            assert_eq!(leaf["interactive"], false);
            assert_eq!(leaf["needsPack"], false);
            assert_eq!(leaf["effects"]["writes"], json!([]));
            let flags = leaf["flags"].as_array().unwrap();
            assert!(flags.iter().any(|f| f["name"] == "--profile"
                && f["required"] == false
                && f["type"] == "path"));
            assert!(flags
                .iter()
                .any(|f| f["name"] == "--config" && f["required"] == false));
            assert_eq!(
                leaf["conditionalReads"]["config"],
                "when --profile is omitted"
            );
        }
    }
    assert_eq!(fs::read_dir(root).unwrap().count(), 1);
}

#[test]
fn read_uses_explicit_file_and_hashes_original_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("broken.yaml"), "[").unwrap();
    let path = root.join("my profile.json");
    let doc = r#"{"format":"openkart.profile/1","kart":"test-vehicle","equipment":{}}"#;
    fs::write(&path, doc).unwrap();
    let args = ["api", "profile", "read", "--profile", "my profile.json"];
    let read = invoke(root, &args, 0);
    assert_eq!(read["schema"], "openkart.profile-read/1");
    assert_eq!(
        read["profile"],
        invoke(root, &["profile", "show", "my profile.json"], 0)
    );
    assert!(read["revision"].as_str().unwrap().starts_with("sha256:"));
    assert_eq!(
        read,
        invoke(
            root,
            &[
                "api",
                "--non-interactive",
                "profile",
                "read",
                "--json",
                "--profile",
                "my profile.json"
            ],
            0
        )
    );
    fs::write(&path, format!("{doc}\n")).unwrap();
    assert_ne!(invoke(root, &args, 0)["revision"], read["revision"]);
    assert_eq!(fs::read_dir(root).unwrap().count(), 2);
}

#[test]
fn errors_are_structured_even_before_dispatch() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("bad"), r#"{"private-placeholder":true}"#).unwrap();
    for args in [
        &["--era", "modern", "schema", "--json"][..],
        &["schema", "--command", "--json"][..],
        &["api", "profile", "patch", "--input", "-"],
        &["api", "profile", "read", "--typo", "private-placeholder"],
        &[
            "api",
            "profile",
            "create",
            "--profile",
            "bad",
            "--input",
            "-",
            "--config",
            "unused",
        ],
        &[
            "--track",
            "query",
            "api",
            "profile",
            "read",
            "--profile",
            "bad",
        ],
        &[
            "api",
            "profile",
            "read",
            "--profile",
            "bad",
            "--profile",
            "bad",
        ],
        &["api", "unknown"],
        &[
            "api",
            "--json",
            "profile",
            "read",
            "--json",
            "--profile",
            "bad",
        ],
        &["--config", "bad", "schema", "--json"],
    ] {
        assert_eq!(invoke(root, args, 2)["code"], "usage");
    }
    assert_eq!(
        invoke(
            root,
            &["schema", "--command", "api.unknown.preview", "--json"],
            3
        )["code"],
        "not_found"
    );
    for (path, status, code) in [
        ("missing", 3, "not_found"),
        ("bad", 4, "invalid_document"),
        (".", 5, "unsafe_target"),
    ] {
        let error = invoke(root, &["api", "profile", "read", "--profile", path], status);
        assert_eq!(error["field"], "--profile");
        assert_eq!(error["code"], code);
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("loop", root.join("loop")).unwrap();
        assert_eq!(
            invoke(root, &["api", "profile", "read", "--profile", "loop"], 5)["code"],
            "unsafe_target"
        );
    }
}

#[test]
fn config_set_names_inline_field_and_points_to_supported_keys() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let config = root.join("config.yaml");
    fs::write(&config, "{}\n").unwrap();

    let error = invoke(
        root,
        &[
            "config",
            "set",
            "--config",
            config.to_str().unwrap(),
            "--set",
            "unsupported=\"Data\"",
            "--dry-run",
            "--json",
        ],
        4,
    );
    assert_eq!(error["field"], "--set");
    assert!(error["message"]
        .as_str()
        .unwrap()
        .contains("openkart schema --command api.config.patch"));
}

fn normalized_usage(help: &str) -> String {
    help.replace("Usage: openkart.exe", "Usage: openkart")
}

#[test]
fn windows_usage_retains_subcommands() {
    use clap::CommandFactory;
    let mut cli = openkart_cli::Cli::command().bin_name("openkart.exe");
    cli.build();
    let help = cli
        .find_subcommand_mut("session")
        .unwrap()
        .render_long_help()
        .to_string();
    for path in [
        "run",
        "share make",
        "profile edit",
        "list equipment",
        "tune show",
        "api race plan",
        "api config patch",
        "api replay inspect",
        "api render preview",
        "replay play",
        "api share encode",
    ] {
        let mut leaf = &mut cli;
        for part in path.split_whitespace() {
            leaf = leaf.find_subcommand_mut(part).unwrap()
        }
        assert!(leaf
            .render_long_help()
            .to_string()
            .contains(&format!("Usage: openkart.exe {path}")));
    }
    let play = cli
        .find_subcommand_mut("replay")
        .unwrap()
        .find_subcommand_mut("play")
        .unwrap()
        .render_long_help()
        .to_string();
    for text in [&play, &help] {
        assert!(text.contains("--view <VIEW>"));
        assert!(text.contains("chase") && text.contains("overview"));
    }
    assert!(play.contains("[default: chase]"));
    assert!(help.contains("Usage: openkart.exe session"));
    for flag in [
        "--events-extra",
        "--events-hz",
        "--control-v1",
        "--host",
        "--render-size",
        "--render-fps",
        "--replay",
        "--showroom",
        "--record",
        "--input-v1",
    ] {
        assert!(help.contains(flag));
    }
    assert!(normalized_usage(&help).contains("Usage: openkart session"));
}

#[test]
fn era_help_is_optional_and_bilingual() {
    let dir = tempfile::tempdir().unwrap();
    let binary = Path::new(env!("CARGO_BIN_EXE_openkart"));
    let usage = "Usage: openkart";
    for command in [&[][..], &["run"], &["session"]] {
        let result = Command::new(binary)
            .env("OPENKART_CONFIG", dir.path().join("config.yaml"))
            .env("OPENKART_GHOST_DIR", dir.path().join("records"))
            .args(command)
            .arg("--help")
            .output()
            .unwrap();
        assert!(result.status.success());
        let text = String::from_utf8(result.stdout).unwrap();
        assert!(normalized_usage(&text).contains(usage));
        let advanced = text.split_once("Advanced overrides:").unwrap().1;
        for phrase in ["--era", "auto by speed", "高级选项", "wide-pack", "dual"] {
            assert!(advanced.contains(phrase), "{text}");
        }
    }
}

#[test]
fn file_leaf_flags_effects_and_bilingual_help_match_the_parser() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let binary = Path::new(env!("CARGO_BIN_EXE_openkart"));
    for (name, flags, reads, writes) in [
        ("config.read", "--config", "config", ""),
        (
            "config.create",
            "--config --input --dry-run",
            "input",
            "config",
        ),
        (
            "config.set-profile",
            "--config --profile --clear --if-revision --dry-run",
            "config profile garage",
            "config",
        ),
        (
            "profile.read",
            "--profile --config",
            "profile garage config",
            "",
        ),
        (
            "profile.create",
            "--profile --input --dry-run",
            "input garage",
            "profile garage",
        ),
        (
            "profile.patch",
            "--profile --input --if-revision --dry-run",
            "profile input garage",
            "profile garage",
        ),
    ] {
        let path = format!("api.{name}");
        let leaf = invoke(root, &["schema", "--command", &path], 0);
        let mut args: Vec<_> = path.split('.').collect();
        args.push("--help");
        let help = Command::new(binary)
            .current_dir(root)
            .env("OPENKART_GHOST_DIR", root.join("records"))
            .args(&args)
            .output()
            .unwrap();
        assert!(help.status.success() && help.stderr.is_empty());
        let text = String::from_utf8(help.stdout).unwrap();
        assert!(
            normalized_usage(&text).contains("Usage: openkart api"),
            "{text}"
        );
        assert!(text.contains("离线机器接口"), "{text}");
        args.push("--json");
        assert_eq!(leaf, invoke(root, &args, 0));
        assert_eq!(leaf["needsPack"], false);
        assert_eq!(leaf["interactive"], false);
        assert_eq!(
            leaf["effects"],
            json!({"reads":reads.split_whitespace().collect::<Vec<_>>(),
            "writes":writes.split_whitespace().collect::<Vec<_>>(),"dryRunWrites":[]})
        );
        let flags_seen = leaf["flags"]
            .as_array()
            .unwrap()
            .iter()
            .map(|arg| arg["name"].as_str().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(
            flags_seen.join(" "),
            format!("{flags} --json --non-interactive")
        );
        assert_eq!(
            leaf["output"]["properties"]["schema"]["const"],
            leaf["outputSchemas"][0]
        );
        if flags.contains("--input") {
            assert_eq!(leaf["stdin"]["value"], "-");
            assert_eq!(leaf["input"]["type"], "object");
        }
        if name == "profile.patch" {
            let props = &leaf["input"]["properties"];
            assert_eq!(props["schema"]["const"], "openkart.profile-patch/1");
            assert_eq!(props["set"]["properties"]["riderColor"]["type"], "integer");
            assert!(props["set"]["properties"].get("format").is_none());
            assert!(props["unset"]["items"]["enum"]
                .as_array()
                .unwrap()
                .iter()
                .any(|k| k == "equipment.kartItemId"));
        }
    }
}

#[test]
fn catalog_contract_and_bounds_are_offline() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    for (name, flags) in [
        ("catalog.pack", "--client --content --region"),
        (
            "catalog.list",
            "--client --content --region --kind --category --search --limit --offset",
        ),
        (
            "catalog.export",
            "--client --content --region --kind --category --search --limit --cursor",
        ),
        (
            "catalog.tuning",
            "--client --content --region --kart-id --kart-item-id --section",
        ),
        (
            "tune.compile",
            "--client --content --region --input --profile --config",
        ),
    ] {
        let path = format!("api.{name}");
        let leaf = invoke(root, &["schema", "--command", &path], 0);
        let mut args = path.split('.').collect::<Vec<_>>();
        args.push("--help");
        let output = Command::new(env!("CARGO_BIN_EXE_openkart"))
            .env("OPENKART_GHOST_DIR", root.join("records"))
            .current_dir(root)
            .args(&args)
            .output()
            .unwrap();
        let text = String::from_utf8(output.stdout).unwrap();
        assert!(output.status.success() && text.contains("Usage:") && text.contains("目录"));
        args.push("--json");
        assert_eq!(invoke(root, &args, 0), leaf);
        assert_eq!(leaf["needsPack"], true);
        assert_eq!(leaf["effects"]["writes"], json!([]));
        let seen = leaf["flags"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["name"].as_str().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(seen.join(" "), format!("{flags} --json --non-interactive"));
        if name == "catalog.export" {
            assert_eq!(leaf["maxBytes"], 8 * 1024 * 1024);
        }
        if name == "tune.compile" {
            assert_eq!(
                leaf["output"],
                invoke(root, &["schema", "--command", "api.profile.patch"], 0)["input"]
            );
        }
    }
    for tail in [
        &["export"][..],
        &["list", "--kind", "karts", "--limit", "101"],
        &["export", "--kind", "tracks", "--limit", "4097"],
        &["export", "--kind", "tracks", "--kind", "tracks"],
        &["list", "--kind", "equipment"],
        &["list", "--kind", "tracks", "--category", "plate"],
        &["tuning", "--section", "unknown"],
    ] {
        let mut args = vec!["api", "catalog"];
        args.extend_from_slice(tail);
        args.extend_from_slice(&["--client", ".", "--region", "cn"]);
        invoke(root, &args, 2);
    }
    invoke(
        root,
        &[
            "api", "catalog", "pack", "--client", ".", "--region", "auto",
        ],
        2,
    );
    invoke(
        root,
        &["api", "catalog", "pack", "--client", ".", "--region", "cn"],
        4,
    );
    assert_eq!(fs::read_dir(root).unwrap().count(), 0);
}

#[test]
fn config_changes_are_atomic_and_preserve_source() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let target = root.join("settings.yaml");
    let file = target.to_str().unwrap();
    let original="# player\r\ndefaults:\r\n  track: 'old' # keep\r\nvideo:\r\n  width: 800\r\n  height: 600\r\n";
    fs::write(&target, original).unwrap();
    let doc = json!({"schema":"openkart.config-patch/1","set":{"defaults.track":"new","video.width":900,"controls.active":"custom","controls.profiles.custom.accelerate":["W","Up"]},"unset":["video.height"]});
    fs::write(root.join("patch"), doc.to_string()).unwrap();
    let mut args = vec![
        "api",
        "config",
        "patch",
        "--config",
        file,
        "--input",
        "patch",
        "--dry-run",
    ];
    let preview = invoke(root, &args, 0);
    assert_eq!(preview["committed"], false);
    assert_eq!(fs::read_to_string(&target).unwrap(), original);
    assert_eq!(fs::read_dir(root).unwrap().count(), 2);
    args.pop();
    args.extend(["--if-revision", preview["revision"].as_str().unwrap()]);
    let result = invoke(root, &args, 0);
    assert_eq!(result["resultRevision"], preview["resultRevision"]);
    assert_eq!(result["committed"], true);
    assert_eq!(invoke(root, &args, 5)["code"], "stale_revision");
    let text = fs::read_to_string(&target).unwrap();
    assert!(text.starts_with(
        "# player\r\ndefaults:\r\n  track: 'new' # keep\r\nvideo:\r\n  width: 900\r\n"
    ));
    assert!(text.contains("accelerate: [\"W\",\"Up\"]\r\n"));
    assert!(!text.contains("height"));
    let set = [
        "config",
        "set",
        "--config",
        file,
        "--json",
        "--set",
        "video.width=900",
        "--unset",
        "video.height",
    ];
    let modified = target.metadata().unwrap().modified().unwrap();
    assert_eq!(invoke(root, &set, 0)["changed"], false);
    assert_eq!(modified, target.metadata().unwrap().modified().unwrap());
    for bad in [
        "video.width=901",
        "video=0",
        "video.height=0",
        "controls.profiles.custom.left=\"invalid-key\"",
        "defaults.foo=true",
        "controls.profiles.a.b.left=\"A\"",
    ] {
        invoke(
            root,
            &[
                "config",
                "set",
                "--config",
                file,
                "--json",
                "--set",
                "video.width=1000",
                "--set",
                bad,
            ],
            4,
        );
        assert_eq!(fs::read_to_string(&target).unwrap(), text);
    }
    for bad in [
        "video:\n  width: 1\n  width: 2",
        "video: &copy\n  width: 1",
        "---\nvideo: {}\n---",
        "video:\n  <<: *base",
        "window:\n  width: 1\nvideo:\n  width: 2",
    ] {
        fs::write(&target, bad).unwrap();
        let err = invoke(root, &set, 4);
        assert_eq!(err["code"], "unsupported_layout");
        assert!(err["message"].as_str().unwrap().contains("Line "));
        assert_eq!(fs::read_to_string(&target).unwrap(), bad);
    }
}

#[test]
fn offline_replay_uses_stamp_duration_and_omits_private_text() {
    use openkart_runtime::host::ghost::{encode_ksv_bytes, synthetic_ksv};
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    let g = synthetic_ksv("Synthetic", 0, &[(0, 0, 0, 0), (5, 10, 0, 0)]).unwrap();
    let mut info = g.info().clone();
    info["recorderName"] = json!("private");
    fs::write(
        root.join("sample"),
        encode_ksv_bytes(&info, g.ceiling()).unwrap(),
    )
    .unwrap();
    let inspect = ["api", "replay", "inspect", "--file", "sample"];
    let result = invoke(root, &inspect, 0);
    assert_eq!(result["durationMs"], 500.);
    assert!(!result.to_string().contains("private"));
    let mut sample = vec![
        "api", "replay", "sample", "--file", "sample", "--at-ms", "250",
    ];
    let pose = invoke(root, &sample, 0);
    assert_eq!(pose["sources"]["pose"], "derived");
    assert_eq!(pose["sources"]["inputs"], "unavailable");
    sample[6] = "501";
    invoke(root, &sample, 4);
    sample.extend(["--rider", "1"]);
    invoke(root, &sample, 3);
    let other = synthetic_ksv("Synthetic", 0, &[(0, 0, 0, 0), (8, 0, 80, 0)]).unwrap();
    for key in ["players", "records"] {
        info[key]
            .as_array_mut()
            .unwrap()
            .push(other.info()[key][0].clone());
    }
    fs::write(
        root.join("sample"),
        encode_ksv_bytes(&info, g.ceiling()).unwrap(),
    )
    .unwrap();
    let multi = invoke(root, &inspect, 0);
    assert_eq!(multi["durationMs"], 800.);
    assert_eq!(
        multi["riders"],
        json!([
            {"index":0,"samples":2,"durationMs":500.},
            {"index":1,"samples":2,"durationMs":800.}
        ])
    );
    assert!(!multi.to_string().contains("private"));
    assert_eq!(invoke(root, &sample, 0)["rider"], 1);
    sample[6] = "250";
    let second = invoke(root, &sample, 0);
    assert_ne!(second["pose"]["position"], pose["pose"]["position"]);
    sample[8] = "0";
    assert_eq!(invoke(root, &sample, 0)["pose"], pose["pose"]);
    sample[8] = "2";
    assert_eq!(invoke(root, &sample, 3)["code"], "not_found");
    fs::write(root.join("sample"), b"broken").unwrap();
    assert_eq!(invoke(root, &inspect, 4)["code"], "invalid_replay");
    fs::File::create(root.join("sample"))
        .unwrap()
        .set_len(8 * 1024 * 1024 + 1)
        .unwrap();
    invoke(root, &inspect, 4);
    assert!(!root.join("records").exists());
}

#[test]
fn protocol_discovery_and_new_leaf_errors_are_offline() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    for name in [
        "race-spec",
        "race-plan",
        "race-result",
        "share",
        "replay-inspect",
        "replay-sample",
        "config-patch",
        "file-change",
    ] {
        let p = format!("openkart.{name}/1");
        let v = invoke(root, &["schema", "--protocol", &p], 0);
        assert_eq!(v["definition"]["properties"]["schema"]["const"], p);
    }
    invoke(root, &["schema", "--protocol", "openkart.share/2"], 3);
    invoke(
        root,
        &[
            "schema",
            "--protocol",
            "openkart.share/1",
            "--command",
            "api.share.encode",
        ],
        2,
    );
    for (group, leaf) in [
        ("race", "plan"),
        ("race", "capture"),
        ("race", "simulate"),
        ("share", "encode"),
        ("share", "decode"),
        ("replay", "sample"),
        ("replay", "inspect"),
        ("config", "patch"),
    ] {
        let err = invoke(root, &["api", group, leaf], 2);
        assert_eq!(err["command"], json!(["api", group, leaf]));
    }
    fs::write(
        root.join("doc"),
        r#"{"schema":"openkart.race-plan/1","planRevision":"drift"}"#,
    )
    .unwrap();
    for leaf in ["simulate", "capture"] {
        let output = root.join("new.png");
        let extra = if leaf == "simulate" {
            ["--ticks", "1"]
        } else {
            ["--screenshot", output.to_str().unwrap()]
        };
        let err = invoke(
            root,
            &[
                "api", "race", leaf, "--client", ".", "--input", "doc", extra[0], extra[1],
            ],
            5,
        );
        assert_eq!(err["code"], "stale_plan");
        assert!(!output.exists());
    }
    invoke(
        root,
        &["run", "--plan", "doc", "--client", ".", "--laps", "1"],
        2,
    );
    invoke(root, &["api", "share", "encode", "--input", "doc"], 5);
    invoke(root, &["api", "share", "decode", "--input", "doc"], 4);
    invoke(
        root,
        &[
            "api", "race", "plan", "--client", ".", "--region", "en", "--input", "doc",
        ],
        4,
    );
}

#[test]
#[ignore = "requires OPENKART_TEST_CLIENT and OPENKART_TEST_REGION, optional OPENKART_TEST_CAPTURE=1"]
fn exact_plan_loop() {
    let dir = tempfile::tempdir().unwrap();
    assert!(Command::new("python3")
        .arg("tests/support/plan_loop.py")
        .arg(env!("CARGO_BIN_EXE_openkart"))
        .env("OPENKART_GHOST_DIR", dir.path().join("ghosts"))
        .status()
        .unwrap()
        .success());
}

#[test]
fn generated_controls_and_concurrent_config_writers() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let path = root.join("config.yaml");
    let target = path.to_str().unwrap();
    fs::write(root.join("aaa.pk"), b"fixture").unwrap();
    let created = Command::new(env!("CARGO_BIN_EXE_openkart"))
        .args(["config", "init", "--config", target, "--client", "."])
        .current_dir(root)
        .env("OPENKART_GHOST_DIR", root.join("ghosts"))
        .output()
        .unwrap();
    assert!(created.status.success());
    let initial = invoke(
        root,
        &[
            "config",
            "set",
            "--json",
            "--config",
            target,
            "--set",
            "controls.profiles.default.accelerate=[\"Up\",\"O\"]",
        ],
        0,
    );
    assert_eq!(initial["changed"], true);
    let spawn = |value: &str| {
        Command::new(env!("CARGO_BIN_EXE_openkart"))
            .args([
                "config",
                "set",
                "--json",
                "--config",
                target,
                "--if-revision",
                initial["resultRevision"].as_str().unwrap(),
                "--set",
                value,
            ])
            .env("OPENKART_GHOST_DIR", root.join("ghosts"))
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap()
    };
    let children = [spawn("video.width=1010"), spawn("video.width=1020")];
    let results = children.map(|p| p.wait_with_output().unwrap());
    assert_eq!(results.iter().filter(|r| r.status.success()).count(), 1);
    let failed = results.iter().find(|r| !r.status.success()).unwrap();
    assert_eq!(failed.status.code(), Some(5));
    let error: Value = serde_json::from_slice(&failed.stderr).unwrap();
    assert!(matches!(
        error["code"].as_str(),
        Some("busy" | "stale_revision")
    ));
}

#[test]
fn versioned_token_decode_rejects_legacy_and_never_opens_paths() {
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut legacy = json!({"profile":{"format":"openkart.profile/1","kart":"vehicle","character":"driver"},"track":"course","region":"en","mode":"time-attack","speed":"standard","laps":1,"best":true});
    let save = |doc: &Value| {
        fs::write(root.join("token"), URL_SAFE_NO_PAD.encode(doc.to_string())).unwrap()
    };
    save(&legacy);
    let args = ["api", "share", "decode", "--input", "token"];
    invoke(root, &args, 4);
    legacy.as_object_mut().unwrap().remove("best");
    legacy["era"] = json!("auto");
    save(&json!({"schema":"openkart.share/1","race":legacy}));
    let spec = invoke(root, &args, 0);
    assert_eq!(spec["era"], "auto");
    assert_eq!(spec["ghost"], "off");
    assert_eq!(spec["trackId"], "course");
    for field in ["client", "best", "records", "script", "endpoint"] {
        assert!(spec.get(field).is_none())
    }
    save(&json!({"schema":"openkart.share/2","race":legacy}));
    invoke(root, &args, 4);
    legacy["track"] = json!("../local");
    save(&json!({"schema":"openkart.share/1","race":legacy}));
    invoke(root, &args, 4);
    assert_eq!(fs::read_dir(root).unwrap().count(), 1);
}

#[test]
fn discovery_separates_read_create_and_exclusive_reset() {
    let d = tempfile::tempdir().unwrap();
    let leaf = |name| invoke(d.path(), &["schema", "--command", name], 0);
    assert_eq!(
        leaf("api.config.create")["input"]["required"],
        json!(["region"])
    );
    assert_eq!(
        leaf("api.config.create")["input"]["oneOf"],
        json!([{"required":["client"]},{"required":["content"]}])
    );
    assert!(leaf("api.config.read")["output"]["properties"]["config"]
        .get("required")
        .is_none());
    assert_eq!(
        leaf("api.tune.compile")["input"]["properties"]["changes"]["oneOf"][0]["maxProperties"],
        1
    );
    assert_eq!(
        leaf("api.catalog.tuning")["output"]["properties"]["data"]["anyOf"]
            .as_array()
            .unwrap()
            .len(),
        5
    );
    assert_eq!(
        leaf("profile.edit")["output"]["properties"]["validation"]["enum"],
        json!(["offline", "catalog"])
    );
}

#[test]
fn viewer_commands_are_discoverable_and_reject_driving() {
    use clap::Parser;
    let dir = tempfile::tempdir().unwrap();
    let protocol = invoke(
        dir.path(),
        &["schema", "--protocol", "openkart.render-result/1"],
        0,
    );
    assert_eq!(
        protocol["definition"]["properties"]["schema"]["const"],
        "openkart.render-result/1"
    );
    for args in [
        "session --client pack --replay file --events-v1 3 --control-v1 4 --input-v1 5",
        "session --showroom --client pack --kart k --character c --events-v1 3 --control-v1 4 --input-v1 5 --preview-v1 6",
        "session --host hosted --render-fps 361 --events-v1 3",
        "session --host hosted --render-size 4097x1 --events-v1 3",
        "run --record output --headless",
        "replay play file --client dir --rate NaN",
        "replay play file --client dir --view free",
        "session --client dir --view chase",
        "session --client dir --replay file --view free",
    ] {
        assert!(openkart_cli::Cli::try_parse_from(std::iter::once("openkart").chain(args.split_whitespace())).is_err(), "{args}");
    }
    assert!(openkart_cli::Cli::try_parse_from([
        "openkart", "session", "--replay", "file", "--client", "pack"
    ])
    .is_ok());
    for args in [
        "replay play file --content dir --view chase",
        "session --replay file --content dir --view overview",
        "session --showroom --content dir --kart k --character c --events-v1 3 --control-v1 4 --preview-v1 6",
        "session --host hosted --render-fps 300 --render-size 1280x720 --client pack --events-v1 3 --control-v1 4 --input-v1 5 --preview-v1 6",
        "session --host hosted --render-fps 360 --render-size 1280x720 --client pack --events-v1 3 --control-v1 4 --input-v1 5 --preview-v1 6",
        "replay play file --client dir --view overview",
        "replay play file --client dir --view chase",
        "session --replay file --client dir --view overview",
        "session --replay file --client dir --view chase",
    ] {
        assert!(
            openkart_cli::Cli::try_parse_from(
                std::iter::once("openkart.exe").chain(args.split_whitespace())
            )
            .is_ok(),
            "{args}"
        );
    }
    for command in [
        "api.race.plan",
        "api.race.simulate",
        "api.race.capture",
        "replay.play",
        "api.render.preview",
    ] {
        let desc = invoke(dir.path(), &["schema", "--command", command], 0);
        assert_eq!(desc["exactlyOne"], json!(["--client", "--content"]));
    }
    let run = invoke(dir.path(), &["schema", "--command", "run"], 0);
    let session = invoke(dir.path(), &["schema", "--command", "session"], 0);
    let flags = session["flags"].as_array().unwrap();
    let hosted = flags.iter().find(|f| f["name"] == "--render-fps").unwrap();
    assert_eq!(hosted["maximum"], 360);
    let cap = flags.iter().find(|f| f["name"] == "--fps-limit").unwrap();
    assert_eq!(
        cap["enum"],
        json!([
            "60",
            "90",
            "120",
            "144",
            "180",
            "240",
            "300",
            "360",
            "unlimited"
        ])
    );
    let plan = run["flags"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["name"] == "--plan")
        .unwrap();
    assert_eq!(plan["requiresOneOf"], json!(["--client", "--content"]));
    assert!(plan.get("requires").is_none());
    let path = dir.path().join("keep.png");
    fs::write(&path, b"original").unwrap();
    let err = invoke(
        dir.path(),
        &[
            "api",
            "render",
            "preview",
            "--client",
            "missing",
            "--region",
            "en",
            "--kind",
            "track",
            "--id",
            "example",
            "--size",
            "256x192",
            "--output",
            path.to_str().unwrap(),
        ],
        5,
    );
    assert_eq!(err["code"], "already_exists");
    assert_eq!(fs::read(path).unwrap(), b"original");
}

#[cfg(unix)]
#[test]
fn content_player_uses_the_shared_race_pipeline() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let src = root.join("example");
    let script = include_str!("../../../docs/content-v1/example.md")
        .split("<<'PY'\n")
        .nth(1)
        .unwrap()
        .split("\nPY\n")
        .next()
        .unwrap();
    assert!(Command::new("python3")
        .args(["-c", script])
        .arg(&src)
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))
        .output()
        .unwrap()
        .status
        .success());
    fs::write(root.join("player.yaml"), "{}").unwrap();
    let player = |args: &[&str], code| {
        let out = Command::new(env!("CARGO_BIN_EXE_openkart"))
            .current_dir(root)
            .env("OPENKART_CONFIG", root.join("player.yaml"))
            .env("OPENKART_GHOST_DIR", root.join("records"))
            .args(args)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(code), "{args:?}: {out:?}");
        let (data, empty) = if code == 0 {
            (out.stdout, out.stderr)
        } else {
            (out.stderr, out.stdout)
        };
        assert!(empty.is_empty());
        String::from_utf8(data).unwrap()
    };
    let report: Value =
        serde_json::from_str(&player(&["content", "validate", "example"], 0)).unwrap();
    let schema: Value =
        serde_json::from_str(&player(&["schema", "--command", "content.validate"], 0)).unwrap();
    assert_eq!(
        schema["outputSchemas"],
        json!(["openkart.content-report/1"])
    );
    assert_eq!(
        report,
        serde_json::from_str::<Value>(&player(
            &[
                "--json",
                "content",
                "validate",
                "example",
                "--non-interactive"
            ],
            0
        ))
        .unwrap()
    );
    let usage: Value = serde_json::from_str(&player(&["content", "validate", "-"], 2)).unwrap();
    assert_eq!(usage["code"], "usage");
    assert_eq!(report["files"], 11);
    assert_eq!(
        report["packageSha256"],
        "427bdb102d258e2d33b41a4516ae9ace2618cbac97e06bef10140052a96383c2"
    );
    let error: Value =
        serde_json::from_str(&player(&["content", "validate", "missing"], 3)).unwrap();
    assert_eq!(error["code"], "not_found");
    assert_eq!(error["command"], json!(["content", "validate"]));
    assert_eq!(
        player(&["list", "tracks", "--content", "example", "--json"], 0),
        "[{\"id\":\"example.ring/ring\",\"name\":\"Ring\"}]\n"
    );
    let checked: Value = serde_json::from_str(&player(
        &[
            "run",
            "--dry-run",
            "--content",
            "example",
            "--track",
            "ring",
        ],
        0,
    ))
    .unwrap();
    assert_eq!(checked["race"]["track"], "example.ring/ring");
    assert_eq!(checked["race"]["laps"], 1);
    let equivalent = |mut actual: Value, expected: &Value| {
        assert_ne!(actual["sources"], expected["sources"]);
        actual["sources"] = expected["sources"].clone();
        assert_eq!(actual, *expected);
    };
    let yaml = "content: example\ndefaults:\n  track: example.ring/ring\nvideo:\n  width: 1536\n";
    fs::write(root.join("week end.yaml"), yaml).unwrap();
    let inherited = |extra: &[&str]| -> Value {
        serde_json::from_str(&player(
            &[
                &[
                    "run",
                    "--dry-run",
                    "--config",
                    "week end.yaml",
                    "--laps",
                    "5",
                ][..],
                extra,
            ]
            .concat(),
            0,
        ))
        .unwrap()
    };
    let saved = inherited(&[]);
    assert_eq!(saved["sources"]["config"], "loaded");
    assert_eq!(saved["sources"]["pack"], "yaml");
    assert_eq!(saved["sources"]["track"], "yaml");
    assert_eq!(saved["sources"]["width"], "yaml");
    assert_eq!(saved["sources"]["height"], "default");
    assert_eq!(saved["sources"]["laps"], "cli");
    assert_eq!(saved["race"]["laps"], 5);
    assert_eq!(saved["execution"]["desktop"]["width"], 1536);
    let best = inherited(&["--ghost", "best", "--records", "local"]);
    assert_eq!(best["records"], "off");
    assert_eq!(best["scope"]["launchRecords"], "readWrite");
    assert_eq!(best["scope"]["personalBestChecked"], false);
    let repeated = inherited(&["--width", "1536", "--track", "ring"]);
    assert_eq!(repeated["sources"]["width"], "cli");
    assert_eq!(repeated["sources"]["track"], "cli");
    equivalent(repeated, &saved);
    assert_eq!(
        fs::read_to_string(root.join("week end.yaml")).unwrap(),
        yaml
    );
    // A fully specified query and an isolated race must work without opening YAML.
    fs::write(root.join("player.yaml"), "[").unwrap();
    // Run the actual examples a skill reader sees, with a broken ambient config.
    let catalog = player(&["skills", "get", "--topic", "catalog"], 0);
    let auto_list = catalog
        .split('`')
        .find(|line| line.starts_with("openkart list karts "))
        .unwrap()
        .replace("--client DATA", "--content example");
    let args: Vec<_> = auto_list.split_whitespace().skip(1).collect();
    assert!(args.windows(2).any(|pair| pair == ["--region", "auto"]));
    let karts: Value = serde_json::from_str(&player(&args, 0)).unwrap();
    assert_eq!(karts[0]["id"], checked["race"]["profile"]["kart"]);
    let guide = player(&["skills", "get", "--topic", "race"], 0);
    let example = |prefix: &str| -> Value {
        let command = guide
            .split('`')
            .skip(1)
            .step_by(2)
            .find(|line| line.starts_with(prefix) && line.contains("--content CONTENT"))
            .unwrap_or_else(|| panic!("missing content example for {prefix}"));
        let args: Vec<_> = command
            .split_whitespace()
            .skip(1)
            .map(|arg| if arg == "CONTENT" { "example" } else { arg })
            .collect();
        if args[0] == "run" {
            assert!(args.contains(&"--headless"));
        }
        serde_json::from_str(&player(&args, 0)).unwrap()
    };
    let list = example("openkart list tracks ");
    let check_report = example("openkart run --dry-run ");
    assert_eq!(list[0]["id"], checked["race"]["track"]);
    assert_eq!(check_report["race"]["track"], list[0]["id"]);
    assert_eq!(check_report["race"]["region"], "cn");
    assert_eq!(check_report["records"], "off");
    assert_eq!(check_report["desktopVerified"], false);
    let trial = example("openkart run --one-shot ");
    assert_eq!(trial["track"], list[0]["id"]);
    assert_eq!(trial["ticks"], 400);
    assert_eq!(trial["new_record"], false);
    let isolated = ["--one-shot", "--content", "example"];
    let check = |args: &[&str]| -> Value {
        serde_json::from_str(&player(
            &[&["run", "--dry-run"][..], &isolated, args].concat(),
            0,
        ))
        .unwrap()
    };
    let single = check(&[]);
    let custom = check(&["--nickname", "  小白  "]);
    assert_eq!(custom["race"]["profile"]["nickname"], "小白");
    assert!(single["race"]["profile"].get("nickname").is_none());
    // Resolve a localized name without a second command or a saved mapping.
    let named = check(&["--region", "cn", "--track", "环道"]);
    assert_eq!(named["race"]["track"], list[0]["id"]);
    let profile = serde_json::to_vec(&single["race"]["profile"]).unwrap();
    fs::write(root.join("my driver.json"), &profile).unwrap();
    let request = ["--profile", "my driver.json", "--record", "my race.ksv"];
    let isolated_recording = check(&request);
    assert_eq!(isolated_recording["race"], single["race"]);
    assert_eq!(isolated_recording["execution"]["recordRequested"], true);
    assert_eq!(isolated_recording["records"], "off");
    assert!(!root.join("my race.ksv").exists());
    fs::write(root.join("my race.ksv"), b"keep").unwrap();
    for command in [&["run", "--dry-run"][..], &["run"]] {
        let error = player(&[command, &isolated, &request].concat(), 1);
        assert!(error.contains("--record target already exists"));
    }
    assert_eq!(fs::read(root.join("my race.ksv")).unwrap(), b"keep");
    assert_eq!(fs::read(root.join("my driver.json")).unwrap(), profile);
    player(
        &[
            &["run", "--dry-run"][..],
            &isolated,
            &request,
            &["--headless"],
        ]
        .concat(),
        2,
    );
    player(
        &[
            &["run", "--dry-run"][..],
            &isolated,
            &["--profile", "missing.json"],
        ]
        .concat(),
        1,
    );
    assert_eq!(single["race"], checked["race"]);
    assert_eq!(single["records"], "off");
    let token = player(&[&["share", "make"][..], &isolated].concat(), 0);
    // Preview a matrix of execution modes using the same argv as the real run.
    // Vary race parameters independently from the simulation budget.
    for (laps, ticks, mode) in [("2", "123", "time-attack"), ("5", "37", "infinite-boost")] {
        let options = [
            "--headless",
            "--ticks",
            ticks,
            "--laps",
            laps,
            "--mode",
            mode,
            "--speed",
            "standard",
        ];
        let preview = check(&options);
        assert_eq!(preview["execution"]["headless"], true);
        assert!(preview.get("completed_laps").is_none());
        let live: Value =
            serde_json::from_str(&player(&[&["run"][..], &isolated, &options].concat(), 0))
                .unwrap();
        assert_eq!(live["ticks"], ticks.parse::<u32>().unwrap());
        assert_eq!(preview["execution"]["ticks"], live["ticks"]);
        assert_eq!(preview["race"]["laps"], laps.parse::<u32>().unwrap());
        assert_eq!(preview["race"]["laps"], live["laps"]);
        assert_eq!(preview["race"]["mode"], mode);
        assert_eq!(preview["race"]["track"], live["track"]);
        assert_eq!(preview["race"]["profile"]["kart"], live["kart"]);
    }
    let desktop = check(&[
        "--windowed",
        "--width",
        "1600",
        "--height",
        "900",
        "--vsync",
        "off",
        "--controls",
        "wasd",
    ]);
    assert_eq!(
        desktop["execution"]["desktop"],
        json!({"width":1600,"height":900,"fullscreen":false,"vsync":false,"fpsLimit":null,"controls":"wasd"})
    );
    let capped = check(&["--fps-limit", "120"]);
    assert_eq!(capped["execution"]["desktop"]["fpsLimit"], 120);
    assert_eq!(capped["execution"]["desktop"]["vsync"], true);
    assert_eq!(capped["sources"]["fpsLimit"], "cli");
    assert!(check(&["--fps-limit", "unlimited"])["execution"]["desktop"]["fpsLimit"].is_null());
    assert!(check(&["--headless"])["execution"]["desktop"].is_null());
    let duo = check(&["--local-player", "--mode", "time-attack"]);
    assert_eq!(duo["execution"]["localPlayer"], true);
    assert_eq!(duo["desktopVerified"], false);
    let duo_record = check(&["--local-player", "--record", "duo.ksv"]);
    let scope = &duo_record["scope"];
    assert_eq!(scope["localDrivers"], 2);
    assert_eq!(scope["distinctLoadouts"], 1);
    assert_eq!(scope["share"]["includesAllDrivers"], false);
    assert_eq!(scope["recording"]["riders"], 1);
    assert_eq!(scope["recording"]["saved"], false);
    assert_eq!(scope["launchRecords"], "off");
    assert!(!root.join("duo.ksv").exists());
    assert_eq!(isolated_recording["sources"]["profile"], "cli");
    assert_eq!(single["sources"]["config"], "skipped");
    assert!(player(
        &[
            "run",
            "--dry-run",
            "--one-shot",
            "--content",
            "example",
            "--local-player",
            "--mode",
            "infinite-boost"
        ],
        1
    )
    .contains("time-attack"));
    let recording: Value = serde_json::from_str(&player(
        &[
            "run",
            "--dry-run",
            "--config",
            "absent.yaml",
            "--content",
            "example",
            "--record",
            "preview.ksv",
            "--records",
            "off",
            "--ghost",
            "off",
        ],
        0,
    ))
    .unwrap();
    assert_eq!(recording["sources"]["config"], "absent");
    assert_eq!(recording["execution"]["recordRequested"], true);
    assert!(!root.join("preview.ksv").exists());
    assert!(!root.join("absent.yaml").exists());
    assert_eq!(single["dryRun"], true);
    assert!(single.get("command").is_none());
    let replayed = check(&["--share", token.trim()]);
    assert_eq!(replayed["sources"]["track"], "share");
    assert_eq!(replayed["sources"]["region"], "share");
    assert_eq!(replayed["sources"]["pack"], "cli");
    assert_eq!(replayed["sources"]["laps"], "share");
    equivalent(replayed, &single);
    for flag in [
        ["--parts", "top"],
        ["--level", "max"],
        ["--kart-item-id", "1"],
        ["--flying-pet", "1"],
    ] {
        let error = player(&[&["run", "--dry-run"][..], &isolated, &flag].concat(), 1);
        assert!(error.contains("missing_capability"), "{error}");
    }
    assert!(!root.join("records").exists());
    assert_eq!(fs::read(root.join("player.yaml")).unwrap(), b"[");
    fs::write(root.join("player.yaml"), "{}").unwrap();
    player(
        &[
            "config",
            "init",
            "--config",
            "init.yaml",
            "--content",
            "example",
        ],
        0,
    );
    let from_config: Value =
        serde_json::from_str(&player(&["run", "--dry-run", "--config", "init.yaml"], 0)).unwrap();
    equivalent(from_config, &checked);
    let spec = json!({"schema":"openkart.race-spec/1","trackId":"example.ring/ring","kartId":"example.ring/box","characterId":"example.ring/pilot"});
    fs::write(root.join("spec.json"), spec.to_string()).unwrap();
    let plan = player(
        &[
            "api",
            "race",
            "plan",
            "--content",
            "example",
            "--input",
            "spec.json",
            "--region",
            "cn",
        ],
        0,
    );
    fs::write(root.join("plan.json"), &plan).unwrap();
    let planned: Value = serde_json::from_str(&plan).unwrap();
    let catalog: Value = serde_json::from_str(&player(
        &[
            "api",
            "catalog",
            "pack",
            "--content",
            "example",
            "--region",
            "cn",
        ],
        0,
    ))
    .unwrap();
    let mut other = spec.clone();
    other["laps"] = json!(2);
    fs::write(root.join("other.json"), other.to_string()).unwrap();
    let changed: Value = serde_json::from_str(&player(
        &[
            "api",
            "race",
            "plan",
            "--content",
            "example",
            "--region",
            "cn",
            "--input",
            "other.json",
        ],
        0,
    ))
    .unwrap();
    assert_eq!(planned["catalogRevision"], catalog["catalogRevision"]);
    assert_eq!(changed["catalogRevision"], catalog["catalogRevision"]);
    assert_ne!(planned["selectionRevision"], changed["selectionRevision"]);
    let target = root.join("missing.png");
    for kind in ["track", "kart", "character"] {
        let missing: Value = serde_json::from_str(&player(
            &[
                "api",
                "render",
                "preview",
                "--content",
                "example",
                "--region",
                "cn",
                "--kind",
                kind,
                "--id",
                "example.ring/missing",
                "--size",
                "96x96",
                "--output",
                target.to_str().unwrap(),
            ],
            3,
        ))
        .unwrap();
        assert_eq!(missing["code"], "not_found");
        assert_eq!(missing["field"], "--id");
    }
    assert!(!target.exists());
    for (dir, exit, code) in [
        ("missing", 3, "not_found"),
        ("example", 4, "missing_capability"),
    ] {
        let tuning: Value = serde_json::from_str(&player(
            &[
                "api",
                "catalog",
                "tuning",
                "--content",
                dir,
                "--region",
                "cn",
                "--kart-id",
                "example.ring/box",
                "--kart-item-id",
                "1",
                "--section",
                "tunes",
            ],
            exit,
        ))
        .unwrap();
        assert_eq!(tuning["code"], code);
        assert_eq!(tuning["field"], "--content");
    }
    for (locale, keyword) in [("cn", "环道"), ("en", "Ring")] {
        let found = invoke(
            root,
            &[
                "api",
                "catalog",
                "list",
                "--content",
                "example",
                "--region",
                locale,
                "--kind",
                "tracks",
                "--search",
                keyword,
            ],
            0,
        );
        assert_eq!(found["items"][0]["id"], "example.ring/ring");
        let check = Command::new(env!("CARGO_BIN_EXE_openkart"))
            .current_dir(root)
            .env("OPENKART_CONFIG", root.join("player.yaml"))
            .env("OPENKART_GHOST_DIR", root.join("records"))
            .args([
                "run",
                "--dry-run",
                "--content",
                "example",
                "--region",
                locale,
                "--track",
                keyword,
            ])
            .output()
            .unwrap();
        assert!(check.status.success());
        assert_eq!(
            serde_json::from_slice::<Value>(&check.stdout).unwrap()["race"]["track"],
            found["items"][0]["id"]
        );
    }
    let missing = invoke(
        root,
        &[
            "api",
            "race",
            "plan",
            "--content",
            "missing",
            "--region",
            "cn",
            "--input",
            "spec.json",
        ],
        3,
    );
    assert_eq!(missing["field"], "--content");
    assert_eq!(missing["code"], "not_found");
    let media = src.join("tracks/ring/scene.glb");
    let bytes = fs::read(&media).unwrap();
    fs::write(&media, b"bad").unwrap();
    let target = root.join("rejected.png");
    let error = invoke(
        root,
        &[
            "api",
            "race",
            "capture",
            "--content",
            "example",
            "--input",
            "plan.json",
            "--screenshot",
            target.to_str().unwrap(),
        ],
        4,
    );
    assert_eq!(error["code"], "invalid_glb");
    assert_eq!(error["field"], "--content");
    assert!(!target.exists());
    let receipt: Value = serde_json::from_str(&player(
        &[
            "api",
            "race",
            "simulate",
            "--content",
            "example",
            "--input",
            "plan.json",
            "--ticks",
            "5",
        ],
        0,
    ))
    .unwrap();
    assert_eq!(receipt["episodeAdvances"], 4);
    assert_eq!(receipt["records"], "off");
    fs::write(media, bytes).unwrap();
    let token = player(&["share", "make", "--content", "example"], 0);
    let shared: Value = serde_json::from_str(&player(
        &[
            "run",
            "--dry-run",
            "--content",
            "example",
            "--share",
            token.trim(),
        ],
        0,
    ))
    .unwrap();
    equivalent(shared, &checked);
    fs::write(
        root.join("race.yaml"),
        "content: example\ndefaults:\n  mode: infinite-boost\n",
    )
    .unwrap();
    let practice: Value = serde_json::from_str(&player(
        &[
            "--config",
            "race.yaml",
            "run",
            "--headless",
            "--ticks",
            "10",
        ],
        0,
    ))
    .unwrap();
    assert_eq!(practice["mode"], "infinite-boost");
    let summary = player(
        &[
            "run",
            "--content",
            "example",
            "--headless",
            "--track",
            "example.ring/ring",
            "--kart",
            "box",
            "--character",
            "pilot",
        ],
        0,
    );
    assert_eq!(
        summary,
        player(&["--content", "example", "--headless", "--ticks", "300"], 0)
    );
    let mut expected: Value = serde_json::from_str(&summary).unwrap();
    assert_eq!(expected["race_metadata"]["playerName"], "openkart");
    expected["race_metadata"]["playerName"] = json!("旅行者 雪");
    let renamed: Value = serde_json::from_str(&player(
        &[
            "run",
            "--content",
            "example",
            "--headless",
            "--ticks",
            "300",
            "--nickname",
            "  旅行者 雪  ",
        ],
        0,
    ))
    .unwrap();
    assert_eq!(renamed, expected);
    let invalid = player(
        &[
            "run",
            "--dry-run",
            "--content",
            "example",
            "--nickname",
            "First\nSecond",
        ],
        1,
    );
    assert!(
        invalid.contains("Nickname must be a single line"),
        "{invalid}"
    );
    let v: Value = serde_json::from_str(&summary).unwrap();
    assert_eq!(v["track"], "example.ring/ring");
    assert_eq!(v["era"], "modern");
    assert_eq!(v["ticks"], 300);
    assert_eq!(v["new_record"], false);
    assert!(v["best_ms"].is_null());
    assert!(player(
        &[
            "run",
            "--client",
            "missing",
            "--content",
            "missing",
            "--headless"
        ],
        2
    )
    .contains("--client"));
    for kind in ["track", "kart", "character"] {
        for entry in [&["run", "--dry-run"][..], &["run"]] {
            let e = player(
                &[
                    entry,
                    &["--content", "example", &format!("--{kind}"), "unknown"],
                ]
                .concat(),
                1,
            );
            assert!(e.contains("missing_asset") && e.contains(kind), "{e}");
        }
    }
    assert!(player(&["run", "--content", "missing"], 1).contains("not_found"));
    for (flags, reason) in [
        (["--speed", "s1"], "vehicle parameters"),
        (["--legacy-stock", "missing"], "stock parameter"),
        (["--rider-color", "1"], "equipment catalog"),
    ] {
        let mut args = vec!["run", "--content", "example"];
        args.extend(flags);
        let desktop = player(&args, 1);
        assert!(desktop.contains(reason), "{desktop}");
        args.push("--headless");
        assert_eq!(desktop, player(&args, 1));
    }
    let best: Value = serde_json::from_str(&player(
        &[
            "run",
            "--content",
            "example",
            "--headless",
            "--records",
            "local",
            "--ghost",
            "best",
        ],
        0,
    ))
    .unwrap();
    assert_eq!(best["new_record"], false);
    assert!(Command::new("python3")
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tools/content-test-leaves.py"
        ))
        .arg(&src)
        .status()
        .unwrap()
        .success());
    assert_eq!(
        invoke(root, &["content", "validate", "example"], 0)["files"],
        13
    );
    assert_eq!(
        invoke(
            root,
            &["list", "karts", "--content", "example", "--json"],
            0
        )[0]["id"],
        "example.vehicle/box"
    );
    let leaves: Value = serde_json::from_str(&player(
        &[
            "run",
            "--dry-run",
            "--content",
            "example",
            "--kart",
            "example.vehicle/box",
        ],
        0,
    ))
    .unwrap();
    assert_eq!(leaves["race"]["profile"]["kart"], "example.vehicle/box");
    let multi = invoke(
        root,
        &["run", "--content", "example", "--headless", "--ticks", "1"],
        0,
    );
    assert_eq!(multi["kart"], "example.vehicle/box");
    assert_eq!(multi["character"], "example.rider/pilot");
    // Admit the local option through selection and reject short grids before
    // window creation, even when the kart and rider come from other packages.
    let route = src.join("tracks/ring/route.json");
    let mut data: Value = serde_json::from_slice(&fs::read(&route).unwrap()).unwrap();
    data["spawns"] = json!([[-4, 0, -57]]);
    fs::write(&route, serde_json::to_vec(&data).unwrap()).unwrap();
    let preview_error = player(
        &["run", "--dry-run", "--content", "example", "--local-player"],
        1,
    );
    assert!(
        preview_error.contains("Missing grid slot 1"),
        "{preview_error}"
    );
    let args = ["run", "--content", "example", "--local-player"];
    let error = player(&args, 1);
    assert!(
        error.contains("--local-player") && error.contains("Missing grid slot 1"),
        "{error}"
    );
    assert!(player(&["run", "--dry-run", "--content", "example"], 0).contains("officialPb"));
    assert!(player(
        &[
            "run",
            "--content",
            "example",
            "--local-player",
            "--headless"
        ],
        2
    )
    .contains("--local-player"));
    let path = src.join("meta/package.json");
    let mut doc: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    doc["dependencies"] = json!([{"id":"example.other","version":"1.0.0","sha256":"0".repeat(64)}]);
    fs::write(path, serde_json::to_vec(&doc).unwrap()).unwrap();
    assert!(player(&["run", "--content", "example", "--headless"], 1).contains("missing_asset"));
    let error: Value =
        serde_json::from_str(&player(&["content", "validate", "example"], 3)).unwrap();
    assert_eq!(error["field"], "deps/example.other/meta/package.json");
    assert!(!root.join("records").exists());
}
