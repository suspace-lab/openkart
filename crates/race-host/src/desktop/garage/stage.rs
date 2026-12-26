//! Bind only the local selectors. The rest of a stage may require server state.
use crate::assets::{read_pack_document, Client};
use openkart_native_ui::host_tree::{
    compile_and_resolve_bounds, expand_dialect_includes, FlatTreeBuilder,
};
use serde_json::{json, Value};

pub(super) struct Stage {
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
        let frames = document(client, &frames)?.map(|(_, root)| root);
        let mut bind = |(path, root): (String, Value), choices: &[&str]| {
            let folder = path.rsplit_once('/').unwrap().0;
            let tree = expand_dialect_includes(dialect, root, |name| {
                document(
                    client,
                    &[
                        format!("{folder}/{name}@zz.bml"),
                        format!("{folder}/{name}.bml"),
                    ],
                )
            })?;
            let mut builder = FlatTreeBuilder::new();
            let root = builder.emit(&tree, None);
            let target = choices
                .iter()
                .find_map(|name| builder.first_named(name))
                .ok_or_else(|| format!("Missing selection control in {path}"))?;
            let ancestors = builder.ancestors(target);
            // Compile the selector and its parent chain only. Unrelated shop
            // controls and hidden dialogs can require a separate skin.
            let keep = |v: &Value| {
                v.as_u64()
                    .is_some_and(|id| ancestors.contains(&(id as u32)))
            };
            builder.nodes.retain(|node| keep(&node["id"]));
            for node in &mut builder.nodes {
                node["children"].as_array_mut().unwrap().retain(keep);
            }
            let source = json!({"root":root,"sourceRows":true,
                "coordinateSpace":{"width":size[0] as u32,"height":size[1] as u32},
                "resources":{"frames":frames,"assets":{},"skin":{"missingFrameFallback":"NoFrameWarn"}},"defaults":{},"nodes":builder.nodes});
            let anchor = compile_and_resolve_bounds(&source, target, &ancestors, size)
                .map_err(|e| format!("{path}: {e}"))?;
            Ok::<_, String>(Self {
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
