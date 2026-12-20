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
        11
    );
    for item in commands {
        let path = item["path"].as_str().unwrap();
        let leaf = invoke(root, &["--json", "schema", "--command", path], 0);
        assert_eq!(leaf["command"], json!(path.split('.').collect::<Vec<_>>()));
        assert_eq!(leaf["protocol"], item["protocol"]);
        if path == "api.catalog.pack" {
            assert_eq!(
                leaf["output"]["properties"]["eras"]["items"]["enum"],
                json!(openkart_runtime::Era::ALL)
            );
        }
        if matches!(path, "run" | "session" | "profile.check") {
            let flags = leaf["flags"].as_array().unwrap();
            assert_eq!(
                flags.iter().any(|f| f["name"] == "--screenshot"),
                path == "run"
            );
            assert_eq!(
                flags.iter().any(|f| f["name"] == "--ticks"),
                path != "profile.check"
            );
            let era = flags.iter().find(|f| f["name"] == "--era").unwrap();
            assert_eq!(era["default"], "auto");
            assert_eq!(
                era["acceptedAliases"],
                json!({"evolution":"wide-pack","evolution-plus":"wide","adaptive":"dual"})
            );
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
            assert!(flags
                .iter()
                .any(|f| f["name"] == "--profile" && f["required"] == true && f["type"] == "path"));
            assert!(!flags.iter().any(|f| f["name"] == "--config"));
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
        &["api", "profile", "read"],
        &["api", "profile", "read", "--typo", "private-placeholder"],
        &[
            "api",
            "profile",
            "read",
            "--profile",
            "bad",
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
        invoke(root, &["schema", "--command", "api.race.plan", "--json"], 3)["code"],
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
    assert!(help.contains("Usage: openkart.exe session"));
    assert!(normalized_usage(&help).contains("Usage: openkart session"));
}

#[test]
fn era_help_is_optional_and_bilingual() {
    let dir = tempfile::tempdir().unwrap();
    let binary = Path::new(env!("CARGO_BIN_EXE_openkart"));
    let usage = "Usage: openkart";
    for command in [&[][..], &["run"], &["session"], &["profile", "check"]] {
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
            "config profile",
            "config",
        ),
        ("profile.read", "--profile", "profile", ""),
        (
            "profile.create",
            "--profile --input --dry-run",
            "input",
            "profile",
        ),
        (
            "profile.patch",
            "--profile --input --if-revision --dry-run",
            "profile input",
            "profile",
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
        ("catalog.pack", "--client --region"),
        (
            "catalog.list",
            "--client --region --kind --category --search --limit --offset",
        ),
        (
            "catalog.export",
            "--client --region --kind --category --search --limit --cursor",
        ),
        (
            "catalog.tuning",
            "--client --region --kart-id --kart-item-id --section",
        ),
        ("tune.compile", "--client --region --input"),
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
