//! File protocol regressions against the installed command grammar.
use serde_json::{json, Value};
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
    time::SystemTime,
};

const PROFILE: &str = r#"{"format":"openkart.profile/1","kart":"example","riderColor":7}"#;
const PATCH: &str = r#"{"schema":"openkart.profile-patch/1","set":{"equipment.plateId":"007"},"unset":["riderColor"]}"#;

fn command(dir: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_openkart"));
    cmd.current_dir(dir)
        .env_remove("HOME")
        .env_remove("USERPROFILE")
        .env("OPENKART_CONFIG", dir.join("broken"))
        .env("OPENKART_GHOST_DIR", dir.join("records"))
        .env("OPENKART_CAPTURE_FINISH", "yes")
        .env("CI", "true");
    cmd
}

fn run(dir: &Path, args: &[&str], doc: &str, exit: i32) -> Value {
    let mut child = command(dir)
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
        .write_all(doc.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(exit), "{args:?}: {out:?}");
    let (json, empty) = if exit == 0 {
        (out.stdout, out.stderr)
    } else {
        (out.stderr, out.stdout)
    };
    assert!(empty.is_empty(), "{empty:?}");
    assert_eq!(json.iter().filter(|&&c| c == b'\n').count(), 1);
    assert_eq!(json.last(), Some(&b'\n'));
    let result: Value = serde_json::from_slice(&json).unwrap();
    if exit != 0 {
        assert_eq!(result["committed"], false);
        assert_eq!(result["exitCode"], exit);
        let expected = if args[0] == "api" {
            json!(args[..3])
        } else {
            json!(["profile", "edit"])
        };
        assert_eq!(result["command"], expected);
    }
    result
}

fn preview_then_commit(root: &Path, args: &[&str], doc: &str) -> Value {
    let mut preview = args.to_vec();
    preview.push("--dry-run");
    let dir_time = root.metadata().unwrap().modified().unwrap();
    let mut plan = run(root, &preview, doc, 0);
    assert_eq!(root.metadata().unwrap().modified().unwrap(), dir_time);
    assert_eq!(plan["changed"], true);
    assert_eq!(plan["committed"], false);
    plan["committed"] = true.into();
    assert_eq!(plan, run(root, args, doc, 0));
    plan
}

#[test]
fn profile_lifecycle_revision_precedes_noop_and_noop_preserves_bytes_and_time() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("broken"), "[").unwrap();
    let file = root.join("a profile");
    let p = file.to_str().unwrap();
    let create = ["api", "profile", "create", "--profile", p, "--input", "-"];
    let created = preview_then_commit(root, &create, PROFILE);
    assert!(created["revision"].is_null());
    assert_eq!(run(root, &create, PROFILE, 5)["code"], "already_exists");
    let read = ["api", "profile", "read", "--profile", p];
    let rev = run(root, &read, "", 0)["revision"].clone();
    assert_eq!(created["resultRevision"], rev);
    let patch = [
        "api",
        "profile",
        "patch",
        "--profile",
        p,
        "--input",
        "-",
        "--if-revision",
        rev.as_str().unwrap(),
    ];
    let applied = preview_then_commit(root, &patch, PATCH);
    assert_eq!(applied["revision"], rev);
    assert_eq!(
        applied["changes"],
        json!([
            {"path":"equipment.plateId","before":null,"after":"007"},
            {"path":"riderColor","before":7,"after":null}
        ])
    );
    assert_eq!(
        applied["resultRevision"],
        run(root, &read, "", 0)["revision"]
    );
    let compact = r#"{"format":"openkart.profile/1","kart":"example","equipment":{}}"#;
    fs::write(p, compact).unwrap();
    fs::File::options()
        .write(true)
        .open(p)
        .unwrap()
        .set_modified(SystemTime::UNIX_EPOCH)
        .unwrap();
    let stamp = file.metadata().unwrap().modified().unwrap();
    assert_eq!(run(root, &patch, PATCH, 5)["code"], "stale_revision");
    let same = run(root, &patch[..7], PATCH, 0);
    assert_eq!(same["changed"], false);
    assert_eq!(same["committed"], false);
    assert_eq!(same["changes"], json!([]));
    assert_eq!(same["revision"], same["resultRevision"]);
    assert_eq!(fs::read_to_string(p).unwrap(), compact);
    assert_eq!(file.metadata().unwrap().modified().unwrap(), stamp);
    assert_eq!(fs::read_dir(root).unwrap().count(), 3);
}

#[test]
fn config_is_literal_and_reference_update_is_surgical() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let file = root.join("settings");
    let c = file.to_str().unwrap();
    let create = ["api", "config", "create", "--config", c, "--input", "-"];
    for doc in [
        "",
        "{}",
        "client: test\nregion: auto\nextra: true",
        "client: absent\nregion: auto\nvideo: {width: bad}",
    ] {
        run(root, &create, doc, 4);
        assert!(!file.exists());
    }
    let settings =
        json!({"client":"missing","region":"auto","profile":"missing","audio":{"road_sound":true}});
    preview_then_commit(root, &create, &settings.to_string());
    let read = ["api", "config", "read", "--config", c];
    assert_eq!(run(root, &read, "", 0)["config"], settings);
    let original = "# keep\r\nprofile: 'old # key'  # note\r\nclient: missing";
    fs::write(c, original).unwrap();
    #[cfg(target_os = "macos")]
    let root = std::fs::canonicalize(root).unwrap();
    #[cfg(target_os = "macos")]
    let root = root.as_path();
    let profile = root.join("nested # file");
    fs::write(&profile, PROFILE).unwrap();
    let rev = run(root, &read, "", 0)["revision"].clone();
    let set = [
        "api",
        "config",
        "set-profile",
        "--config",
        c,
        "--profile",
        "nested # file",
        "--if-revision",
        rev.as_str().unwrap(),
    ];
    let plan = preview_then_commit(root, &set, "");
    assert_eq!(
        plan["changes"],
        json!([{"path":"profile","before":"old # key","after":profile}])
    );
    assert_eq!(
        fs::read_to_string(c).unwrap(),
        original.replace("'old # key'", &json!(profile).to_string())
    );
    assert_eq!(run(root, &set, "", 5)["code"], "stale_revision");
    assert_eq!(run(root, &set[..7], "", 0)["changed"], false);
    let clear = ["api", "config", "set-profile", "--config", c, "--clear"];
    fs::remove_file(&profile).unwrap();
    preview_then_commit(root, &clear, "");
    assert_eq!(
        fs::read_to_string(c).unwrap(),
        "# keep\r\n  # note\r\nclient: missing"
    );
    assert_eq!(run(root, &clear, "", 0)["changed"], false);
    assert_eq!(run(root, &set[..7], "", 3)["code"], "not_found");
    fs::write(&profile, "{}").unwrap();
    run(root, &set[..7], "", 4);
    fs::write(&profile, PROFILE).unwrap();
    for text in [
        "profile: a\nprofile: b",
        "profile: &p a\nclient: *p",
        "profile: |\n  sample\n",
        "client: a\n---\nclient: b",
        "<<: {client: a}",
        "{profile: a}",
        "[",
    ] {
        fs::write(c, text).unwrap();
        run(root, &set[..7], "", 4);
        assert_eq!(fs::read_to_string(c).unwrap(), text);
    }
    assert_eq!(fs::read_dir(root).unwrap().count(), 2);
}

#[test]
fn malformed_or_conflicting_patches_leave_no_files() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let path = root.join("player");
    let original = r#"{"format":"openkart.profile/1","kart":"example","equipment":{"kartItemId":1,"partsTailLampId":"example"}}"#;
    fs::write(&path, original).unwrap();
    let args = [
        "api",
        "profile",
        "patch",
        "--profile",
        path.to_str().unwrap(),
        "--input",
        "-",
    ];
    for doc in [
        "",
        "[",
        "{}",
        r#"{"schema":"openkart.profile-patch/1","set":{"kart":"x","kart":"y"},"unset":[]}"#,
        r#"{"schema":"openkart.profile-patch/1","set":{},"unset":["missing"]}"#,
        r#"{"schema":"openkart.profile-patch/1","set":{},"unset":["equipment.unknown"]}"#,
        r#"{"schema":"openkart.profile-patch/1","set":{},"unset":["kart","kart"]}"#,
        r#"{"schema":"openkart.profile-patch/1","set":{"character":"a"},"unset":["character"]}"#,
        r#"{"schema":"openkart.profile-patch/1","set":{"equipment.exceed":{"upgradeLevel":1,"change":{"typeId":1,"fields":{}}},"stockExceed":true},"unset":[]}"#,
    ] {
        run(root, &args, doc, 4);
    }
    for set in [
        json!({}),
        json!({"format":"openkart.profile/1"}),
        json!({"equipment.kartId":1}),
        json!({"equipment":{}}),
        json!({"equipment.plantParts":[]}),
        json!({"equipment.partsTailLamp12Id":"other"}),
        json!({"equipment.plateId":null}),
        json!({"riderColor":"7"}),
        json!({"equipment.kartItemId":-1}),
        json!({"stockExceed":1}),
    ] {
        run(
            root,
            &args,
            &json!({"schema":"openkart.profile-patch/1","set":set,"unset":[]}).to_string(),
            4,
        );
    }
    assert_eq!(fs::read_to_string(&path).unwrap(), original);
    assert_eq!(fs::read_dir(root).unwrap().count(), 1);
    let doc = r#"{"schema":"openkart.profile-patch/1","set":{"kart":"other"},"unset":["equipment.kartItemId"]}"#;
    assert_eq!(
        run(root, &args, doc, 0)["changes"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
}

#[test]
fn unsafe_aliases_missing_parents_and_busy_targets_never_write() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let path = root.join("player");
    let p = path.to_str().unwrap();
    fs::write(p, PROFILE).unwrap();
    fs::hard_link(p, root.join("alias")).unwrap();
    for source in [p, "alias"] {
        for op in ["create", "patch"] {
            assert_eq!(
                run(
                    root,
                    &["api", "profile", op, "--profile", p, "--input", source],
                    "",
                    5
                )["code"],
                "unsafe_target"
            );
        }
    }
    let missing = root.join("absent/out");
    run(
        root,
        &[
            "api",
            "profile",
            "create",
            "--profile",
            missing.to_str().unwrap(),
            "--input",
            "-",
            "--dry-run",
        ],
        PROFILE,
        3,
    );
    assert!(!root.join("absent").exists());
    run(
        root,
        &[
            "api",
            "profile",
            "create",
            "--profile",
            "relative",
            "--input",
            "-",
        ],
        PROFILE,
        5,
    );
    let lock = root.join("player.profile.lock");
    fs::write(&lock, "owned").unwrap();
    let args = [
        "api",
        "profile",
        "patch",
        "--profile",
        p,
        "--input",
        "-",
        "--dry-run",
    ];
    run(root, &args, PATCH, 0);
    let owner = fs::File::open(p).unwrap();
    owner.try_lock().unwrap();
    assert_eq!(run(root, &args[..7], PATCH, 5)["code"], "busy");
    drop(owner);
    assert_eq!(fs::read_to_string(lock).unwrap(), "owned");
    assert_eq!(fs::read_to_string(p).unwrap(), PROFILE);
    assert_eq!(fs::read_dir(root).unwrap().count(), 3);
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        symlink(root, root.join("redirect")).unwrap();
        symlink(p, root.join("link")).unwrap();
        for name in ["redirect/player", "link", "/dev/null"] {
            run(root, &["api", "profile", "read", "--profile", name], "", 5);
        }
    }
}

#[test]
fn competing_updates_cannot_both_commit_a_revision() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let path = root.join("player");
    let p = path.to_str().unwrap();
    fs::write(p, PROFILE).unwrap();
    fs::write(root.join("patch"), PATCH).unwrap();
    let read = run(root, &["api", "profile", "read", "--profile", p], "", 0);
    let spawn = || {
        command(root)
            .args([
                "api",
                "profile",
                "patch",
                "--profile",
                p,
                "--input",
                "patch",
                "--if-revision",
                read["revision"].as_str().unwrap(),
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap()
    };
    let [a, b] = [spawn(), spawn()];
    let mut outputs = [a.wait_with_output().unwrap(), b.wait_with_output().unwrap()];
    outputs.sort_by_key(|o| o.status.code());
    assert_eq!(outputs[0].status.code(), Some(0));
    assert_eq!(outputs[1].status.code(), Some(5));
    assert!(matches!(
        serde_json::from_slice::<Value>(&outputs[1].stderr).unwrap()["code"].as_str(),
        Some("stale_revision" | "busy")
    ));
    assert_eq!(fs::read_dir(root).unwrap().count(), 3);
}

#[test]
fn legacy_profile_stdout_snapshot_and_invalid_flag_combinations() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("player"), PROFILE).unwrap();
    let out = command(root)
        .args(["profile", "show", "player"])
        .output()
        .unwrap();
    assert!(out.status.success() && out.stderr.is_empty());
    assert_eq!(
        String::from_utf8(out.stdout).unwrap(),
        r#"{
  "format": "openkart.profile/1",
  "kart": "example",
  "riderColor": 7,
  "equipment": {}
}
"#
    );
    for args in [
        &["api", "config", "read", "--config", "missing", "--dry-run"][..],
        &[
            "api",
            "config",
            "create",
            "--config",
            "missing",
            "--input",
            "-",
            "--if-revision",
            "x",
        ],
        &["api", "config", "set-profile", "--config", "missing"],
        &[
            "api",
            "config",
            "set-profile",
            "--config",
            "missing",
            "--profile",
            "player",
            "--clear",
        ],
        &[
            "api",
            "profile",
            "create",
            "--profile",
            "missing",
            "--input",
            "-",
            "--force",
        ],
        &["api", "profile", "patch", "--profile", "missing"],
        &[
            "api",
            "profile",
            "patch",
            "--profile",
            "missing",
            "--input",
            "-",
            "--config",
            "unused",
        ],
    ] {
        run(root, args, "", 2);
    }
    assert_eq!(fs::read_dir(root).unwrap().count(), 1);
}

#[cfg(unix)]
#[test]
fn terminal_streams_and_failed_writes() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let result = Command::new("python3")
        .current_dir(root)
        .env("OPENKART_GHOST_DIR", root.join("records"))
        .env_remove("HOME")
        .env_remove("CI")
        .args([
            "-c",
            include_str!("support/file_streams.py"),
            env!("CARGO_BIN_EXE_openkart"),
        ])
        .output()
        .unwrap();
    assert!(result.status.success(), "{result:?}");
}

#[test]
fn edit_combines_changes_and_protects_the_original_revision() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let target = root.join("player");
    let settings = root.join("config.yaml");
    let yaml = "profile: player\n";
    fs::write(&settings, yaml).unwrap();
    let original = r#"{"format":"openkart.profile/1","stockExceed":true,"equipment":{"classicCoatingSlot":1,"colorId":3},"character":"paper"}"#;
    fs::write(&target, original).unwrap();
    let mut args = vec![
        "profile",
        "edit",
        "--json",
        "--default-profile",
        "--config",
        "config.yaml",
        "--set",
        "equipment.plateId=42",
        "--unset",
        "character",
        "--reset-performance",
        "--rider-color",
        "9",
        "--explain",
    ];
    args.push("--dry-run");
    let preview = run(root, &args, "", 0);
    assert_eq!(preview["committed"], false);
    assert_eq!(preview["changes"].as_array().unwrap().len(), 5);
    assert_eq!(fs::read_to_string(&target).unwrap(), original);
    assert_eq!(fs::read_dir(root).unwrap().count(), 2);
    args.pop();
    args.extend(["--if-revision", preview["revision"].as_str().unwrap()]);
    let applied = run(root, &args, "", 0);
    assert_eq!(applied["committed"], true);
    assert_eq!(applied["revision"], preview["revision"]);
    assert_eq!(applied["resultRevision"], preview["resultRevision"]);
    assert_eq!(run(root, &args, "", 5)["code"], "stale_revision");
    let saved: Value = serde_json::from_slice(&fs::read(target).unwrap()).unwrap();
    assert_eq!(saved["equipment"], json!({"colorId":3}));
    let garage: Value =
        serde_json::from_slice(&fs::read(root.join("player.garage.json")).unwrap()).unwrap();
    assert_eq!(garage["@default"]["equipment"], json!({"plateId":42}));
    assert!(saved.get("kart").is_none());
    assert_eq!(fs::read_to_string(settings).unwrap(), yaml);
    assert_eq!(fs::read_dir(root).unwrap().count(), 3);
    for (tail, status) in [
        (&["--set", "kart=example"][..], 4),
        (&["--set", "riderColor=1", "--unset", "riderColor"], 2),
        (&["--rider-color", "2", "--set", "riderColor=1"], 2),
        (&["--reset-performance", "--set", "stockExceed=true"], 2),
        (&["--set", "riderColor=null"], 4),
        (&["--client", "unused", "--unset", "kart"], 2),
        (&["--default-profile", "--unset", "kart"], 2),
        (&["--guide"], 2),
    ] {
        let mut args = vec!["--json", "profile", "edit", "--profile", "player"];
        args.extend_from_slice(tail);
        run(root, &args, "", status);
    }
}

#[test]
fn profile_edits_respect_the_file_lock_and_init_cannot_replace() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let path = root.join("player");
    fs::write(&path, PROFILE).unwrap();
    let owner = fs::File::open(&path).unwrap();
    owner.try_lock().unwrap();
    for args in [
        [
            "profile",
            "edit",
            "--profile",
            "player",
            "--set",
            r#"kart="other""#,
        ],
        ["profile", "edit", "--profile", "player", "--unset", "kart"],
    ] {
        let out = command(root).args(args).output().unwrap();
        assert!(!out.status.success());
        #[cfg(unix)]
        assert!(String::from_utf8_lossy(&out.stderr)
            .to_lowercase()
            .contains("another writer"));
    }
    drop(owner);
    let force = command(root)
        .args(["profile", "init", "player"])
        .output()
        .unwrap();
    assert!(!force.status.success());
    assert!(String::from_utf8_lossy(&force.stderr).contains("profile edit"));
    assert_eq!(fs::read_to_string(&path).unwrap(), PROFILE);
    assert!(command(root)
        .args([
            "profile",
            "edit",
            "--profile",
            "player",
            "--set",
            r#"kart="other""#
        ])
        .status()
        .unwrap()
        .success());
}

#[cfg(unix)]
#[test]
fn killed_writer_releases_the_lock_without_cleanup() {
    use std::io::BufRead;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let path = root.join("player");
    fs::write(&path, PROFILE).unwrap();
    let mut owner = Command::new("python3").current_dir(root)
        .args(["-c","import fcntl,time; f=open('player'); fcntl.flock(f,fcntl.LOCK_EX); print('locked',flush=True); time.sleep(30)"])
        .stdout(Stdio::piped()).spawn().unwrap();
    let mut ready = String::new();
    std::io::BufReader::new(owner.stdout.take().unwrap())
        .read_line(&mut ready)
        .unwrap();
    assert_eq!(ready.trim(), "locked");
    let args = [
        "api",
        "profile",
        "patch",
        "--profile",
        path.to_str().unwrap(),
        "--input",
        "-",
    ];
    assert_eq!(run(root, &args, PATCH, 5)["code"], "busy");
    owner.kill().unwrap();
    owner.wait().unwrap();
    assert_eq!(run(root, &args, PATCH, 0)["committed"], true);
}

#[test]
fn garage_owns_vehicle_slots_and_shares_the_profile_revision() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let file = root.join("config.player.json");
    let garage = root.join("garage.json");
    let p = file.to_str().unwrap();
    let read = ["api", "profile", "read", "--profile", p];
    let patch = ["api", "profile", "patch", "--profile", p, "--input", "-"];
    let raw = || serde_json::from_slice::<Value>(&fs::read(&file).unwrap()).unwrap();
    let set =
        |v: Value| json!({"schema":"openkart.profile-patch/1","set":v,"unset":[]}).to_string();
    let legacy = json!({"format":"openkart.profile/1","kart":"a","equipment":{"kartItemId":7,"balloonId":2,"colorId":5,"skidMarkId":57,"decalId":1}});
    fs::write(&file, legacy.to_string()).unwrap();
    assert_eq!(
        run(root, &read, "", 0)["profile"]["equipment"]["decalId"],
        1
    );
    assert!(!garage.exists());
    preview_then_commit(root, &patch, &set(json!({"kart":"b"})));
    assert_eq!(
        raw()["equipment"],
        json!({"balloonId":2,"colorId":5,"skidMarkId":57})
    );
    assert_eq!(
        run(root, &read, "", 0)["profile"]["equipment"],
        json!({"balloonId":2,"colorId":5,"skidMarkId":57})
    );
    preview_then_commit(root, &patch, &set(json!({"kart":"a"})));
    assert_eq!(
        run(root, &read, "", 0)["profile"]["equipment"],
        legacy["equipment"]
    );
    let clean = fs::read(&file).unwrap();
    let plan = preview_then_commit(root, &patch, &set(json!({"equipment.decalId":3})));
    assert_eq!(fs::read(&file).unwrap(), clean);
    assert_ne!(plan["revision"], plan["resultRevision"]);
    let mut stale = patch.to_vec();
    stale.extend(["--if-revision", plan["revision"].as_str().unwrap()]);
    run(root, &stale, &set(json!({"equipment.decalId":4})), 5);
    fs::write(&file, legacy.to_string()).unwrap();
    preview_then_commit(root, &patch, &set(json!({"nickname":"Ada"})));
    assert_eq!(
        raw()["equipment"],
        json!({"balloonId":2,"colorId":5,"skidMarkId":57})
    );
    assert_eq!(
        run(root, &read, "", 0)["profile"]["equipment"]["decalId"],
        3
    );
    fs::remove_file(&garage).unwrap();
    assert_eq!(
        run(root, &read, "", 0)["profile"]["equipment"],
        json!({"balloonId":2,"colorId":5,"skidMarkId":57})
    );
    fs::write(&garage, "{").unwrap();
    run(root, &patch, &set(json!({"nickname":"Ben"})), 4);
    assert_eq!(raw()["nickname"], "Ada");
    assert_eq!(fs::read_to_string(&garage).unwrap(), "{");
}

#[test]
fn stock_model_keeps_its_explicit_row() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let file = root.join("player.json");
    let p = file.to_str().unwrap();
    let player =
        json!({"format":"openkart.profile/1","kart":"model","equipment":{"kartItemId":17}});
    run(
        root,
        &["api", "profile", "create", "--profile", p, "--input", "-"],
        &player.to_string(),
        0,
    );
    let read = || run(root, &["api", "profile", "read", "--profile", p], "", 0)["profile"].clone();
    assert_eq!(read(), player);
    let patch = ["api", "profile", "patch", "--profile", p, "--input", "-"];
    preview_then_commit(
        root,
        &patch,
        r#"{"schema":"openkart.profile-patch/1","set":{"equipment.decalId":3},"unset":[]}"#,
    );
    preview_then_commit(
        root,
        &patch,
        r#"{"schema":"openkart.profile-patch/1","set":{},"unset":["equipment.decalId"]}"#,
    );
    assert_eq!(read(), player);
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn garage_race_selectors_use_destination_build() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let data = std::env::var("OPENKART_TEST_P3563_DATA").unwrap();
    let file = root.join("player.json");
    let p = file.to_str().unwrap();
    let (profile, garage) = two_karts(root);
    fs::write(root.join("row.json"), r#"{"kartItemId":1602}"#).unwrap();
    let preview = |flags: &[&str]| {
        let out = command(root)
            .args([
                "run",
                "--dry-run",
                "--client",
                &data,
                "--region",
                "cn",
                "--track",
                "village_R01",
                "--ghost",
                "off",
                "--profile",
                p,
            ])
            .args(flags)
            .env_remove("OPENKART_CONFIG")
            .env("HOME", root)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{flags:?} {}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice::<Value>(&out.stdout).unwrap()["race"]["profile"].clone()
    };
    for flags in [
        &["--kart", "GstormXUN"][..],
        &["--one-shot", "--kart", "GstormXUN"],
        &["--kart-item-id", "1602"],
        &["--race-equipment", "row.json"],
    ] {
        let player = preview(flags);
        assert_eq!(player["kart"], "GstormXUN");
        assert_eq!(
            player["equipment"]["xunProgression"]["level"], 5,
            "{flags:?}"
        );
        assert_eq!(player["equipment"]["xunParts"]["wheel"], 30);
        assert_eq!(player["equipment"]["balloonId"], 1);
    }
    let current = preview(&["--one-shot", "--kart-item-id", "1603"]);
    assert_eq!(current["equipment"]["xunProgression"]["level"], 1);
    let empty = preview(&["--one-shot", "--kart", "cotton_9th"]);
    assert!(empty["equipment"]["xunProgression"].is_null());
    assert_eq!(empty["equipment"]["balloonId"], 1);
    let stock = preview(&["--kart-item-id", "1602", "--no-inherited-performance"]);
    assert!(stock["equipment"]["xunProgression"].is_null());
    assert_eq!(stock["equipment"]["balloonId"], 1);
    assert_eq!(fs::read_to_string(file).unwrap(), profile);
    assert_eq!(
        fs::read_to_string(root.join("player.json.garage.json")).unwrap(),
        garage
    );
}

fn two_karts(root: &Path) -> (String, String) {
    let profile = json!({
        "format":"openkart.profile/1", "kart":"cottonXUN_20year",
        "character":"dao", "equipment":{"balloonId":1}
    })
    .to_string();
    let progression = |level: u8| json!({"level":level,"research":1,"skills":[{"id":0,"points":0},{"id":0,"points":0},{"id":0,"points":0}]});
    let garage = json!({
        "cottonXUN_20year":{"equipment":{"kartItemId":1603,"xunProgression":progression(1)}},
        "GstormXUN":{"equipment":{
            "kartItemId":1602,"xunProgression":progression(5),"xunParts":{"wheel":30}
        }}
    })
    .to_string();
    fs::write(root.join("player.json"), &profile).unwrap();
    fs::write(root.join("player.json.garage.json"), &garage).unwrap();
    (profile, garage)
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn garage_compile_uses_destination_progression() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let data = std::env::var("OPENKART_TEST_P3563_DATA").unwrap();
    let file = root.join("player.json");
    let p = file.to_str().unwrap();
    two_karts(root);
    let read = || run(root, &["api", "profile", "read", "--profile", p], "", 0)["profile"].clone();
    let req = json!({
        "schema":"openkart.tune-compile/1", "profile":read(), "kartId":"GstormXUN",
        "kartItemId":1602, "changes":{"research":1}
    })
    .to_string();
    let mut args = vec![
        "api", "tune", "compile", "--client", &data, "--region", "cn", "--input", "-",
    ];
    assert_eq!(run(root, &args, &req, 3)["code"], "not_found");
    let config = root.join("broken");
    fs::write(&config, "profile: player.json\n").unwrap();
    let active = run(root, &args, &req, 0);
    assert_eq!(active["set"]["equipment.xunProgression"]["level"], 5);
    fs::write(&config, "profile: other.json\n").unwrap();
    fs::write(root.join("other.json"), PROFILE).unwrap();
    assert_eq!(run(root, &args, &req, 5)["code"], "stale_revision");
    let mut custom = args.clone();
    fs::write(root.join("alt.yaml"), "profile: player.json\n").unwrap();
    custom.extend(["--config", "alt.yaml"]);
    assert_eq!(run(root, &custom, &req, 0), active);
    let mut override_args = args.clone();
    override_args.extend(["--profile", p, "--config", "broken"]);
    assert_eq!(run(root, &override_args, &req, 0), active);
    custom.extend(["--profile", "missing.json"]);
    assert_eq!(run(root, &custom, &req, 3)["code"], "not_found");
    fs::write(&config, "[").unwrap();
    assert_eq!(run(root, &args, &req, 4)["code"], "invalid_config");
    let same = json!({
        "schema":"openkart.tune-compile/1", "profile":read(), "kartId":"cottonXUN_20year",
        "kartItemId":1603, "changes":{"research":1}
    });
    assert_eq!(
        run(root, &args, &same.to_string(), 0)["set"]["equipment.xunProgression"]["level"],
        1
    );
    args.extend(["--profile", p]);
    let patch = run(root, &args, &req, 0);
    assert_eq!(patch, active);
    assert_eq!(patch["set"]["equipment.xunProgression"]["level"], 5);
    preview_then_commit(
        root,
        &["api", "profile", "patch", "--profile", p, "--input", "-"],
        &patch.to_string(),
    );
    assert_eq!(read()["equipment"]["xunProgression"]["level"], 5);
    assert_eq!(read()["equipment"]["xunParts"]["wheel"], 30);
    run(root, &args, &req, 5);
    // Switching back by model alone reuses the saved row of this multi-row kart.
    run(
        root,
        &[
            "profile",
            "edit",
            "--profile",
            p,
            "--client",
            &data,
            "--region",
            "cn",
            "--kart",
            "cottonXUN_20year",
            "--json",
        ],
        "",
        0,
    );
    assert_eq!(read()["equipment"]["kartItemId"], 1603);
    assert_eq!(read()["equipment"]["xunProgression"]["level"], 1);
}

#[test]
fn cross_kart_preview_compares_edits_with_the_parked_build() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    two_karts(root);
    let p = root.join("player.json");
    let current = run(
        root,
        &["api", "profile", "read", "--profile", p.to_str().unwrap()],
        "",
        0,
    );
    let patch = json!({
        "schema":"openkart.profile-patch/1",
        "set":{"kart":"GstormXUN","equipment.xunProgression":current["profile"]["equipment"]["xunProgression"]},
        "unset":[]
    });
    let plan = run(
        root,
        &[
            "api",
            "profile",
            "patch",
            "--profile",
            p.to_str().unwrap(),
            "--input",
            "-",
            "--dry-run",
        ],
        &patch.to_string(),
        0,
    );
    let change = plan["changes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["path"] == "equipment.xunProgression")
        .unwrap();
    assert_eq!(change["before"]["level"], 5);
    assert_eq!(change["after"]["level"], 1);
}

#[test]
fn active_profile_read_resolves_relative_paths_and_explicit_overrides() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let cfg = root.join(".openkart");
    fs::create_dir(&cfg).unwrap();
    two_karts(&cfg);
    let config = cfg.join("config.yaml");
    fs::write(&config, "profile: player.json\n").unwrap();
    let read = ["api", "profile", "read"];
    let output = command(root)
        .env_remove("OPENKART_CONFIG")
        .env("HOME", root)
        .env("USERPROFILE", root)
        .args(read)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let active: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(active["profile"]["equipment"]["kartItemId"], 1603);
    assert_eq!(
        active,
        run(
            root,
            &[
                "api",
                "profile",
                "read",
                "--config",
                ".openkart/config.yaml"
            ],
            "",
            0
        )
    );
    fs::write(root.join("broken"), "profile: .openkart/player.json\n").unwrap();
    assert_eq!(active, run(root, &read, "", 0));
    fs::write(root.join("other.json"), PROFILE).unwrap();
    let explicit = run(
        root,
        &["api", "profile", "read", "--profile", "other.json"],
        "",
        0,
    );
    assert_eq!(explicit["profile"]["kart"], "example");
    run(
        root,
        &["api", "profile", "read", "--profile", "missing.json"],
        "",
        3,
    );
    fs::write(root.join("broken"), "{}").unwrap();
    run(root, &read, "", 3);
    fs::write(root.join("broken"), "[").unwrap();
    run(root, &read, "", 4);
    assert_eq!(
        explicit,
        run(
            root,
            &["api", "profile", "read", "--profile", "other.json"],
            "",
            0
        )
    );
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn tune_show_selects_the_active_or_explicit_garage_row() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let data = std::env::var("OPENKART_TEST_P3563_DATA").unwrap();
    two_karts(root);
    fs::write(root.join("broken"), "profile: player.json\n").unwrap();
    let show = |flags: &[&str]| {
        let out = command(root)
            .args([
                "tune", "show", "--client", &data, "--region", "cn", "--json",
            ])
            .args(flags)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        serde_json::from_slice::<Value>(&out.stdout).unwrap()["kartItemId"].clone()
    };
    assert_eq!(show(&[]), 1603);
    let row = command(root)
        .args([
            "tune",
            "show",
            "--client",
            &data,
            "--region",
            "cn",
            "--kart",
            "cottonXUN_20year",
            "--kart-item-id",
            "1604",
            "--section",
            "parts",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(row.status.success(), "{row:?}");
    let value: Value = serde_json::from_slice(&row.stdout).unwrap();
    assert_eq!(value["kartItemId"], 1604);
    assert_eq!(value["effectiveKartItemId"], 1603);
    assert_eq!(
        show(&["--profile", "player.json", "--kart-item-id", "1602"]),
        1602
    );
    fs::write(root.join("broken"), "[").unwrap();
    assert_eq!(show(&["--profile", "player.json"]), 1603);
    assert_eq!(
        show(&["--profile", "player.json", "--kart", "GstormXUN"]),
        1602
    );
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn garage_legacy_selectors_keep_one_build_across_compile_and_edit() {
    let data = std::env::var("OPENKART_TEST_P3563_DATA").unwrap();
    for selector in [Some("gstormxun"), Some("Gstorm 迅"), None] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let path = root.join("player.json");
        let p = path.to_str().unwrap();
        let garage = root.join("player.json.garage.json");
        let mut profile = json!({"format":"openkart.profile/1","character":"dao","equipment":{"kartItemId":1602,"xunParts":{"wheel":30}}});
        if let Some(name) = selector {
            profile["kart"] = json!(name);
        }
        fs::write(&path, profile.to_string()).unwrap();
        let req = json!({"schema":"openkart.tune-compile/1","profile":profile,"kartId":"GstormXUN","kartItemId":1602,"changes":{"level":1}});
        let patch = run(
            root,
            &[
                "api", "tune", "compile", "--client", &data, "--region", "cn", "--input", "-",
            ],
            &req.to_string(),
            0,
        );
        preview_then_commit(
            root,
            &["api", "profile", "patch", "--profile", p, "--input", "-"],
            &patch.to_string(),
        );
        let read =
            || run(root, &["api", "profile", "read", "--profile", p], "", 0)["profile"].clone();
        assert_eq!(read()["equipment"]["xunParts"]["wheel"], 30);
        assert_eq!(read()["equipment"]["xunProgression"]["level"], 1);
        let edit = [
            "profile",
            "edit",
            "--client",
            &data,
            "--region",
            "cn",
            "--profile",
            p,
            "--level",
            "2",
            "--json",
        ];
        preview_then_commit(root, &edit, "");
        let saved = read();
        assert_eq!(saved["kart"], "GstormXUN");
        assert_eq!(saved["equipment"]["xunParts"]["wheel"], 30);
        assert_eq!(saved["equipment"]["xunProgression"]["level"], 2);
        let builds: Value = serde_json::from_slice(&fs::read(&garage).unwrap()).unwrap();
        assert_eq!(builds.as_object().unwrap().len(), 1);
        assert_eq!(builds["GstormXUN"]["equipment"]["kartItemId"], 1602);
        fs::write(&path, profile.to_string()).unwrap();
        let old = fs::read(&garage).unwrap();
        run(root, &edit, "", 2);
        assert_eq!(fs::read(&garage).unwrap(), old);
        assert_eq!(fs::read_to_string(&path).unwrap(), profile.to_string());
    }
}

#[test]
fn compat_v54_inline_build_survives_offline_swap_and_v60_case_change() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let file = root.join("player.json");
    let path = file.to_str().unwrap();
    fs::write(&file,json!({"format":"openkart.profile/1","kart":"gstormxun","equipment":{"kartItemId":1602,"xunParts":{"wheel":30}}}).to_string()).unwrap();
    for id in ["waveX", "GstormXUN"] {
        preview_then_commit(
            root,
            &[
                "profile",
                "edit",
                "--json",
                "--profile",
                path,
                "--set",
                &format!("kart={}", json!(id)),
            ],
            "",
        );
    }
    let read = run(root, &["api", "profile", "read", "--profile", path], "", 0);
    assert_eq!(read["profile"]["equipment"]["xunParts"]["wheel"], 30);
    let cars: Value =
        serde_json::from_slice(&fs::read(root.join("player.json.garage.json")).unwrap()).unwrap();
    assert_eq!(cars.as_object().unwrap().len(), 1);
    assert_eq!(cars["GstormXUN"]["equipment"]["kartItemId"], 1602);
    let schema = run(root, &["schema", "--command", "profile.edit"], "", 0);
    for action in ["reads", "writes"] {
        assert_eq!(schema["effects"][action], json!(["profile", "garage"]));
    }
    assert_eq!(schema["effects"]["dryRunWrites"], json!([]));
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn compat_v54_explanation_and_v60_row_patch_keep_the_same_build() {
    let data = std::env::var("OPENKART_TEST_P3563_DATA").unwrap();
    for (name, row, model, new_row) in [
        (Some("Gstorm 迅"), 1602, "GstormXUN", 1602),
        (None, 1604, "cottonXUN_20year", 1603),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let file = root.join("player.json");
        let garage = root.join("player.json.garage.json");
        let path = file.to_str().unwrap();
        let mut old = json!({"format":"openkart.profile/1","character":"dao","equipment":{"kartItemId":row,"xunParts":{"wheel":30}}});
        if let Some(id) = name {
            old["kart"] = json!(id);
        }
        let initial = old.to_string();
        fs::write(&file, &initial).unwrap();
        let row_arg = new_row.to_string();
        let args = [
            "profile",
            "edit",
            "--json",
            "--explain",
            "--profile",
            path,
            "--client",
            &data,
            "--region",
            "cn",
            "--kart-id",
            model,
            "--kart-item-id",
            &row_arg,
            "--level",
            "2",
        ];
        let direct = preview_then_commit(root, &args, "");
        let expected = (fs::read(&file).unwrap(), fs::read(&garage).unwrap());
        let builds: Value = serde_json::from_slice(&expected.1).unwrap();
        assert_eq!(builds.as_object().unwrap().len(), 1);
        assert_eq!(builds[model]["equipment"]["xunParts"]["wheel"], 30);
        assert_eq!(builds[model]["equipment"]["kartItemId"], new_row);
        for compile in [false, true] {
            fs::write(&file, &initial).unwrap();
            fs::remove_file(&garage).unwrap();
            let patch = if compile {
                let request = json!({"schema":"openkart.tune-compile/1","profile":old,"kartId":model,"kartItemId":new_row,"changes":{"level":2}});
                run(
                    root,
                    &[
                        "api", "tune", "compile", "--client", &data, "--region", "cn", "--input",
                        "-",
                    ],
                    &request.to_string(),
                    0,
                )
            } else {
                direct["explanation"]["patch"].clone()
            };
            let replay = preview_then_commit(
                root,
                &[
                    "api",
                    "profile",
                    "patch",
                    "--profile",
                    path,
                    "--input",
                    "-",
                    "--if-revision",
                    direct["revision"].as_str().unwrap(),
                ],
                &patch.to_string(),
            );
            assert_eq!(direct["resultRevision"], replay["resultRevision"]);
            assert_eq!(
                expected,
                (fs::read(&file).unwrap(), fs::read(&garage).unwrap())
            );
        }
    }
}

#[test]
#[ignore = "requires OPENKART_TEST_P3563_DATA"]
fn compat_v60_implicit_kart_uses_parked_research_for_preview_edit_and_compile() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let data = std::env::var("OPENKART_TEST_P3563_DATA").unwrap();
    let file = root.join("player.json");
    let path = file.to_str().unwrap();
    let garage = root.join("player.json.garage.json");
    let (_, cars) = two_karts(root);
    let mut cars: Value = serde_json::from_str(&cars).unwrap();
    cars["Gstorm 迅"] = cars.as_object_mut().unwrap().remove("GstormXUN").unwrap();
    cars["Gstorm 迅"]["equipment"]["xunProgression"]["research"] = json!(2);
    fs::write(&garage, cars.to_string()).unwrap();
    fs::write(
        &file,
        r#"{"format":"openkart.profile/1","character":"dao"}"#,
    )
    .unwrap();
    fs::write(
        root.join("broken"),
        "profile: player.json\ndefaults:\n  kart: GstormXUN\n",
    )
    .unwrap();
    let read = || run(root, &["api", "profile", "read"], "", 0)["profile"].clone();
    for flags in [
        &[][..],
        &["--kart", "GstormXUN"],
        &["--kart-item-id", "1602"],
    ] {
        let out = command(root)
            .env("HOME", root)
            .args([
                "run",
                "--dry-run",
                "--client",
                &data,
                "--region",
                "cn",
                "--track",
                "village_R01",
                "--ghost",
                "off",
                "--profile",
                path,
            ])
            .args(flags)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        let v: Value = serde_json::from_slice(&out.stdout).unwrap();
        let equipment = &v["race"]["profile"]["equipment"];
        assert_eq!(equipment["xunProgression"]["research"], 2);
        assert_eq!(equipment["xunParts"]["wheel"], 30);
    }
    let req = json!({"schema":"openkart.tune-compile/1","profile":read(),"kartId":"GstormXUN","kartItemId":1602,"changes":{"level":5}});
    let patch = run(
        root,
        &[
            "api", "tune", "compile", "--client", &data, "--region", "cn", "--input", "-",
        ],
        &req.to_string(),
        0,
    );
    assert_eq!(patch["set"]["equipment.xunProgression"]["research"], 2);
    preview_then_commit(
        root,
        &[
            "profile",
            "edit",
            "--profile",
            path,
            "--client",
            &data,
            "--region",
            "cn",
            "--json",
            "--level",
            "5",
        ],
        "",
    );
    assert_eq!(read()["equipment"]["xunProgression"]["research"], 2);
    assert_eq!(read()["equipment"]["xunParts"]["wheel"], 30);
    assert!(!fs::read_to_string(garage).unwrap().contains("Gstorm 迅"));
}
