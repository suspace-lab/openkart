//! Canonical file index and shared writer/verifier packing policy.
use super::*;
use openkart_archive::vfs::{pack, Hash};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const CHUNK: usize = 8 << 20;
pub const INDEX: &str = "meta/files.json";
pub const MANIFEST: &str = "manifest.okrm";
pub fn hex(hash: &Hash) -> String {
    use std::fmt::Write;
    let mut s = String::with_capacity(64);
    for b in hash {
        write!(s, "{b:02x}").unwrap();
    }
    s
}
pub fn filename(hash: &Hash) -> String {
    format!("packlets/{}.okpk", hex(hash))
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Index {
    pub files: Vec<Row>,
    pub schema: String,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Row {
    pub length: u64,
    pub parts: Vec<String>,
    pub path: String,
    pub sha256: String,
}
impl Row {
    pub(crate) fn file_row(&self) -> Result<FileRow> {
        // The files schema guarantees exactly 64 lowercase hexadecimal bytes.
        let mut sha256 = [0; 32];
        for (dst, pair) in sha256
            .iter_mut()
            .zip(self.sha256.as_bytes().as_chunks::<2>().0)
        {
            *dst = std::str::from_utf8(pair)
                .ok()
                .and_then(|s| u8::from_str_radix(s, 16).ok())
                .ok_or_else(|| err("invalid_archive", "Invalid index digest").at(INDEX))?;
        }
        Ok(FileRow {
            length: self.length,
            sha256,
        })
    }
}
impl Index {
    pub fn encode(&self) -> Result<Vec<u8>> {
        let bytes = serde_json::to_vec(self).map_err(|_| err(DOC, "Cannot encode file index"))?;
        check(bytes.len() <= CHUNK, LIMIT, "Index exceeds 8 MiB")?;
        Ok(bytes)
    }
    pub(crate) fn parse(bytes: &[u8]) -> Result<Self> {
        let index: Self = document::parse(bytes, "files")?;
        check(
            index.encode()? == bytes && index.files.windows(2).all(|w| w[0].path < w[1].path),
            "invalid_archive",
            "Noncanonical or duplicate file index",
        )?;
        source::limits(index.files.iter().map(|r| (r.path.as_str(), r.length)))?;
        Ok(index)
    }
}
#[derive(Debug)]
pub struct Member {
    pub hash: String,
    pub len: usize,
    pub codec: u8,
}
#[derive(Debug)]
pub struct Batch {
    pub stage: u8,
    pub domain: u8,
    pub members: Vec<Member>,
}
fn roles(c: &Catalog) -> BTreeMap<String, (u8, &str)> {
    let mut roles = BTreeMap::from([("meta/package.json".to_string(), (1, ""))]);
    for (id, t) in &c.tracks {
        let dir = format!("{}tracks/{}", c.prefix(id), t.id);
        roles.insert(format!("{dir}/track.json"), (1, ""));
        for name in [&t.scene, &t.route, &t.collision]
            .into_iter()
            .chain([&t.preview, &t.minimap, &t.music].into_iter().flatten())
        {
            let stage = if name == &t.route || name == &t.collision {
                2
            } else {
                3
            };
            roles.insert(format!("{dir}/{name}"), (stage, id.as_str()));
        }
    }
    for (id, k) in &c.karts {
        roles.insert(format!("{}karts/{}/kart.json", c.prefix(id), k.id), (1, ""));
        roles.insert(
            format!("{}karts/{}/{}", c.prefix(id), k.id, k.physics),
            (2, ""),
        );
    }
    for (id, a) in &c.characters {
        roles.insert(
            format!("{}characters/{}/character.json", c.prefix(id), a.id),
            (1, ""),
        );
    }
    for id in c
        .tracks
        .keys()
        .chain(c.karts.keys())
        .chain(c.characters.keys())
    {
        roles.insert(format!("{}meta/package.json", c.prefix(id)), (1, ""));
    }
    roles
}
fn codec(path: &str, len: usize) -> u8 {
    if path.ends_with(".png") {
        pack::STORE
    } else if path.ends_with(".json") && len < 8192 {
        pack::MICRO
    } else {
        pack::ZSTD
    }
}
/// First occurrence fixes member order and codec. All references affect ownership.
pub fn plan(index: &Index, c: &Catalog) -> Vec<Batch> {
    let roles = roles(c);
    let mut positions = BTreeMap::new();
    let mut items: Vec<(u8, &str, Member)> = Vec::new();
    for row in &index.files {
        let (stage, owner) = roles.get(&row.path).copied().unwrap_or((3, ""));
        for (i, hash) in row.parts.iter().enumerate() {
            let pos = *positions.entry(hash).or_insert(items.len());
            if let Some((s, o, _)) = items.get_mut(pos) {
                *s = (*s).min(stage);
                if *o != owner {
                    *o = ""
                }
            } else {
                let len = (row.length as usize).saturating_sub(i * CHUNK).min(CHUNK);
                items.push((
                    stage,
                    owner,
                    Member {
                        hash: hash.clone(),
                        len,
                        codec: codec(&row.path, len),
                    },
                ));
            }
        }
    }
    let mut groups = BTreeMap::new();
    for (stage, owner, m) in items {
        let domain = if stage == 1 {
            8
        } else if owner.is_empty() {
            10
        } else {
            9
        };
        groups
            .entry((stage, domain, owner))
            .or_insert_with(Vec::new)
            .push(m);
    }
    let mut batches = Vec::new();
    for ((stage, domain, _), members) in groups {
        let mut size = 0;
        let mut batch = Batch {
            stage,
            domain,
            members: vec![],
        };
        for m in members {
            if size + m.len > 12 << 20 || batch.members.len() == 4096 {
                batches.push(batch);
                batch = Batch {
                    stage,
                    domain,
                    members: vec![],
                };
                size = 0;
            }
            size += m.len;
            batch.members.push(m);
        }
        batches.push(batch);
    }
    batches
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codec_and_batch_boundaries() {
        assert_eq!(codec("x.json", 8191), pack::MICRO);
        assert_eq!(codec("x.json", 8192), pack::ZSTD);
        assert_eq!(codec("x.png", 8192), pack::STORE);
        let catalog = Catalog {
            root: String::new(),
            tracks: BTreeMap::new(),
            karts: BTreeMap::new(),
            characters: BTreeMap::new(),
        };
        let mut index = Index {
            schema: "openkart.files/1".into(),
            files: vec![],
        };
        for i in 0..4097 {
            index.files.push(Row {
                length: 1,
                path: format!("{i:04}.json"),
                parts: vec![format!("{i:064x}")],
                sha256: format!("{i:064x}"),
            });
        }
        let batches = plan(&index, &catalog);
        assert_eq!(batches[0].members.len(), 4096);
        assert_eq!(batches[1].members.len(), 1);
        index.files.truncate(3);
        index.files[0].length = CHUNK as u64;
        index.files[1].length = CHUNK as u64 / 2;
        let batches = plan(&index, &catalog);
        assert_eq!(batches[0].members.len(), 2);
        assert_eq!(batches[1].members.len(), 1);
    }
}
