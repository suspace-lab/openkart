use super::{
    crc32c, ingest,
    manifest::{Blob, Manifest, Packlet, Tables, ONLINE_OBJECT},
    pack, sha256,
};

fn build(rows: &[(u8, &[u8])]) -> (Vec<u8>, Vec<pack::Entry>) {
    let inputs: Vec<_> = rows
        .iter()
        .map(|&(codec, bytes)| pack::Input {
            raw_len: bytes.len() as u32,
            codec,
        })
        .collect();
    let data = rows
        .iter()
        .flat_map(|row| row.1.iter().copied())
        .collect::<Vec<_>>();
    pack::build(&inputs, &data, pack::encode_zstd).unwrap()
}

#[test]
fn pack_codecs_wire_merkle_and_plaintext() {
    let long = b"resource baseline in a much longer payload ".repeat(400);
    let rows: &[(u8, &[u8])] = &[
        (pack::STORE, b"image"),
        (pack::ZSTD, &long),
        (pack::MICRO, b"<layout/>"),
        (pack::MICRO, b"<dialog/>"),
        (pack::DEFLATE, b"archive data"),
    ];
    let (mut bytes, entries) = build(rows);
    let root = pack::merkle_root(entries.iter().map(|entry| entry.sha256));
    let wire = sha256(&bytes);
    let pack = pack::Pack::parse(&bytes, Some(root), Some(wire)).unwrap();
    assert_eq!(pack.entries, entries);
    assert_eq!(entries[2].offset, entries[3].offset);
    for (index, (_, raw)) in rows.iter().enumerate() {
        assert_eq!(
            pack.read(&bytes, index as u16, Some(crc32c(raw))).unwrap(),
            *raw
        );
    }
    assert_eq!(crc32c(b"123456789"), 0xe3069283);
    assert!(pack::Pack::parse(&bytes, Some([0; 32]), None).is_err());
    assert!(pack::Pack::parse(&bytes[..127], None, None).is_err());
    bytes[entries[0].offset as usize] ^= 1;
    assert!(pack::Pack::parse(&bytes, Some(root), Some(wire)).is_err());
    assert!(pack.read(&bytes, 0, None).is_err());
    bytes[64 + 16] ^= 1;
    assert!(pack::Pack::parse(&bytes, None, None).is_err());
}

fn tables() -> Tables {
    let mut packlets = Vec::new();
    let mut blobs = Vec::new();
    for (era_mask, raw) in [(1, &b"CN"[..]), (3, &b"neutral"[..]), (2, &b"plain"[..])] {
        let (bytes, entries) = build(&[(pack::ZSTD, raw)]);
        let entry = &entries[0];
        let packlet_id = packlets.len() as u32;
        packlets.push(Packlet {
            content_merkle_root: pack::merkle_root([entry.sha256]),
            wire_sha256: sha256(&bytes),
            wire_len: bytes.len() as u32,
            volume_offset: 0,
            volume: ONLINE_OBJECT,
            era_mask,
            domain: 0,
            stage: 0,
            local_only: false,
        });
        blobs.push(Blob {
            packlet_id,
            entry_index: 0,
            codec: entry.codec,
            media: 0,
            wire_offset: entry.offset,
            wire_stored_len: entry.stored_len,
            raw_len: entry.raw_len,
            crc32c: crc32c(raw),
            sha256: entry.sha256,
        });
    }
    Tables {
        project: false,
        packlets,
        blobs,
        paths: vec![
            "gui_/layout.bml".into(),
            "gui_/layout@cn.bml".into(),
            "gui_/layout@zz.bml".into(),
        ],
        views: [
            vec![[1, 0], [2, 1]],
            vec![[0, 2], [2, 1]],
            vec![],
            vec![],
            vec![],
            vec![],
        ],
    }
}

#[test]
fn manifest_roundtrip_and_scoped_locale() {
    let bytes = Manifest::from_tables(tables()).unwrap().encode().unwrap();
    let manifest = Manifest::parse(&bytes).unwrap();
    assert_eq!(manifest.encode().unwrap(), bytes);
    assert_eq!(
        manifest.resolve(0, "GUI_/layout.bml", true).unwrap(),
        ("gui_/layout@cn.bml", 0)
    );
    assert_eq!(
        manifest.resolve(1, "gui_/layout.bml", true).unwrap(),
        ("gui_/layout@zz.bml", 1)
    );
    assert_eq!(
        manifest.resolve(1, "gui_/layout.bml", false).unwrap(),
        ("gui_/layout.bml", 2)
    );
    assert_eq!(
        manifest.resolve(2, "gui_/layout.bml", true).unwrap_err(),
        "NotFound"
    );
    assert_eq!(
        manifest.resolve(1, "gui_/layout@cn.bml", true).unwrap_err(),
        "NotFound"
    );
    assert!(Manifest::parse(&bytes[..bytes.len() - 1]).is_err());
    let mut wrong = tables();
    wrong.packlets[1].era_mask = 1;
    assert_eq!(
        Manifest::from_tables(wrong).err().unwrap(),
        "WKRM_ERA_CLOSURE"
    );
}

#[test]
fn local_recipe_closes_against_manifest_and_rejects_modified_bytes() {
    let manifest = Manifest::from_tables(tables()).unwrap();
    let aaa_sha256 = sha256(b"archive fixture pack");
    let origins = [0, 1]
        .into_iter()
        .map(|blob_id| ingest::Origin {
            blob_id,
            kind: ingest::RHO,
            legacy: true,
            key: 13,
            size: 2560,
            data_hash: Some(4242),
            container: "gui.rho".into(),
            member: format!("{blob_id}.bml"),
        })
        .collect();
    let recipe = ingest::Recipe {
        era: 0,
        aaa_sha256,
        origins,
    };
    let bytes = recipe.encode(&manifest).unwrap();
    let mut recipe = ingest::Recipe::parse(&bytes).unwrap();
    assert_eq!(recipe.aaa_sha256, aaa_sha256);
    assert_eq!(recipe.origins_for(&manifest, 1).unwrap()[0].member, "1.bml");
    assert!(ingest::transcode(&manifest, 1, b"tamper!").is_err());
    let out = ingest::transcode(&manifest, 1, b"neutral").unwrap();
    let pack =
        pack::Pack::parse(&out, Some(manifest.packlets[1].content_merkle_root), None).unwrap();
    assert_eq!(pack.read(&out, 0, None).unwrap(), b"neutral");
    recipe.origins.pop();
    assert_eq!(recipe.validate(&manifest).unwrap_err(), "WKLM_ERA_CLOSURE");
}

#[test]
fn cached_micro_block_decodes_once_and_checks_replaced_wire() {
    let plain = (0..32).flat_map(|value| [value; 64]).collect::<Vec<u8>>();
    let rows = (0..32)
        .map(|_| pack::Input {
            raw_len: 64,
            codec: pack::MICRO,
        })
        .collect::<Vec<_>>();
    let (wire, entries) = pack::build(&rows, &plain, pack::encode_zstd).unwrap();
    let key = (1, 2, entries[0].offset);
    let block = &wire[key.2 as usize..];
    let mut cache = pack::MicroCache::default();
    for (index, entry) in entries.iter().enumerate() {
        let member = &plain[64 * index..64 * (index + 1)];
        assert_eq!(
            pack::decode(
                block,
                entry,
                index as u16,
                Some(crc32c(member)),
                false,
                Some((&mut cache, key))
            )
            .unwrap(),
            member
        );
    }
    assert_eq!(cache.decodes, 1);
    assert!(pack::decode(
        block,
        &entries[0],
        0,
        Some(1),
        false,
        Some((&mut cache, key))
    )
    .is_err());
    assert_eq!(cache.decodes, 1);

    let mut corrupt = block.to_vec();
    corrupt[0] = 0;
    assert!(pack::decode(
        &corrupt,
        &entries[0],
        0,
        None,
        false,
        Some((&mut cache, key))
    )
    .is_err());
    assert_eq!(cache.decodes, 2);
}

#[test]
fn typed_vfs_descriptors_keep_view_blob_and_recipe_error_order() {
    use crate::{round_trip, Owner};
    use serde_json::json;

    let mut owner = Owner::default();
    let manifest = Manifest::from_tables(tables()).unwrap();
    let bytes = manifest.encode().unwrap();
    let id = round_trip(&mut owner, &json!({"op":"vfsOpenManifest"}), &bytes).unwrap();
    assert_eq!(
        round_trip(
            &mut owner,
            &json!({"op":"vfsBindings","id":id,"era":"no-era","paths":false}),
            &[]
        )
        .unwrap_err(),
        "VFS_ERA",
    );
    assert_eq!(
        round_trip(
            &mut owner,
            &json!({"op":"vfsDecodeSlice","id":id,"blob":100,"localEntry":false}),
            &[]
        )
        .unwrap_err(),
        "WKRM_BLOB_ID",
    );
    assert_eq!(
        round_trip(
            &mut owner,
            &json!({"op":"vfsDecodeSlice","id":id,"blob":0.0,"localEntry":false}),
            &[]
        )
        .unwrap_err(),
        "WKPK_ENTRY",
    );
    assert_eq!(
        round_trip(
            &mut owner,
            &json!({"op":"vfsOpenRecipe","id":id,"aaaSha256":false}),
            &[]
        )
        .unwrap_err(),
        "WKLM_HEADER",
    );
    assert_eq!(
        round_trip(&mut owner, &json!({"op":"vfsUnknown","id":id}), &[]).unwrap_err(),
        "RESOURCE_ARCHIVE_OPERATION",
    );
}
