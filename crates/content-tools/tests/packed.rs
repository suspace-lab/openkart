#![cfg(unix)]
use openkart_archive::vfs::{
    crc32c,
    manifest::Manifest,
    pack::{self, Input},
    sha256,
};
use openkart_content::{storage::*, LooseSource, PackedSource};
use openkart_content_tools::{inspect, pack, verify};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};
use tempfile::TempDir;
const DOC: &str = include_str!("../../../docs/content-v1/example.md");
const PIN: &str = "fb9b7a0fcf7c3ad7c2f48459db240e87eac512e748402790d72dc6f96e0b022d";
fn fixture() -> (TempDir, PathBuf, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("src");
    let out = tmp.path().join("packed");
    let script = DOC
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
    pack(&src, &out).unwrap();
    (tmp, src, out)
}
#[test]
fn exact_vectors_repeatability_and_selection() {
    let (tmp, src, out) = fixture();
    let second = tmp.path().join("second");
    let loose = LooseSource::open(&src).unwrap().discover().unwrap();
    let verified = verify(&out).unwrap();
    let expected = loose.validate().unwrap();
    assert_eq!(verified.files, expected.files);
    assert_eq!(verified.files.len(), 11);
    assert_eq!(verified.report.packlets, 6);
    verified.verify(&expected.report.package_sha256).unwrap();
    assert_eq!(verified.report.manifest_sha256.as_deref(), Some(PIN));
    let packed = PackedSource::open_pinned(&out, PIN)
        .unwrap()
        .discover()
        .unwrap();
    assert!(PackedSource::open_pinned(&out, &"0".repeat(64)).is_err());
    assert_eq!(loose.catalog(), packed.catalog());
    assert_eq!(
        loose
            .catalog()
            .select(Some("ring"), Some("box"), Some("pilot"))
            .unwrap(),
        packed
            .catalog()
            .select(Some("ring"), Some("box"), Some("pilot"))
            .unwrap()
    );
    for (path, row) in expected.files.iter().rev() {
        let bytes = fs::read(src.join(path)).unwrap();
        assert_eq!(packed.read(path, row.length).unwrap(), bytes);
        fs::remove_file(src.join(path)).unwrap();
        fs::write(src.join(path), bytes).unwrap();
    }
    pack(&src, &second).unwrap();
    for line in DOC
        .split("## Packed vectors")
        .nth(1)
        .unwrap()
        .split("```text\n")
        .nth(1)
        .unwrap()
        .split("```")
        .next()
        .unwrap()
        .lines()
    {
        let v: Vec<_> = line.split_whitespace().collect();
        let hash = v.last().unwrap();
        let name = if v[0] == "manifest" {
            MANIFEST.to_owned()
        } else {
            format!("packlets/{hash}.okpk")
        };
        let bytes = fs::read(out.join(&name)).unwrap();
        assert_eq!(bytes.len().to_string(), v[v.len() - 2]);
        assert_eq!(hex(&sha256(&bytes)), *hash);
        assert_eq!(bytes, fs::read(second.join(name)).unwrap());
    }
}
#[test]
fn corrupt_headers_tables_payload_and_inventory() {
    let (_tmp, _, out) = fixture();
    let path = out.join(MANIFEST);
    let bytes = fs::read(&path).unwrap();
    for i in [
        0,
        4,
        6,
        9,
        24,
        56,
        24 + 80 * 6 + 20,
        24 + 80 * 6 + 56 * 12 + 2,
        bytes.len() - 1,
    ] {
        let mut bad = bytes.clone();
        bad[i] ^= 128;
        fs::write(&path, bad).unwrap();
        assert!(verify(&out).is_err(), "offset {i}");
    }
    for len in [0, 23, bytes.len() - 1] {
        fs::write(&path, &bytes[..len]).unwrap();
        assert!(verify(&out).is_err());
    }
    fs::write(&path, &bytes).unwrap();
    let file = out.join(filename(&bytes[56..88].try_into().unwrap()));
    let wire = fs::read(&file).unwrap();
    for i in [0, 4, wire.len() - 1] {
        let mut bad = wire.clone();
        bad[i] ^= 1;
        fs::write(&file, bad).unwrap();
        assert!(verify(&out).is_err());
    }
    fs::write(&file, &wire[..wire.len() - 1]).unwrap();
    assert!(verify(&out).is_err());
    fs::remove_file(&file).unwrap();
    assert!(verify(&out).is_err());
    fs::write(&file, &wire).unwrap();
    fs::write(out.join(filename(&[0; 32])), wire).unwrap();
    assert!(verify(&out).is_err());
}

// Rebuild the index member and its enclosing tables so failures reach the logical checks.
fn forge(out: &Path, change: impl FnOnce(&mut Index)) {
    let path = out.join(MANIFEST);
    let mut b = fs::read(&path).unwrap();
    b[..6].copy_from_slice(b"WKRM\x02\0");
    let mut m = Manifest::parse(&b).unwrap();
    let p = &mut m.packlets[0];
    let old = out.join(filename(&p.wire_sha256));
    let mut index: Index = serde_json::from_slice(&fs::read(&old).unwrap()[4096..]).unwrap();
    change(&mut index);
    let raw = index.encode().unwrap();
    let (mut wire, entries) = pack::build(
        &[Input {
            codec: pack::STORE,
            raw_len: raw.len() as u32,
        }],
        &raw,
        pack::encode_zstd,
    )
    .unwrap();
    wire[..4].copy_from_slice(b"OKPK");
    p.wire_len = wire.len() as u32;
    p.wire_sha256 = sha256(&wire);
    p.content_merkle_root = pack::merkle_root([entries[0].sha256]);
    let blob = &mut m.blobs[0];
    blob.crc32c = crc32c(&raw);
    blob.sha256 = entries[0].sha256;
    blob.raw_len = raw.len() as u32;
    blob.wire_stored_len = blob.raw_len;
    fs::remove_file(old).unwrap();
    fs::write(out.join(filename(&p.wire_sha256)), wire).unwrap();
    let mut b = m.encode().unwrap();
    b[..6].copy_from_slice(b"OKRM\x01\0");
    fs::write(path, b).unwrap();
}
#[test]
fn forged_logical_index() {
    let (_tmp, _, out) = fixture();
    forge(&out, |i| i.files[0].sha256 = "0".repeat(64));
    assert_eq!(verify(&out).unwrap_err().code, "digest_mismatch");
    forge(&out, |i| i.files[0].path = i.files[1].path.clone());
    assert_eq!(verify(&out).unwrap_err().code, "invalid_archive");
    forge(&out, |i| i.files[0].path = "../escape".into());
    assert_eq!(verify(&out).unwrap_err().code, "unsafe_path");
}
#[test]
fn validation_precedes_publication() {
    let (tmp, src, out) = fixture();
    assert_eq!(pack(&src, &out).unwrap_err().code, "already_exists");
    assert_eq!(
        pack(&src, src.join("child")).unwrap_err().code,
        "unsafe_target"
    );
    let p = src.join("meta/package.json");
    let mut doc: serde_json::Value = serde_json::from_slice(&fs::read(&p).unwrap()).unwrap();
    doc["dependencies"] =
        serde_json::json!([{"id":"other.demo","version":"1.0.0","sha256":"0".repeat(64)}]);
    fs::write(p, doc.to_string()).unwrap();
    let dest = tmp.path().join("bad");
    assert_eq!(pack(&src, &dest).unwrap_err().code, "missing_asset");
    assert!(!dest.exists());
    assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 2);
    inspect(out).unwrap().validate().unwrap();
}

#[test]
fn repeated_chunks_across_tracks_and_exact_boundary() {
    let (tmp, src, _) = fixture();
    let dir = src.join("tracks/ring");
    let mut wav = b"RIFF".to_vec();
    let length = 3 * CHUNK;
    wav.extend_from_slice(&((length - 8) as u32).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    wav.extend_from_slice(&44100_u32.to_le_bytes());
    wav.extend_from_slice(&88200_u32.to_le_bytes());
    wav.extend_from_slice(b"\x02\0\x10\0data");
    wav.extend_from_slice(&((length - 44) as u32).to_le_bytes());
    wav.resize(length, 0);
    fs::write(dir.join("music.wav"), &wav).unwrap();
    let mut track: serde_json::Value =
        serde_json::from_slice(&fs::read(dir.join("track.json")).unwrap()).unwrap();
    track["music"] = "music.wav".into();
    fs::write(dir.join("track.json"), track.to_string()).unwrap();
    let other = src.join("tracks/second");
    fs::create_dir(&other).unwrap();
    for entry in fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        fs::copy(entry.path(), other.join(entry.file_name())).unwrap();
    }
    track["id"] = "second".into();
    fs::write(other.join("track.json"), track.to_string()).unwrap();
    let meta = src.join("meta/package.json");
    let mut package: serde_json::Value = serde_json::from_slice(&fs::read(&meta).unwrap()).unwrap();
    package["tracks"] = serde_json::json!(["ring", "second"]);
    fs::write(meta, package.to_string()).unwrap();
    let dest = tmp.path().join("shared");
    pack(src, &dest).unwrap();
    let source = PackedSource::open(&dest).unwrap();
    for id in ["ring", "second"] {
        assert_eq!(
            source
                .read(&format!("tracks/{id}/music.wav"), length as u64)
                .unwrap(),
            wav
        );
    }
    let mut bytes = fs::read(dest.join(MANIFEST)).unwrap();
    bytes[..6].copy_from_slice(b"WKRM\x02\0");
    let m = Manifest::parse(&bytes).unwrap();
    let zeros = sha256(&wav[CHUNK..2 * CHUNK]);
    let matches = m
        .blobs
        .iter()
        .filter(|b| b.sha256 == zeros)
        .collect::<Vec<_>>();
    assert_eq!(matches.len(), 1);
    assert_eq!(m.packlets[matches[0].packlet_id as usize].domain, 10);
}

#[test]
fn lazy_media_and_manifest_table_disagreement() {
    let (_tmp, _, out) = fixture();
    let path = out.join(MANIFEST);
    let mut bytes = fs::read(&path).unwrap();
    let hash = bytes[24 + 4 * 80 + 32..24 + 4 * 80 + 64]
        .try_into()
        .unwrap();
    let scene = out.join(filename(&hash));
    let wire = fs::read(&scene).unwrap();
    let mut bad = wire.clone();
    bad[4096] ^= 1;
    fs::write(&scene, bad).unwrap();
    let collection = inspect(&out).unwrap();
    assert_eq!(collection.validate().unwrap_err().code, "digest_mismatch");
    fs::write(scene, wire).unwrap();
    // Shorten only the scene's stored length in OKRM, preserving the OKPK hash.
    let offset = 24 + 80 * 6 + 24 * 8 + 12;
    bytes[offset] -= 1;
    fs::write(path, bytes).unwrap();
    assert_eq!(verify(out).unwrap_err().code, "invalid_archive");
}

#[test]
fn exact_leaves_roundtrip_and_pin_checks() {
    use openkart_content::Collection;
    use serde_json::{json, Value};
    let (tmp, src, _) = fixture();
    assert!(Command::new("python3")
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tools/content-test-leaves.py"
        ))
        .arg(&src)
        .status()
        .unwrap()
        .success());
    let out = tmp.path().join("release");
    let packed = pack(&src, &out).unwrap();
    assert_eq!(packed.files.len(), 13);
    let loose = Collection::open(&src).unwrap();
    let expected = loose.prepare(None, None, None, None).unwrap();
    assert_eq!(
        expected.ids,
        [
            "example.ring/ring",
            "example.vehicle/box",
            "example.rider/pilot"
        ]
    );
    let release = inspect(&out).unwrap();
    let loaded = release
        .prepare(
            Some("ring"),
            Some("example.vehicle/box"),
            Some("pilot"),
            None,
        )
        .unwrap();
    assert_eq!(loaded.ids, expected.ids);
    assert_eq!(loaded.package_pins, expected.package_pins);
    assert_eq!(
        loaded.identity(&[0.; 12], 3000).unwrap(),
        expected.identity(&[0.; 12], 3000).unwrap()
    );
    let path = src.join("meta/package.json");
    let mut doc: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    doc["dependencies"][0]["version"] = json!("2.0.0");
    fs::write(&path, doc.to_string()).unwrap();
    assert_eq!(
        Collection::open(&src).err().unwrap().code,
        "dependency_mismatch"
    );
    doc["dependencies"][0]["version"] = json!("1.0.0");
    doc["dependencies"][0]["sha256"] = json!("0".repeat(64));
    fs::write(&path, doc.to_string()).unwrap();
    let c = Collection::open(&src).unwrap();
    assert_eq!(
        c.prepare(None, None, None, None).err().unwrap().code,
        "dependency_mismatch"
    );
    assert_eq!(c.validate().unwrap_err().code, "dependency_mismatch");
    forge(&out, |index| {
        let row = index
            .files
            .iter_mut()
            .find(|r| r.path.ends_with("/model.glb") && r.path.starts_with("deps/"))
            .unwrap();
        row.sha256 = "0".repeat(64);
    });
    assert_eq!(
        inspect(&out)
            .unwrap()
            .prepare(None, None, None, None)
            .err()
            .unwrap()
            .code,
        "dependency_mismatch"
    );
}

#[test]
fn command_errors_are_machine_readable() {
    let tmp = tempfile::tempdir().unwrap();
    for (args, status, code) in [
        (vec!["pack"], 2, "usage"),
        (vec!["verify", "missing"], 3, "not_found"),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_openkart-content-tools"))
            .args(&args)
            .current_dir(tmp.path())
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(status));
        assert!(output.stdout.is_empty());
        let error: serde_json::Value = serde_json::from_slice(&output.stderr).unwrap();
        assert_eq!(error["schema"], "openkart.error/1");
        assert_eq!(error["command"], serde_json::json!(["content", args[0]]));
        assert_eq!(error["code"], code);
        assert_eq!(error["exitCode"], status);
        assert_eq!(error["committed"], false);
    }
}
