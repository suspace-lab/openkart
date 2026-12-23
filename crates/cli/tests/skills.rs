//! Exercise the installed file and guide without a home directory or Data pack.
use clap::Parser;
use serde_json::Value;
use std::{collections::BTreeSet, fs, path::Path, process::Command};

fn invoke(root: &Path, args: &[&str], status: i32) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_openkart"))
        .args(args)
        .current_dir(root)
        .env_remove("HOME")
        .env_remove("USERPROFILE")
        .env("OPENKART_CONFIG", root.join("broken.yaml"))
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(status), "{args:?}: {out:?}");
    let (data, empty) = if status == 0 {
        (out.stdout, out.stderr)
    } else {
        (out.stderr, out.stdout)
    };
    assert!(empty.is_empty(), "{args:?}: {empty:?}");
    String::from_utf8(data).unwrap()
}

#[test]
fn install_is_explicit_repeatable_and_preserves_edits() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    fs::write(root.join("broken.yaml"), "[").unwrap();
    invoke(root, &["skills", "install"], 2);
    invoke(root, &["--config", "broken.yaml", "skills", "get"], 2);
    invoke(
        root,
        &["skills", "install", "unused", "--config", "broken.yaml"],
        2,
    );
    let stub = invoke(root, &["skills", "get", "--stub"], 0);
    assert_eq!(fs::read_dir(root).unwrap().count(), 1);
    let normalized = stub.replace("\r\n", "\n");
    let header = normalized
        .strip_prefix("---\n")
        .unwrap()
        .split_once("\n---\n")
        .unwrap()
        .0;
    let meta: Value = serde_yaml::from_str(header).unwrap();
    assert_eq!(meta["name"], "openkart");
    assert!(!meta["description"].as_str().unwrap().trim().is_empty());

    for dir in [".agents/skills", "custom agent/skills"] {
        let args = ["skills", "install", dir];
        let path = root.join(dir).join("openkart/SKILL.md");
        invoke(root, &args, 0);
        assert_eq!(fs::read_to_string(&path).unwrap(), stub);
        let sibling = path.with_file_name("notes.md");
        fs::write(&sibling, "mine").unwrap();
        let before = path.metadata().unwrap().modified().unwrap();
        invoke(root, &args, 0);
        assert_eq!(path.metadata().unwrap().modified().unwrap(), before);
        let edited = stub.replacen("openkart", "my-skill", 1);
        fs::write(&path, &edited).unwrap();
        assert!(invoke(root, &args, 1).contains("skills get --stub"));
        assert_eq!(fs::read_to_string(path).unwrap(), edited);
        assert_eq!(fs::read_to_string(sibling).unwrap(), "mine");
    }
}

#[cfg(unix)]
#[test]
fn install_does_not_follow_skill_links() {
    use std::os::unix::fs::symlink;
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let dir = root.join("openkart");
    let target = root.join("other");
    let args = ["skills", "install", "."];
    fs::create_dir(&target).unwrap();
    symlink(&target, &dir).unwrap();
    invoke(root, &args, 1);
    assert!(!target.join("SKILL.md").exists());
    fs::remove_file(&dir).unwrap();
    fs::create_dir(&dir).unwrap();
    symlink(target.join("missing"), dir.join("SKILL.md")).unwrap();
    invoke(root, &args, 1);
    assert!(dir.join("SKILL.md").is_symlink());
    assert!(!target.join("missing").exists());
}

#[test]
fn guide_routes_public_families_and_examples_parse() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let stub = invoke(root, &["skills", "get", "--stub"], 0);
    let guide = invoke(root, &["skills", "get"], 0).replace("\r\n", "\n");
    assert!(guide.starts_with(concat!("# OpenKart ", env!("CARGO_PKG_VERSION"), "\n")));
    assert!(stub.contains("`openkart skills get`"));
    for hint in [
        "--kart-item-id",
        "OPENKART_GHOST_DIR",
        "api.config.patch",
        "`client`",
        "`region`",
        "$HOME/.local/bin/openkart",
        r"%LOCALAPPDATA%\OpenKart\bin\openkart.exe",
        "OPENKART_INSTALL_DIR",
        "install.ps1",
        "install.sh",
    ] {
        assert!(stub.contains(hint), "stub is missing {hint:?}");
    }
    for hint in [
        "--story list",
        "--connect HOST:PORT",
        "--record FILE",
        "api replay inspect --file FILE",
        "$HOME/.local/bin/openkart",
        r"%LOCALAPPDATA%\OpenKart\bin\openkart.exe",
        "OPENKART_INSTALL_DIR",
        "user `PATH`",
        "only\nprints a `PATH` hint",
    ] {
        assert!(guide.contains(hint), "guide is missing {hint:?}");
    }

    // Each player command and each api group needs a route, not a list of every leaf.
    let index: Value = serde_json::from_str(&invoke(root, &["schema"], 0)).unwrap();
    fn family(path: &str) -> String {
        let depth = if path.starts_with("api.") { 2 } else { 1 };
        path.split('.').take(depth).collect::<Vec<_>>().join(" ")
    }
    let mut missing = BTreeSet::new();
    for entry in index["commands"].as_array().unwrap() {
        missing.insert(family(entry["path"].as_str().unwrap()));
    }

    // Keep examples as complete inline argv with single-token placeholders.
    // Parse every example, executing only offline schema lookups.
    for doc in [&stub, &guide] {
        for code in doc.split('`').skip(1).step_by(2) {
            if code.starts_with("docs/") {
                assert!(
                    Path::new(env!("CARGO_MANIFEST_DIR"))
                        .join("../..")
                        .join(code)
                        .is_file(),
                    "{code}"
                );
            }
            if !code.starts_with("openkart ") {
                continue;
            }
            let argv: Vec<_> = code.split_whitespace().collect();
            if let Err(err) = openkart_cli::Cli::try_parse_from(&argv) {
                assert_eq!(err.exit_code(), 0, "{code}: {err}");
            }
            let args = &argv[1..];
            if args[0] == "schema" {
                invoke(root, args, 0);
            }
            let route = match args {
                ["schema", "--command", path] => family(path),
                ["api", group, ..] => format!("api {group}"),
                _ => args[0].to_owned(),
            };
            missing.remove(&route);
        }
    }
    assert!(missing.is_empty(), "review agent routing for {missing:?}");
}
