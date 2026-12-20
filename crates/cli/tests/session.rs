//! Exercise the documented launcher without a pack or a running desktop.
use std::{fs, process::Command};

const BIN: &str = env!("CARGO_BIN_EXE_openkart");

#[test]
fn launcher_gets_a_versioned_handshake_and_terminal_error_on_its_own_pipe() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("session.py"),
        include_str!("../../../examples/session.py"),
    )
    .unwrap();
    let result=Command::new(if cfg!(windows){"python"}else{"python3"})
        .current_dir(root).env("OPENKART_GHOST_DIR",root.join("ghosts"))
        .args(["-B","-c",r#"
import session, sys
for scope in ["lifecycle", "drive"]:
    events = []
    rc = session.watch(sys.argv[1], ["--events-scope",scope,"--headless","--client","missing"], events.append)
    assert rc == 1 and [e["type"] for e in events] == ["hello", "end"]
    hello, end = events
    assert hello["scope"] == scope and hello["capabilities"] == hello["scopes"][scope]
    assert hello["clock"] == "fixed" and end["episode"] == 0 and end["outcome"] == "error"
    assert "missing" not in str(events)
"#,BIN]).output().unwrap();
    assert!(result.status.success(), "{result:?}");
    assert!(result.stdout.is_empty());
    assert!(!root.join("ghosts").exists());
}

#[test]
fn event_transport_does_not_take_over_standard_streams_or_legacy_commands() {
    let tmp = tempfile::tempdir().unwrap();
    for endpoint in ["0", "1", "2"] {
        let result = Command::new(BIN)
            .env("OPENKART_GHOST_DIR", tmp.path().join("ghosts"))
            .args(["session", "--events-v1", endpoint])
            .output()
            .unwrap();
        assert_eq!(result.status.code(), Some(1));
        assert!(result.stdout.is_empty());
        assert!(String::from_utf8_lossy(&result.stderr).contains("dedicated"));
    }
    for args in [["run", "--events-v1", "3"], ["api", "session", "--json"]] {
        let result = Command::new(BIN)
            .env("OPENKART_GHOST_DIR", tmp.path().join("ghosts"))
            .args(args)
            .output()
            .unwrap();
        assert_eq!(result.status.code(), Some(2));
        assert!(result.stdout.is_empty());
    }
}

#[cfg(unix)]
#[test]
fn rejects_files_readers_and_duplicate_standard_pipes() {
    let tmp = tempfile::tempdir().unwrap();
    let result = Command::new("python3")
        .current_dir(tmp.path())
        .env("OPENKART_GHOST_DIR", tmp.path().join("ghosts"))
        .args([
            "-c",
            r#"
import os, subprocess, sys
r, w = os.pipe()
with open("untouched","wb") as output:
    for fd in [output.fileno(), r, w]:
        proc = subprocess.run([sys.argv[1],"session","--events-v1",str(fd)],
            pass_fds=(fd,), stdout=w, stderr=subprocess.PIPE, timeout=10)
        assert proc.returncode == 1 and b"dedicated" in proc.stderr, proc
os.close(w)
assert os.read(r,1) == b"" and os.stat("untouched").st_size == 0
"#,
            BIN,
        ])
        .output()
        .unwrap();
    assert!(result.status.success(), "{result:?}");
}

#[test]
fn preview_has_its_own_discovery_and_requires_a_desktop_endpoint() {
    let root = tempfile::tempdir().unwrap();
    let invoke = |args: &[&str]| {
        Command::new(BIN)
            .current_dir(root.path())
            .env("OPENKART_GHOST_DIR", root.path().join("ghosts"))
            .args(args)
            .output()
            .unwrap()
    };
    let schema = invoke(&["schema", "--command", "session", "--json"]);
    assert!(schema.status.success());
    let leaf: serde_json::Value = serde_json::from_slice(&schema.stdout).unwrap();
    assert_eq!(leaf["preview"]["schema"], "openkart.preview/1");
    assert_eq!(leaf["eventStream"]["schema"], "openkart.session/1");
    assert_eq!(leaf["preview"]["frameBytes"], 64);
    assert_eq!(leaf["preview"]["releaseBytes"], 24);
    assert_eq!(leaf["preview"]["slots"], 3);
    assert_eq!(
        leaf["preview"]["backends"].as_array().unwrap().is_empty(),
        !cfg!(any(target_os = "macos", target_os = "linux", windows))
    );
    if cfg!(target_os = "linux") {
        assert_eq!(leaf["preview"]["backends"][0], "vulkanOpaqueFd");
        assert_eq!(leaf["preview"]["packetBytes"], 112);
        assert_eq!(leaf["preview"]["transport"], "unixSeqpacket");
    }
    for args in [
        &["session"][..],
        &["session", "--preview-v1", "invalid", "--headless"],
        &[
            "session",
            "--preview-v1",
            "invalid",
            "--events-scope",
            "drive",
        ],
        &["run", "--preview-v1", "invalid"],
    ] {
        let result = invoke(args);
        assert_eq!(result.status.code(), Some(2), "{args:?}");
        assert!(result.stdout.is_empty());
    }
    let result = invoke(&["session", "--preview-v1", "invalid"]);
    assert_eq!(result.status.code(), Some(1));
    assert!(result.stdout.is_empty());
    assert!(String::from_utf8_lossy(&result.stderr).contains("preview"));
    assert_eq!(fs::read_dir(root.path()).unwrap().count(), 0);
}
