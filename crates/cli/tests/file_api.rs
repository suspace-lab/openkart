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
    let compact =
        r#"{"format":"openkart.profile/1","kart":"example","equipment":{"plateId":"007"}}"#;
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
    assert_eq!(fs::read_dir(root).unwrap().count(), 2);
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
        json!({"kart":"other"}),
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
    assert_eq!(fs::read_dir(root).unwrap().count(), 2);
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
    assert_eq!(saved["equipment"], json!({"plateId":42,"colorId":3}));
    assert!(saved.get("kart").is_none());
    assert_eq!(fs::read_to_string(settings).unwrap(), yaml);
    assert_eq!(fs::read_dir(root).unwrap().count(), 2);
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
