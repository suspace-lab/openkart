#![cfg(unix)]
use openkart_content::*;
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::LazyLock,
};
use tempfile::TempDir;
const DOC: &str = include_str!("../../../docs/content-v1/example.md");
const PACKAGE: &str = "meta/package.json";
const TRACK: &str = "tracks/ring/track.json";
const ROUTE: &str = "tracks/ring/route.json";
const PHYSICS: &str = "karts/box/physics.json";
const WHEELS: &str = "karts/box/attachments.json";
const KART: &str = "karts/box/kart.json";
const RIDER: &str = "characters/pilot/character.json";
const MODEL: &str = "characters/pilot/model.glb";
const DIGEST: &str = "427bdb102d258e2d33b41a4516ae9ace2618cbac97e06bef10140052a96383c2";
fn vectors() -> &'static str {
    DOC.split("## Expected values")
        .nth(1)
        .unwrap()
        .split("```text\n")
        .nth(1)
        .unwrap()
        .split("```")
        .next()
        .unwrap()
}
static SAMPLE: LazyLock<Vec<(String, Vec<u8>)>> = LazyLock::new(|| {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("sample");
    let script = DOC
        .split("<<'PY'\n")
        .nth(1)
        .unwrap()
        .split("\nPY\n")
        .next()
        .unwrap();
    let out = Command::new("python3")
        .args(["-c", script])
        .arg(&root)
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(String::from_utf8(out.stdout).unwrap(), vectors());
    vectors()
        .lines()
        .take(11)
        .map(|line| {
            let p = line.split_whitespace().next().unwrap();
            (p.into(), fs::read(root.join(p)).unwrap())
        })
        .collect()
});
struct Tree(TempDir);
impl Tree {
    fn new() -> Self {
        let t = Self(tempfile::tempdir().unwrap());
        for (p, b) in SAMPLE.iter().rev() {
            fs::create_dir_all(t.file(p).parent().unwrap()).unwrap();
            t.put(p, b)
        }
        t
    }
    fn file(&self, p: &str) -> PathBuf {
        self.0.path().join(p)
    }
    fn put(&self, p: &str, b: impl AsRef<[u8]>) {
        fs::write(self.file(p), b).unwrap()
    }
    fn read(&self, p: &str) -> Vec<u8> {
        fs::read(self.file(p)).unwrap()
    }
    fn edit(&self, p: &str, f: impl FnOnce(&mut Value)) {
        let mut v = serde_json::from_slice(&self.read(p)).unwrap();
        f(&mut v);
        self.put(p, serde_json::to_vec(&v).unwrap())
    }
    fn discover(&self) -> Result<Collection> {
        LooseSource::open(self.0.path())?.discover()
    }
    fn validate(&self) -> Result<Validation> {
        self.discover()?.validate()
    }
    fn fails(&self, code: &str) {
        let e = self.validate().unwrap_err();
        assert_eq!(e.code, code, "{e}");
    }
}
#[test]
fn exact_inventory_and_selection() {
    for _ in 0..2 {
        let t = Tree::new();
        let c = t.discover().unwrap();
        let report = c.validate().unwrap();
        assert_eq!(report.files.len(), 11);
        report.verify(DIGEST).unwrap();
        let interfaces = include_str!("../../../docs/content-v1/interfaces.md");
        let expected = interfaces
            .lines()
            .find(|line| line.starts_with(r#"{"schema":"openkart.content-report/1""#))
            .unwrap();
        assert_eq!(serde_json::to_string(&report.report).unwrap(), expected);
        for ((p, row), line) in report.files.iter().zip(vectors().lines()) {
            let hash: String = row.sha256.iter().map(|x| format!("{x:02x}")).collect();
            assert_eq!(format!("{p} {} {hash}", row.length), line);
        }
        let cat = c.catalog();
        let s = cat
            .select(Some("example.ring/ring"), Some("box"), None)
            .unwrap();
        assert_eq!(s.track.laps, 1);
        assert_eq!(s.character.id, "pilot");
        assert_eq!(
            cat.select(None, None, Some("unknown/pilot"))
                .unwrap_err()
                .code,
            "missing_asset"
        );
        assert_eq!(cat.list(Kind::Track, "fr")[0].id, "example.ring/ring");
        assert_eq!(cat.list(Kind::Track, "fr")[0].name, s.track.name["en"]);
        t.edit(TRACK, |v| {
            v["name"]["fr"] = json!("Anneau");
            v["laps"] = json!(1.0)
        });
        let c = t.discover().unwrap();
        assert_eq!(c.catalog().list(Kind::Track, "fr-CA")[0].name, "Anneau");
        assert_eq!(
            c.validate().unwrap().verify(DIGEST).unwrap_err().code,
            "digest_mismatch"
        );
    }
}
#[test]
fn track_only() {
    let t = Tree::new();
    for k in ["karts", "characters"] {
        fs::remove_dir_all(t.file(k)).unwrap();
        t.edit(PACKAGE, |v| v[k] = json!([]));
    }
    let c = t.discover().unwrap();
    assert_eq!(c.validate().unwrap().files.len(), 5);
    assert_eq!(
        c.catalog().select(None, None, None).unwrap_err().code,
        "missing_asset"
    );
    t.edit(PACKAGE, |v| v["tracks"] = json!([]));
    t.fails("invalid_document")
}
#[test]
fn tokens() {
    for (a, b) in [(r#""id":"x","#, ""), ("", r#""\u0065n":"x","#)] {
        let t = Tree::new();
        let s = String::from_utf8(t.read(PACKAGE))
            .unwrap()
            .replacen('{', &format!("{{{a}"), 1)
            .replace("\"en\":", &format!("{b}\"en\":"));
        t.put(PACKAGE, s);
        t.fails("invalid_document")
    }
    for raw in [
        b"\xff".as_slice(),
        b"\xef\xbb\xbf{}",
        br#"{"id":"\ud800"}"#,
        b"{}{}",
        b"1e999",
    ] {
        let t = Tree::new();
        t.put(PACKAGE, raw);
        t.fails("invalid_document")
    }
    let t = Tree::new();
    t.put(PACKAGE, format!("{}{}", "[".repeat(65), "]".repeat(65)));
    t.fails("limit")
}
#[test]
fn every_document_has_a_role_and_closed_shape() {
    for p in [PACKAGE, TRACK, ROUTE, KART, PHYSICS, WHEELS, RIDER] {
        for (key, value, code) in [
            ("unknown", json!(true), "invalid_document"),
            ("schema", json!("openkart.package/2"), "unsupported_schema"),
            (
                "schema",
                json!(if p == TRACK {
                    "openkart.kart/1"
                } else {
                    "openkart.track/1"
                }),
                "invalid_document",
            ),
        ] {
            let t = Tree::new();
            t.edit(p, |v| v[key] = value);
            t.fails(code)
        }
        let t = Tree::new();
        t.edit(p, |v| {
            v.as_object_mut().unwrap().remove("schema");
        });
        t.fails("invalid_document");
    }
    let t = Tree::new();
    t.edit(PACKAGE, |v| {
        v.as_object_mut().unwrap().remove("id");
    });
    assert_eq!(t.validate().unwrap_err().field, "meta/package.json#/id");
}
#[test]
fn types_bounds_and_semantics() {
    for (p, ptr, x, code) in [
        (PACKAGE, "/version", json!("01.0.0"), "invalid_document"),
        (PACKAGE, "/id", json!("abc"), "invalid_document"),
        (PACKAGE, "/name/en", json!(" \t"), "invalid_document"),
        (PACKAGE, "/tracks", json!(["ring", "ring"]), "duplicate_id"),
        (TRACK, "/id", json!("other"), "invalid_document"),
        (TRACK, "/scene", json!("collision.glb"), "invalid_document"),
        (TRACK, "/laps", json!(1.5), "invalid_document"),
        (TRACK, "/laps", json!(100), "invalid_document"),
        (TRACK, "/laps", json!("1"), "invalid_document"),
        (
            KART,
            "/physics",
            json!("attachments.json"),
            "invalid_document",
        ),
        (PHYSICS, "/profile", json!("standard/2"), "invalid_document"),
        (PHYSICS, "/massKg", json!(401), "invalid_document"),
        (PHYSICS, "/halfLengthM", json!(0.5), "invalid_vehicle"),
        (WHEELS, "/seat", json!([0, 9, 0]), "invalid_vehicle"),
        (WHEELS, "/wheels/0/0", json!(0.5), "invalid_vehicle"),
        (
            ROUTE,
            "/sections/0/frames/0/forward",
            json!([0, 0, 0]),
            "invalid_route",
        ),
        (
            ROUTE,
            "/sections/0/frames/0/forward",
            json!([-1, 0, 0]),
            "invalid_route",
        ),
        (ROUTE, "/spawns/0", json!([-4, 1, -57]), "invalid_route"),
        (
            ROUTE,
            "/sections/0/gateWidth",
            json!(257),
            "invalid_document",
        ),
        (RIDER, "/model", json!("a.png"), "invalid_document"),
    ] {
        let t = Tree::new();
        t.edit(p, |v| *v.pointer_mut(ptr).unwrap() = x);
        t.fails(code)
    }
    let t = Tree::new();
    t.edit(PHYSICS, |v| v["boostSlots"] = json!(0));
    t.fails("invalid_document");
    let t = Tree::new();
    t.edit(ROUTE, |v| {
        let f = v["sections"][0]["frames"][0].clone();
        let section = json!({"gateWidth":2,"frames":vec![f;256]});
        v["sections"] = json!(vec![section; 256])
    });
    t.fails("limit");
}
#[test]
fn paths_markers_and_capture() {
    for p in [
        "../x.glb",
        "/x.glb",
        "x\\y.glb",
        "C:/x.glb",
        "foo//x.glb",
        "foo./x.glb",
        "con.glb",
        "lpt9.x.glb",
        "X.glb",
        "%2f.glb",
        "model.glb\n",
    ] {
        let t = Tree::new();
        t.edit(RIDER, |v| v["model"] = json!(p));
        t.fails("unsafe_path")
    }
    for p in ["manifest.okrm", "stray.txt"] {
        let t = Tree::new();
        t.put(p, "x");
        t.fails("invalid_document")
    }
    let t = Tree::new();
    fs::rename(t.file(MODEL), t.file("characters/pilot/Model.glb")).unwrap();
    t.fails("unsafe_path");
    let t = Tree::new();
    fs::remove_file(t.file(MODEL)).unwrap();
    assert!(t.discover().is_ok());
    t.fails("missing_asset");
    std::os::unix::fs::symlink(t.file(TRACK), t.file(MODEL)).unwrap();
    t.fails("unsafe_path");
    let t = Tree::new();
    let c = t.discover().unwrap();
    t.put("new", t.read(MODEL));
    fs::rename(t.file("new"), t.file(MODEL)).unwrap();
    assert_eq!(c.validate().unwrap_err().code, "stale_revision");
    for (path, mib) in [(TRACK, 1), (ROUTE, 16), (MODEL, 256)] {
        let t = Tree::new();
        fs::File::create(t.file(path))
            .unwrap()
            .set_len(mib * 1024 * 1024 + 1)
            .unwrap();
        t.fails("limit")
    }
}
#[test]
fn dependencies_require_exact_leaf_mounts() {
    let dep = |id: &str| json!({"id":id,"version":"1.0.0","sha256":DIGEST});
    for (deps, code) in [
        (vec![dep("example.ring")], "dependency_mismatch"),
        (vec![dep("example.leaf"); 2], "duplicate_id"),
        (
            (0..17).map(|i| dep(&format!("example.p{i}"))).collect(),
            "limit",
        ),
        (vec![dep("example.leaf")], "dependency_mismatch"),
        (vec![], "dependency_mismatch"),
    ] {
        let t = Tree::new();
        t.edit(PACKAGE, |v| v["dependencies"] = json!(deps));
        fs::create_dir_all(t.file("deps/example.leaf/meta")).unwrap();
        t.put("deps/example.leaf/meta/package.json", t.read(PACKAGE));
        t.edit("deps/example.leaf/meta/package.json", |v| {
            v["id"] = json!("example.leaf");
            v["dependencies"] = json!([dep("example.nested")])
        });
        t.fails(code)
    }
}

fn mutate_model(t: &Tree, f: impl FnOnce(&mut Value, &mut Vec<u8>)) {
    let raw = t.read(MODEL);
    let n = u32::from_le_bytes(raw[12..16].try_into().unwrap()) as usize;
    let mut doc: Value = serde_json::from_slice(&raw[20..20 + n]).unwrap();
    let mut bin = raw[28 + n..].to_vec();
    f(&mut doc, &mut bin);
    bin.resize(bin.len().next_multiple_of(4), 0);
    let mut text = serde_json::to_vec(&doc).unwrap();
    text.resize(text.len().next_multiple_of(4), b' ');
    let mut b = raw[..20].to_vec();
    b[12..16].copy_from_slice(&(text.len() as u32).to_le_bytes());
    b.extend(text);
    b.extend((bin.len() as u32).to_le_bytes());
    b.extend(b"BIN\0");
    b.extend(bin);
    let len = b.len() as u32;
    b[8..12].copy_from_slice(&len.to_le_bytes());
    t.put(MODEL, b)
}
#[test]
fn glb_envelope_and_data() {
    for i in [0, 4, 8, 12, 16, 20, usize::MAX] {
        let t = Tree::new();
        let mut b = t.read(MODEL);
        if i == usize::MAX {
            b.truncate(11)
        } else {
            b[i] ^= 1
        }
        t.put(MODEL, b);
        t.fails("invalid_glb");
    }
    for i in 0..9 {
        let t = Tree::new();
        mutate_model(&t, |v, bin| {
            let offset = v["bufferViews"][1]["byteOffset"].as_u64().unwrap() as usize;
            match i {
                0 => v["accessors"][0]["count"] = json!(3_000_000),
                1 => v["images"] = json!([{"uri":"https://example.invalid/image.png"}]),
                2 => v["accessors"][0]["byteOffset"] = json!(1),
                3 => bin[offset..offset + 2].copy_from_slice(&u16::MAX.to_le_bytes()),
                4 => bin[offset..offset + 6].fill(0),
                5 => v["buffers"][0]["uri"] = json!("external.bin"),
                6 => v["asset"]["version"] = json!("1.0"),
                7 => v["accessors"][0]["min"][0] = json!(7),
                _ => v["nodes"][0]["children"] = json!([0]),
            }
        });
        t.fails(if i == 0 { "limit" } else { "invalid_glb" })
    }
}
fn image(width: u32) -> Vec<u8> {
    let mut b = vec![];
    let mut enc = png::Encoder::new(&mut b, width, 1);
    enc.set_color(png::ColorType::Rgb);
    enc.write_header()
        .unwrap()
        .write_image_data(&vec![0; 3 * width as usize])
        .unwrap();
    b
}
#[test]
fn media() {
    let t = Tree::new();
    t.edit(TRACK, |v| v["preview"] = json!("preview.png"));
    let path = "tracks/ring/preview.png";
    t.put(path, image(1));
    assert_eq!(t.validate().unwrap().files.len(), 12);
    t.put(path, image(1025));
    t.fails("limit");
    let mut b = image(1);
    *b.last_mut().unwrap() ^= 1;
    t.put(path, b);
    t.fails("invalid_media");
    t.put(path, image(1));
    t.edit(KART, |v| v["engineSound"] = json!("clip.wav"));
    let mut wav=b"RIFF\x26\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x44\xac\0\0\x88\x58\x01\0\x02\0\x10\0data\x02\0\0\0\0\0".to_vec();
    t.put("karts/box/clip.wav", &wav);
    assert_eq!(t.validate().unwrap().files.len(), 13);
    let data = scene(&t.discover().unwrap()).unwrap();
    assert_eq!(data.preview.unwrap().rgba, [0, 0, 0, 255]);
    assert_eq!(data.engine_sound.unwrap().samples, [0]);
    wav[20] = 3;
    t.put("karts/box/clip.wav", wav);
    t.fails("invalid_media");
    assert_eq!(
        scene(&t.discover().unwrap()).unwrap_err().code,
        "invalid_media"
    );
    fs::remove_file(t.file(path)).unwrap();
    assert_eq!(
        scene(&t.discover().unwrap()).unwrap_err().code,
        "missing_asset"
    );
}

#[test]
fn marker_and_resource_limits() {
    let t = Tree::new();
    fs::File::create(t.file(MODEL))
        .unwrap()
        .set_len((256 << 20) + 1)
        .unwrap();
    assert_eq!(t.discover().err().unwrap().code, "limit");
    let empty = tempfile::tempdir().unwrap();
    assert_eq!(
        LooseSource::open(empty.path().join("absent"))
            .err()
            .unwrap()
            .code,
        "not_found"
    );
    assert_eq!(
        LooseSource::open(empty.path()).err().unwrap().code,
        "invalid_document"
    );
    let t = Tree::new();
    for i in 0..4 {
        fs::File::create(t.file(&format!("extra{i}.json")))
            .unwrap()
            .set_len(16 << 20)
            .unwrap();
    }
    t.fails("limit");
    let t = Tree::new();
    for i in 0..16 {
        fs::File::create(t.file(&format!("extra{i}.glb")))
            .unwrap()
            .set_len(256 << 20)
            .unwrap();
    }
    t.fails("limit");
}

#[test]
fn nested_names_and_qualified_order() {
    let t = Tree::new();
    fs::create_dir_all(t.file("characters/alpha/models")).unwrap();
    t.put("characters/alpha/models/body.glb", t.read(MODEL));
    t.put("characters/alpha/character.json", t.read(RIDER));
    t.edit("characters/alpha/character.json", |v| {
        v["id"] = json!("alpha");
        v["model"] = json!("models/body.glb");
    });
    t.edit(PACKAGE, |v| v["characters"] = json!(["pilot", "alpha"]));
    let c = t.discover().unwrap();
    assert_eq!(
        c.catalog().select(None, None, None).unwrap().character.id,
        "alpha"
    );
    let items = c.catalog().list(Kind::Character, "en");
    assert_eq!(
        items.iter().map(|e| e.id).collect::<Vec<_>>(),
        ["example.ring/alpha", "example.ring/pilot"]
    );
    let report = c.validate().unwrap();
    assert_eq!(report.files.len(), 13);
    assert_eq!(
        report.files[MODEL],
        report.files["characters/alpha/models/body.glb"]
    );
    t.edit(
        PACKAGE,
        |v| v["dependencies"] = json!([{"id":"example.extra","version":"1.0.0","sha256":DIGEST}]),
    );
    fs::create_dir_all(t.file("deps/example.extra/meta")).unwrap();
    t.put("deps/example.extra/meta/package.json", t.read(PACKAGE));
    t.edit("deps/example.extra/meta/package.json", |v| {
        v["id"] = json!("example.extra");
        v["dependencies"] = json!([]);
    });
    t.fails("missing_asset");
}

#[test]
fn compiled_course_and_vehicle_oracle() {
    let t = Tree::new();
    let inputs = t
        .discover()
        .unwrap()
        .prepare(None, None, None, None)
        .unwrap();
    let c = &inputs.course;
    assert_eq!(c.triangles.len(), 48);
    assert_eq!(c.sections.len(), 8);
    assert_eq!(c.frames.len(), 24);
    assert_eq!(c.edges[..4], [[1., 1.], [7., 0.], [2., 2.], [0., 1.]]);
    assert_eq!(
        c.gates[0],
        [
            0., -1., -48., 0., -1., -72., 0., 4., -48., 0., -1., -72., 0., 4., -72., 0., 4., -48.,
            1., 0., 0., 1.
        ]
    );
    assert_eq!(c.basis, [0., 0., -1., 1., 0., 0., 0., 1., 0.]);
    for (i, s) in c.sections.iter().enumerate() {
        assert_eq!(
            *s,
            [
                54.1421356201171875,
                (3 * i) as f64,
                3.,
                (2 * i) as f64,
                1.,
                (2 * i + 1) as f64,
                1.,
                0.
            ]
        );
    }
    let vehicle = &inputs.vehicle;
    let oracle = DOC
        .split("### Vehicle vector")
        .nth(1)
        .unwrap()
        .split("```python\n")
        .nth(1)
        .unwrap()
        .split("\n```")
        .next()
        .unwrap();
    let out=Command::new("python3").args(["-c",&format!("{oracle}\nimport struct,sys\nsys.stdout.buffer.write(struct.pack('<591d',*(v+flags+packet)))")]).output().unwrap();
    assert!(out.status.success());
    let bytes = vehicle
        .values
        .iter()
        .chain(&vehicle.flags)
        .chain(&vehicle.packet)
        .flat_map(|x| x.to_le_bytes())
        .collect::<Vec<_>>();
    assert_eq!(bytes, out.stdout);
    assert_eq!(c.grid(vehicle, &[0, 1, 2, 3, 4, 5, 6, 7]).unwrap(), c.slots);
    assert!(c.grid(vehicle, &[0, 0]).is_err());
    assert!(c.grid(vehicle, &[8]).is_err());
    t.edit(ROUTE, |v| v["spawns"][1] = json!([-4, 0, -57.1]));
    let close = t
        .discover()
        .unwrap()
        .prepare(None, None, None, None)
        .unwrap();
    assert!(close.course.grid(vehicle, &[0, 1]).is_err());
    t.edit(ROUTE, |v| v["spawns"][0] = json!([-4, 0, -48.5]));
    let margin = t
        .discover()
        .unwrap()
        .prepare(None, None, None, None)
        .unwrap();
    assert!(margin.course.grid(vehicle, &[0]).is_err());
}

#[test]
fn sixteen_leaves_do_not_override_root_or_each_other() {
    let t = Tree::new();
    let mut pins = Vec::new();
    for i in 0..16 {
        let id = format!("example.leaf{i:02}");
        let dir = t.file(&format!("deps/{id}"));
        for path in [PACKAGE, RIDER, MODEL] {
            fs::create_dir_all(dir.join(path).parent().unwrap()).unwrap();
            fs::copy(t.file(path), dir.join(path)).unwrap();
        }
        t.edit(&format!("deps/{id}/{PACKAGE}"), |v| {
            v["id"] = json!(id);
            v["tracks"] = json!([]);
            v["karts"] = json!([]);
        });
        let leaf = Collection::open(&dir).unwrap().validate().unwrap();
        pins.push(json!({"id":id,"version":"1.0.0","sha256":leaf.report.package_sha256}));
    }
    t.edit(PACKAGE, |v| v["dependencies"] = json!(pins));
    let c = t.discover().unwrap();
    assert_eq!(c.validate().unwrap().report.characters, 17);
    let err = c.catalog().select(None, None, Some("pilot")).unwrap_err();
    assert_eq!(err.code, "duplicate_id");
    assert!(err
        .message
        .contains("example.leaf00/pilot, example.leaf01/pilot"));
    assert_eq!(
        c.prepare(None, None, None, None).unwrap().ids[2],
        "example.leaf00/pilot"
    );
    assert_eq!(
        c.prepare(None, None, Some("example.ring/pilot"), None)
            .unwrap()
            .ids[2],
        "example.ring/pilot"
    );
    fs::remove_file(t.file(MODEL)).unwrap();
    let c = t.discover().unwrap();
    let root = c
        .prepare(None, None, Some("example.ring/pilot"), None)
        .unwrap();
    let leaf = scene(&c).unwrap();
    assert!(leaf
        .files
        .contains_key("deps/example.leaf00/characters/pilot/model.glb"));
    assert_eq!(
        leaf.check_generation(&root).unwrap_err().code,
        "stale_revision"
    );
    assert_eq!(c.presentation(&root).unwrap_err().field, MODEL);
    fs::remove_file(t.file("deps/example.leaf00/characters/pilot/character.json")).unwrap();
    t.fails("missing_asset");
}

fn scene(c: &Collection) -> Result<SceneData> {
    c.presentation(&c.prepare(None, None, None, None)?)
}

#[test]
fn scene_roundtrip_and_generation() {
    let t = Tree::new();
    let tmp = tempfile::tempdir().unwrap();
    for split in [false, true] {
        if split {
            assert!(Command::new("python3")
                .arg(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../../tools/content-test-leaves.py"
                ))
                .arg(t.0.path())
                .status()
                .unwrap()
                .success());
        }
        let out = tmp.path().join(if split { "three" } else { "one" });
        // Exercise the real offline writer without a reverse crate dependency.
        assert!(Command::new(env!("CARGO"))
            .args([
                "run",
                "--offline",
                "--locked",
                "-q",
                "-p",
                "openkart-content-tools",
                "--",
                "pack"
            ])
            .arg(t.0.path())
            .arg("--output")
            .arg(&out)
            .output()
            .unwrap()
            .status
            .success());
        let loose = t.discover().unwrap();
        let race = loose.prepare(None, None, None, None).unwrap();
        let a = loose.presentation(&race).unwrap();
        a.check_generation(&race).unwrap();
        assert_eq!(a.files, loose.validate().unwrap().files);
        assert_eq!(a.files.len(), if split { 13 } else { 11 });
        assert_eq!(a.package_pins, race.package_pins);
        assert_eq!(a.track.nodes.len(), 2);
        assert_eq!(a.rider_local()[3][..3], a.anchors.seat);
        assert!(
            a.preview.is_none()
                && a.minimap.is_none()
                && a.music.is_none()
                && a.engine_sound.is_none()
        );
        for model in [&a.track, &a.kart, &a.character] {
            let p = &model.nodes[0].primitives[0];
            assert!(!p.indices.is_empty());
            assert_eq!(p.positions.len(), p.indices.len());
            assert_eq!(p.positions.len(), p.normals.len());
            assert!(p
                .normals
                .iter()
                .all(|v| (v.iter().map(|x| x * x).sum::<f32>() - 1.).abs() < 1e-5));
        }
        let packed = PackedSource::open(&out).unwrap().discover().unwrap();
        let b = scene(&packed).unwrap();
        assert_eq!(a, b);
        assert_eq!(
            b.check_generation(&race).unwrap_err().code,
            "stale_revision"
        );
        assert_eq!(
            t.discover().unwrap().presentation(&race).unwrap_err().code,
            "stale_revision"
        );
    }
}

#[test]
fn presentation_failures_are_isolated() {
    let t = Tree::new();
    let c = t.discover().unwrap();
    let race = c.prepare(None, None, None, None).unwrap();
    let old = c.presentation(&race).unwrap();
    mutate_model(&t, |v, _| {
        v["materials"][0]["pbrMetallicRoughness"]["baseColorFactor"] = json!([0.25, 0.5, 0.75, 1])
    });
    assert_eq!(c.presentation(&race).unwrap_err().code, "stale_revision");
    let next = t.discover().unwrap();
    let new = scene(&next).unwrap();
    assert_ne!(old.files[MODEL], new.files[MODEL]);
    assert_eq!(
        new.character.nodes[0].primitives[0].material.base_color,
        [0.25, 0.5, 0.75, 1.]
    );
    assert_eq!(
        race.identity(&[0.; 12], 3000).unwrap(),
        next.prepare(None, None, None, None)
            .unwrap()
            .identity(&[0.; 12], 3000)
            .unwrap()
    );
    for (key, value, code) in [
        ("byteOffset", u64::MAX, "invalid_glb"),
        ("count", 2_000_001, "limit"),
    ] {
        mutate_model(&t, |v, _| v["accessors"][0][key] = json!(value));
        assert_eq!(scene(&t.discover().unwrap()).unwrap_err().code, code);
    }
    fs::remove_file(t.file(MODEL)).unwrap();
    let c = t.discover().unwrap();
    let race = c.prepare(None, None, None, None).unwrap();
    let e = c.presentation(&race).unwrap_err();
    assert_eq!((e.code, e.field.as_str()), ("missing_asset", MODEL));
}

#[test]
fn combined_scene_budget_counts_instances() {
    let t = Tree::new();
    mutate_model(&t, |v, _| {
        v["nodes"] = Value::Array(
            (0..4096)
                .map(|i| json!({"name":i.to_string(),"mesh":0}))
                .collect(),
        );
        v["scenes"][0]["nodes"] = json!((0..4096).collect::<Vec<_>>());
    });
    t.validate().unwrap();
    assert_eq!(scene(&t.discover().unwrap()).unwrap_err().code, "limit");
}

#[test]
fn embedded_texture_and_indexed_attributes() {
    let t = Tree::new();
    mutate_model(&t, |v, bin| {
        let n = v["accessors"][0]["count"].as_u64().unwrap() as usize;
        let views = v["bufferViews"].as_array_mut().unwrap();
        views.push(json!({"buffer":0,"byteOffset":bin.len(),"byteLength":8*n}));
        bin.extend(
            [0.25f32, 0.75]
                .repeat(n)
                .into_iter()
                .flat_map(f32::to_le_bytes),
        );
        views.push(json!({"buffer":0,"byteOffset":bin.len(),"byteLength":12*n}));
        bin.extend(
            [0f32, 2., 0.]
                .repeat(n)
                .into_iter()
                .flat_map(f32::to_le_bytes),
        );
        let png = image(1);
        views.push(json!({"buffer":0,"byteOffset":bin.len(),"byteLength":png.len()}));
        bin.extend(png);
        v["buffers"][0]["byteLength"] = json!(bin.len());
        for (i, attr, ty) in [(2, "TEXCOORD_0", "VEC2"), (3, "NORMAL", "VEC3")] {
            v["accessors"]
                .as_array_mut()
                .unwrap()
                .push(json!({"bufferView":i,"componentType":5126,"count":n,"type":ty}));
            v["meshes"][0]["primitives"][0]["attributes"][attr] = json!(i);
        }
        v["materials"][0]["doubleSided"] = json!(true);
        v["materials"][0]["pbrMetallicRoughness"]["baseColorTexture"] = json!({"index":0});
        v["textures"] = json!([{"source":0}]);
        v["images"] = json!([{"mimeType":"image/png","bufferView":4}]);
    });
    let rider = scene(&t.discover().unwrap()).unwrap().character;
    let p = &rider.nodes[0].primitives[0];
    assert_eq!(p.indices[..6], [0, 1, 2, 0, 2, 3]);
    assert_eq!(p.normals[0], [0., 1., 0.]);
    assert_eq!(p.uv.as_ref().unwrap()[0], [0.25, 0.75]);
    assert!(p.material.double_sided);
    assert_eq!(
        rider.images[&p.material.image.unwrap()].rgba,
        [0, 0, 0, 255]
    );
    mutate_model(&t, |v, _| v["textures"][0]["source"] = json!(1));
    assert_eq!(
        scene(&t.discover().unwrap()).unwrap_err().code,
        "invalid_glb"
    );
}
