//! Bind only the local selectors. The rest of a stage may require server state.
use crate::assets::{read_pack_document, Client};
use openkart_native_ui::host_tree::{
    compile_and_resolve_bounds, expand_dialect_includes, FlatTreeBuilder,
};
use serde_json::{json, Value};

mod skin;
pub(super) use skin::Sprite;

#[derive(Clone, PartialEq)]
pub(super) struct Rider {
    pub id: String,
    pub equipment: crate::RaceEquipmentSelection,
    pub color: Option<u32>,
}

pub(super) struct Stage {
    pub preview: Option<[f64; 4]>,
    pub arrows: [[Option<Sprite>; 4]; 2],
    pub source: (std::path::PathBuf, crate::Region),
    pub rider: Option<Rider>,
    pub size: [f64; 2],
    pub anchor: [f64; 4],
    pub dialect: &'static str,
}

fn document(client: &mut Client<'_>, names: &[String]) -> Result<Option<(String, Value)>, String> {
    client
        .find_ui(names)?
        .map(|(path, bytes)| {
            let root = read_pack_document(&bytes).map_err(|e| format!("{path}: {e}"))?;
            Ok((path, root))
        })
        .transpose()
}

impl Stage {
    pub fn load(client: &mut Client<'_>) -> Result<[Self; 2], String> {
        let modern = client.modern_layout()?;
        let ready = if modern { "mq_window" } else { "stage_window" };
        let ready = document(client, &[format!("stage_/timeAttackReady/{ready}@zz.bml")])?
            .ok_or("Missing time attack stage")?;
        let (dialect, size, garage) = if modern {
            let template = if client.is_p3563() {
                let profile = openkart_native_ui::dialect::stage_profile(b"1600")?;
                profile["template"]
                    .as_str()
                    .ok_or("Invalid stage width")?
                    .to_owned()
            } else {
                "stage_window".into()
            };
            let size = if client.is_p3563() {
                [1600., 900.]
            } else {
                [1024., 768.]
            };
            (
                "Monocoque",
                size,
                vec![format!("stage_/garageX/{template}@zz.bml")],
            )
        } else {
            let revolution = ready.0.contains('@');
            let size = if revolution
                && !client
                    .legacy_time_attack()
                    .is_some_and(|p| p.era == crate::Era::Classic)
            {
                [1024., 768.]
            } else {
                [800., 600.]
            };
            let mut paths = vec![];
            if revolution {
                paths.push("stage_/garageStage/stage_window@zz.bml".into());
            }
            paths.push("stage_/garage/stage_window.bml".into());
            (
                if revolution {
                    "Revolution2012"
                } else {
                    "Classic2009"
                },
                size,
                paths,
            )
        };
        let garage = document(client, &garage)?.ok_or("Missing garage stage")?;
        let ready = if dialect == "Classic2009" {
            document(client, &["stage_/timeAttackSelect/stage_window.bml".into()])?.unwrap_or(ready)
        } else {
            ready
        };
        let mut frames = vec!["gui_/frame/frame.bml".to_owned()];
        match dialect {
            "Monocoque" => frames.insert(0, "gui_/monocoque/frame.bml".into()),
            "Revolution2012" => frames.insert(0, "gui_/revolution/frame.bml".into()),
            _ => frames.insert(0, "gui_/3rdLap/frame.bml".into()),
        }
        let frames = document(client, &frames)?;
        let source_path = (
            client.directory().to_owned(),
            client.region_override().unwrap_or("auto").parse()?,
        );
        let mut bind = |(path, root): (String, Value), choices: &[&str]| {
            let folder = path.rsplit_once('/').unwrap().0;
            let mut tree = expand_dialect_includes(dialect, root, |name| {
                document(
                    client,
                    &[
                        format!("{folder}/{name}@zz.bml"),
                        format!("{folder}/{name}.bml"),
                    ],
                )
            })?;
            let arrows = skin::arrows(client, &mut tree, folder, frames.as_ref());
            let mut builder = FlatTreeBuilder::new();
            let root = builder.emit(&tree, None);
            let target = choices
                .iter()
                .find_map(|name| builder.first_named(name))
                .ok_or_else(|| format!("Missing selection control in {path}"))?;
            let resolve = |target| {
                let ancestors = builder.ancestors(target);
                // Compile the selector and its parent chain only. Unrelated shop
                // controls and hidden dialogs can require a separate skin.
                let keep = |v: &Value| {
                    v.as_u64()
                        .is_some_and(|id| ancestors.contains(&(id as u32)))
                };
                let mut nodes: Vec<_> = builder
                    .nodes
                    .iter()
                    .filter(|node| keep(&node["id"]))
                    .cloned()
                    .collect();
                for node in &mut nodes {
                    node["children"].as_array_mut().unwrap().retain(keep);
                }
                let source = json!({"root":root,"sourceRows":true,
                "coordinateSpace":{"width":size[0] as u32,"height":size[1] as u32},
                "resources":{"frames":frames.as_ref().map(|(_,root)| root),"assets":{},"skin":{"missingFrameFallback":"NoFrameWarn"}},"defaults":{},"nodes":nodes});
                compile_and_resolve_bounds(&source, target, &ancestors, size)
                    .map_err(|e| format!("{path}: {e}"))
            };
            let anchor = resolve(target)?;
            let preview = ["charKartPreview", "kartPreview"]
                .into_iter()
                .find_map(|name| builder.first_named(name))
                .and_then(|id| resolve(id).ok());
            Ok::<_, String>(Self {
                source: source_path.clone(),
                rider: None,
                preview,
                arrows,
                size,
                anchor,
                dialect,
            })
        };
        Ok([
            bind(garage, &["karts", "itemList", "ContentTab"])?,
            bind(ready, &["trackCardPanel", "trackInfoCard", "content"])?,
        ])
    }
}
