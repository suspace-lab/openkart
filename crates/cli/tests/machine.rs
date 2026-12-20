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
        1
    );
    for item in commands {
        let path = item["path"].as_str().unwrap();
        let leaf = invoke(root, &["--json", "schema", "--command", path], 0);
        assert_eq!(leaf["command"], json!(path.split('.').collect::<Vec<_>>()));
        assert_eq!(leaf["protocol"], item["protocol"]);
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
        invoke(
            root,
            &["schema", "--command", "api.profile.patch", "--json"],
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
            invoke(root, &["api", "profile", "read", "--profile", "loop"], 6)["code"],
            "io_error"
        );
    }
}
