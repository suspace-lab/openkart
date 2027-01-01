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
import io, json, session, sys
# Lifecycle-only peers can omit the optional drive schema.
messages = [dict(schema=session.SESSION, type=kind, seq=i, sessionId=1, scope="lifecycle")
            for i,kind in enumerate(["hello","end"])]
session.consume(io.BytesIO(b"".join(json.dumps(m).encode()+b"\n" for m in messages)), 1, lambda e: None, "lifecycle")
for scope in ["lifecycle", "drive"]:
    events = []
    rc = session.watch(sys.argv[1], ["--events-scope",scope,"--headless","--client","missing"], events.append)
    assert rc == 1 and [e["type"] for e in events] == ["hello", "end"]
    hello, end = events
    assert hello["scope"] == scope and hello["capabilities"] == hello["scopes"][scope]
    assert hello["clock"] == "fixed" and end["episode"] == 0 and end["outcome"] == "error"
    assert end["hostCalls"] == end["episodeAdvances"] == 0
    assert end["observationComplete"] and not end["summaryWritten"]
    assert all(e["simMs"] == 0 for e in events)
    assert "missing" not in str(events)
records=[]
assert session.watch(sys.argv[1],["--events-scope","lifecycle","--events-extra","edges","--events-extra","wheels","--events-extra","hud","--events-hz","hud=60","--headless","--client","missing"],records.append)==1
hello=records[0]
assert [(t["topic"], t["hz"]) for t in hello["topics"]]==[("lifecycle",None),("hud",60),("edges",None),("wheels",20)]
assert hello["topics"][-1]["stability"]=="experimental"
assert session.watch(sys.argv[1], ["--unknown-option"], lambda e: None) == 2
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
r2,w2 = os.pipe()
os.close(r2)
proc = subprocess.run([sys.argv[1],"session","--events-v1",str(w2),"--client","missing"],
    pass_fds=(w2,), capture_output=True, timeout=10)
os.close(w2)
assert proc.returncode == 1 and b"session hello" in proc.stderr, proc
assert os.read(r,1) == b"" and os.stat("untouched").st_size == 0
"#,
            BIN,
        ])
        .output()
        .unwrap();
    assert!(result.status.success(), "{result:?}");
}

#[test]
fn preview_and_viewer_discovery_match_session_requirements() {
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
    assert!(!leaf["flags"]
        .as_array()
        .unwrap()
        .iter()
        .any(|a| a["name"] == "--screenshot"));
    assert_eq!(leaf["preview"]["schema"], "openkart.preview/1");
    assert_eq!(leaf["eventStream"]["schema"], "openkart.session/1");
    assert_eq!(leaf["eventStream"]["driveSchema"], "openkart.drive/1");
    assert_eq!(leaf["eventStream"]["defaultScope"], "drive");
    assert_eq!(leaf["hosted"]["stability"], "experimental");
    assert_eq!(leaf["preview"]["frameBytes"], 64);
    assert_eq!(leaf["preview"]["releaseBytes"], 24);
    assert_eq!(leaf["preview"]["slots"], 3);
    assert_eq!(
        leaf["preview"]["hosted"]["showroomAlpha"],
        if cfg!(target_os = "macos") {
            "premultiplied"
        } else {
            "unspecified"
        }
    );
    assert_eq!(leaf["preview"]["desktopOnly"], false);
    assert_eq!(
        leaf["hosted"]["liveRequires"],
        serde_json::json!(["--input-v1"])
    );
    let control = &leaf["control"];
    assert!(control["replayOperations"]
        .as_array()
        .unwrap()
        .iter()
        .any(|op| op == "selectRider"));
    assert_eq!(control["args"]["selectRider"], serde_json::json!(["rider"]));
    let set_display = control["args"]["setDisplay"].as_array().unwrap();
    for field in [
        "kart",
        "character",
        "petId?",
        "flyingPetId?",
        "wrapId?",
        "tailLightId?",
        "exhaustId?",
        "transformPreview?",
    ] {
        assert!(
            set_display.iter().any(|v| v == field),
            "missing {field} in setDisplay schema"
        );
    }
    assert_eq!(
        control["viewerResponseFields"],
        serde_json::json!(["revision", "firstSequence"])
    );
    if cfg!(windows) {
        assert_eq!(leaf["preview"]["backends"][0], "dx12SharedHandle");
    }
    if cfg!(target_os = "macos") {
        assert_eq!(leaf["preview"]["backends"][0], "metalIOSurface");
    }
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

#[test]
fn reject_capture_before_opening_endpoints_or_touching_siblings() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("frame.png"), b"sentinel").unwrap();
    for (args, status) in [
        (
            &["session", "--events-v1", "1", "--screenshot", "other.png"][..],
            2,
        ),
        (&["run", "--dry-run", "--screenshot", "other.png"], 2),
        (&["run", "--dry-run", "--ticks", "1"], 1),
        (&["run", "--screenshot", "frame.png"], 1),
        (&["--screenshot", "missing/new.png"], 1),
        (&["run", "--records", "off", "--ghost", "best"], 1),
    ] {
        let result = Command::new(BIN)
            .current_dir(root)
            .env("OPENKART_GHOST_DIR", root.join("records"))
            .env("OPENKART_CONFIG", root.join("config.yaml"))
            .env("OPENKART_CAPTURE_LOADING_STAGES", "1")
            .args(args)
            .output()
            .unwrap();
        assert_eq!(result.status.code(), Some(status), "{args:?} {result:?}");
    }
    assert_eq!(fs::read(root.join("frame.png")).unwrap(), b"sentinel");
    assert_eq!(fs::read_dir(root).unwrap().count(), 1);
}

#[cfg(unix)]
#[test]
#[ignore = "requires a local pack"]
fn one_tick_and_a_closed_stdout_preserve_the_session_result() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let result = Command::new("python3")
        .current_dir(root)
        .env("OPENKART_CONFIG", root.join("config.yaml"))
        .env("OPENKART_GHOST_DIR", root.join("records"))
        .env("HOME", root)
        .args([
            "-c",
            r#"
import json, os, subprocess, sys
for broken in [False, True]:
    r, w = os.pipe()
    with os.fdopen(r, "rb") as events:
        child = subprocess.Popen([sys.argv[1], "session", "--events-v1", str(w),
            "--headless", "--ticks", "1", "--client", sys.argv[2]], pass_fds=(w,),
            stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        os.close(w)
        if broken:
            child.stdout.close()
        out, err = child.communicate(timeout=45)
        records = list(map(json.loads, events))
    assert [e["type"] for e in records] == ["hello","ready","started","step","end"]
    assert all(e["episode"] == e["simMs"] == 0 for e in records)
    step, end = records[-2:]
    assert step["status"]["ticks"] == 0 and step["status"]["truncated"]
    assert end["hostCalls"] == 1 and end["episodeAdvances"] == 0
    assert end["outcome"] == "tickLimit" and end["summaryWritten"] == (not broken)
    assert child.returncode == int(broken)
    if broken:
        assert b"summary delivery failed" in err and b"panicked" not in err
    else:
        assert json.loads(out)["ticks"] == 1
"#,
            BIN,
        ])
        .arg(std::env::var_os("OPENKART_TEST_DATA").unwrap())
        .output()
        .unwrap();
    assert!(result.status.success(), "{result:?}");
    assert_eq!(fs::read_dir(root).unwrap().count(), 0);
}

#[test]
fn reject_invalid_subscriptions_and_channel_dependencies_before_loading() {
    let tmp = tempfile::tempdir().unwrap();
    for args in [
        &["--events-v1", "3", "--events-hz", "hud=20"][..],
        &[
            "--events-v1",
            "3",
            "--events-extra",
            "hud",
            "--events-hz",
            "hud=0",
        ],
        &[
            "--events-v1",
            "3",
            "--events-extra",
            "edges",
            "--events-hz",
            "edges=10",
        ],
        &[
            "--events-v1",
            "3",
            "--events-extra",
            "hud",
            "--events-hz",
            "hud=1",
            "--events-hz",
            "hud=2",
        ],
        &[
            "--events-v1",
            "3",
            "--events-extra",
            "wheels",
            "--events-hz",
            "wheels=61",
        ],
        &["--events-v1", "3", "--events-extra", "future"],
        &["--events-v1", "3", "--input-v1", "4"],
        &["--preview-v1", "3", "--control-v1", "4"],
        &["--events-v1", "3", "--control-v1", "4", "--headless"],
    ] {
        let r = Command::new(BIN)
            .env("OPENKART_GHOST_DIR", tmp.path().join("records"))
            .current_dir(tmp.path())
            .arg("session")
            .args(args)
            .output()
            .unwrap();
        assert_eq!(r.status.code(), Some(2), "{args:?} {r:?}");
    }
    for topic in ["hud", "edges", "wheels", "control", "input"] {
        let schema = format!("openkart.{topic}/1");
        let r = Command::new(BIN)
            .env("OPENKART_GHOST_DIR", tmp.path().join("records"))
            .current_dir(tmp.path())
            .args(["schema", "--protocol", &schema, "--json"])
            .output()
            .unwrap();
        assert!(r.status.success());
        let v: serde_json::Value = serde_json::from_slice(&r.stdout).unwrap();
        assert_eq!(v["schema"], schema);
        let expected = match topic {
            "hud" | "edges" => "stable",
            _ => "experimental",
        };
        assert_eq!(v["stability"], expected, "{schema}");
    }
}

#[cfg(unix)]
#[test]
fn duplex_endpoint_binding_is_explicit_and_defaults_records_off() {
    let tmp = tempfile::tempdir().unwrap();
    let result=Command::new("python3").current_dir(tmp.path())
        .env("OPENKART_GHOST_DIR",tmp.path().join("records"))
        .env("OPENKART_CONFIG",tmp.path().join("config.yaml"))
        .args(["-B","-c",r#"
import json, os, socket, subprocess, sys
a,control=socket.socketpair()
b,inp=socket.socketpair()
r,w=os.pipe()
alias=os.dup(control.fileno())
for fd in [alias, w, inp.fileno()]:
    child=subprocess.run([sys.argv[1],"session","--events-v1",str(w),"--control-v1",str(control.fileno()),"--input-v1",str(fd),"--client","missing","--ghost","best"],
        capture_output=True, pass_fds=(control.fileno(),fd,w),timeout=10)
    assert child.returncode==1, child
    assert (b"separate dedicated" if fd!=inp.fileno() else b"requires --records local") in child.stderr,child
control.close()
inp.close()
os.close(alias)
os.close(w)
events=[json.loads(line) for line in os.fdopen(r)]
assert [e["type"] for e in events]==["hello","end"]
assert events[0]["control"] and events[0]["input"]
for sock,topic in [(a,"control"),(b,"input")]:
    hello=json.loads(sock.makefile("rb").readline())
    assert hello["launchId"]==events[0]["launchId"]
    assert hello["schema"]=="openkart."+topic+"/1"
"#,BIN]).output().unwrap();
    assert!(result.status.success(), "{result:?}");
    assert!(!tmp.path().join("records").exists());
}
