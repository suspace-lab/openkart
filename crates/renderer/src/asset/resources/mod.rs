//! Raw resource decoding bridge. Pure decoders, asset graphs, codecs, and
//! parameter tables live in `openkart-resources`; this module owns the
//! thread-local `ResourceAsset` handle table and `runtime` ABI.
#[cfg(test)]
mod lease_tests;

use crate::{RuntimeError, RuntimeErrorExt};
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::sync::Arc;

pub(crate) use openkart_resources::{
    asset_graph::{scene_settings, AssetGraph},
    binary_xml, parse_model, parse_track, read_binary_xml, resource_number, text_archive_xml,
    text_content_config, text_xml, text_xml_root, Reader, Result,
};

fn byte_error(error: String) -> RuntimeError {
    RuntimeError::message(&error)
}

// Lifetime belongs to the explicit native scene/resource owner; callers must
// release/free it on failure and disposal. No host finalization is required.
thread_local! {
    static NEXT_ASSET: Cell<u32> = const { Cell::new(1) };
    static ASSETS: RefCell<BTreeMap<u32, (Arc<AssetGraph>, usize)>> = const { RefCell::new(BTreeMap::new()) };
}

pub(crate) fn asset_graph(handle: u32) -> Result<Arc<AssetGraph>> {
    ASSETS
        .with(|assets| assets.borrow().get(&handle).map(|entry| entry.0.clone()))
        .ok_or_else(|| "Stale native resource handle".into())
}

fn next_handle() -> std::result::Result<u32, RuntimeError> {
    NEXT_ASSET.with(|next| {
        let handle = next.get();
        let next_id = handle
            .checked_add(1)
            .ok_or_else(|| RuntimeError::message("Native resource handle space exhausted"))?;
        next.set(next_id);
        Ok(handle)
    })
}

pub struct ResourceAsset {
    pub(crate) graph: Arc<AssetGraph>,
    handle: u32,
}

impl Drop for ResourceAsset {
    fn drop(&mut self) {
        ASSETS.with(|assets| assets.borrow_mut().remove(&self.handle));
    }
}

impl ResourceAsset {
    pub fn pet_faces(&self) -> std::result::Result<Vec<u32>, RuntimeError> {
        crate::actor::asset::pet_animation::face_ids(&self.graph).map_err(byte_error)
    }

    /// Texture indices authored by this character animation's integer channel.
    pub fn character_faces(&self) -> std::result::Result<&[u32], RuntimeError> {
        let root = crate::asset_core_scene::object_reference(&self.graph.root["root"])
            .and_then(|id| self.graph.model_animation(id));
        match root {
            Some(openkart_resources::asset_graph::ModelAnimationRef::Character(clip)) => {
                Ok(clip.map())
            }
            _ => Err(RuntimeError::message("Character animation root expected")),
        }
    }

    pub fn new(kind: &str, bytes: &[u8]) -> std::result::Result<ResourceAsset, RuntimeError> {
        let graph = match kind {
            "track" => parse_track(bytes),
            "scene" => parse_track(bytes).and_then(|mut graph| {
                graph.root["settings"] = serde_json::to_value(scene_settings(&graph)?)
                    .map_err(|_| "Asset scene settings serialization")?;
                Ok(graph)
            }),
            "binaryXml" => {
                let mut r = Reader::new(bytes, 1_000_000);
                binary_xml(&mut r).and_then(|root| {
                    r.finish()?;
                    Ok(AssetGraph {
                        base: None,
                        road_records: Default::default(),
                        root,
                        objects: Default::default(),
                        fields: BTreeMap::new(),
                    })
                })
            }
            "textXml" => text_xml(bytes).map(|root| AssetGraph {
                base: None,
                road_records: Default::default(),
                root,
                objects: Default::default(),
                fields: BTreeMap::new(),
            }),
            "model" | "kartAnimation" | "characterAnimation" | "petSequence" => {
                parse_model(bytes, kind)
            }
            _ => Err("unsupported native asset kind".into()),
        }
        .map_err(byte_error)?;
        Self::from_graph(graph, bytes.len())
    }

    /// Admit a graph decoded by the host without parsing its source again.
    pub fn from_graph(
        graph: AssetGraph,
        source_bytes: usize,
    ) -> std::result::Result<Self, RuntimeError> {
        let handle = next_handle()?;
        let graph = Arc::new(graph);
        ASSETS.with(|assets| {
            assets
                .borrow_mut()
                .insert(handle, (graph.clone(), source_bytes))
        });
        Ok(Self { graph, handle })
    }

    pub fn scene_scale(
        &mut self,
        object: u32,
        scale: &[f64],
    ) -> std::result::Result<Vec<f64>, RuntimeError> {
        if scale.len() != 3 || scale.iter().any(|v| !v.is_finite()) {
            return Err(RuntimeError::message("Raw scene scale shape"));
        }
        let object =
            u16::try_from(object).map_err(|_| RuntimeError::message("Raw scene scale object"))?;
        let node = self
            .graph
            .object(object)
            .ok_or_else(|| RuntimeError::message("Raw scene scale node"))?;
        if crate::asset_core_scene::slots(&self.graph, node, 1).map_err(RuntimeError::message)?
            ["kind"]
            == "prs"
        {
            return Err(RuntimeError::message("Raw controlled node scale"));
        }
        let mut graph = AssetGraph::derived(&self.graph);
        graph.object_mut(object).unwrap()["nativeSerializedScale"] = json!(scale);
        let local = crate::asset_core_scene::authored_local(graph.object(object).unwrap())
            .map_err(RuntimeError::message)?;
        self.graph = Arc::new(graph);
        ASSETS.with(|assets| {
            let mut assets = assets.borrow_mut();
            let entry = assets.get_mut(&self.handle).unwrap();
            entry.0 = self.graph.clone();
        });
        Ok(local.to_vec())
    }

    /// LoadScene.setNodePose: authored basis with written position and scale.
    /// PRS-controlled nodes stay with their controller owner.
    pub fn scene_pose(
        &mut self,
        object: u32,
        position: &[f64],
        scale: &[f64],
    ) -> std::result::Result<Vec<f64>, RuntimeError> {
        if position.len() != 3
            || scale.len() != 3
            || position.iter().chain(scale).any(|v| !v.is_finite())
        {
            return Err(RuntimeError::message("Raw scene pose shape"));
        }
        let object =
            u16::try_from(object).map_err(|_| RuntimeError::message("Raw scene pose object"))?;
        let node = self
            .graph
            .object(object)
            .ok_or_else(|| RuntimeError::message("Raw scene pose node"))?;
        if crate::asset_core_scene::slots(&self.graph, node, 1).map_err(RuntimeError::message)?
            ["kind"]
            == "prs"
        {
            return Err(RuntimeError::message("Raw controlled node pose"));
        }
        let mut graph = AssetGraph::derived(&self.graph);
        let row = graph.object_mut(object).unwrap();
        row["nativeSerializedScale"] = json!(scale);
        row["nativeSerializedPosition"] = json!(position);
        let local = crate::asset_core_scene::authored_local(graph.object(object).unwrap())
            .map_err(RuntimeError::message)?;
        self.graph = Arc::new(graph);
        ASSETS.with(|assets| {
            let mut assets = assets.borrow_mut();
            let entry = assets.get_mut(&self.handle).unwrap();
            entry.0 = self.graph.clone();
        });
        Ok(local.to_vec())
    }

    pub fn scene_aura(&mut self, opaque: &[u32]) -> std::result::Result<(), RuntimeError> {
        let compiled =
            crate::asset_core_scene::compile(&self.graph, &[]).map_err(RuntimeError::message)?;
        let mut graph = AssetGraph::derived(&self.graph);
        for (index, node) in compiled.nodes.iter().enumerate() {
            if opaque.contains(&(compiled.objects[index] as u32)) {
                let alpha = node
                    .state
                    .alpha
                    .aura_alpha(&self.graph)
                    .map_err(RuntimeError::message)?;
                graph
                    .object_mut(compiled.objects[index] as u16)
                    .ok_or_else(|| RuntimeError::message("Aura node identity"))?["slots"][3] =
                    alpha;
            }
        }
        self.graph = Arc::new(graph);
        ASSETS.with(|assets| {
            assets.borrow_mut().get_mut(&self.handle).unwrap().0 = self.graph.clone();
        });
        Ok(())
    }

    pub fn sample_track_motion(
        &self,
        roots: &[u32],
        ages: &[f64],
    ) -> std::result::Result<Vec<f64>, RuntimeError> {
        if self.graph.root["nativeTrackVisualOnly"] == true {
            return Err(RuntimeError::message(
                "Render-only track asset has no simulation motion",
            ));
        }
        crate::cold_runtime::with_world(|world| {
            crate::asset_core_scene::sample_track_motion(world, &self.graph, roots, ages)
                .map_err(RuntimeError::message)
        })
    }

    pub fn scene_envelope(&self, object: u32) -> std::result::Result<String, RuntimeError> {
        let object = u16::try_from(object)
            .map_err(|_| RuntimeError::message("Raw envelope object range"))?;
        serde_json::to_string(&crate::asset_core_scene::envelope(&self.graph, object))
            .map_err(|e| RuntimeError::message(&e.to_string()))
    }

    pub fn scene_variant(&self, options: &str) -> std::result::Result<ResourceAsset, RuntimeError> {
        let options: Value =
            serde_json::from_str(options).map_err(|e| RuntimeError::message(&e.to_string()))?;
        let graph = Arc::new(
            crate::asset_core_scene::variant(&self.graph, &options)
                .map_err(RuntimeError::message)?,
        );
        let handle = next_handle()?;
        ASSETS.with(|assets| assets.borrow_mut().insert(handle, (graph.clone(), 0)));
        Ok(Self { graph, handle })
    }

    pub fn handle(&self) -> u32 {
        self.handle
    }

    pub fn track_data(
        &self,
        operation: &str,
        object_id: i32,
        reverse: bool,
        recorded: bool,
    ) -> std::result::Result<String, RuntimeError> {
        if self.graph.root["nativeTrackVisualOnly"] == true {
            return Err(RuntimeError::message(
                "Render-only track asset has no course data",
            ));
        }
        if object_id < -1 || object_id > 65535 {
            return Err(RuntimeError::message("Native track object id range"));
        }
        openkart_resources::track_summary::wire_json(
            &self.graph,
            operation,
            if object_id < 0 {
                None
            } else {
                Some(object_id as u16)
            },
            reverse,
            recorded,
        )
        .map_err(byte_error)
    }

    pub fn scene_requirements(&self) -> std::result::Result<String, RuntimeError> {
        crate::world_scene::raw_requirements(self)
    }

    pub fn track_admission(
        &self,
        operation: &str,
        input: &str,
    ) -> std::result::Result<String, RuntimeError> {
        if self.graph.root["nativeTrackVisualOnly"] == true {
            return Err(RuntimeError::message(
                "Render-only track asset has no course admission",
            ));
        }
        let input =
            serde_json::from_str(input).map_err(|e| RuntimeError::message(&e.to_string()))?;
        let result = openkart_resources::track_admission::run_graph(&self.graph, operation, &input)
            .map_err(byte_error)?;
        serde_json::to_string(&result).map_err(|e| RuntimeError::message(&e.to_string()))
    }

    pub fn projection(&self) -> std::result::Result<String, RuntimeError> {
        serde_json::to_string(self.graph.as_ref())
            .map_err(|e| RuntimeError::message(&e.to_string()))
    }

    pub fn retain(&self) -> std::result::Result<ResourceAsset, RuntimeError> {
        let handle = next_handle()?;
        ASSETS.with(|assets| assets.borrow_mut().insert(handle, (self.graph.clone(), 0)));
        Ok(Self {
            graph: self.graph.clone(),
            handle,
        })
    }

    pub fn projection_as(&self, kind: &str) -> std::result::Result<String, RuntimeError> {
        if !["scene", "track"].contains(&kind) {
            return Err(RuntimeError::message(
                "Unsupported canonical projection kind",
            ));
        }
        let mut root = self.graph.root.clone();
        if kind == "scene" {
            let settings = scene_settings(&self.graph).map_err(RuntimeError::message)?;
            root["settings"] =
                serde_json::to_value(settings).map_err(|error| byte_error(error.to_string()))?;
        } else if let Some(root) = root.as_object_mut() {
            root.remove("settings");
        }
        #[derive(serde::Serialize)]
        struct Projection<'a> {
            root: Value,
            objects: BTreeMap<u16, &'a Value>,
            fields: BTreeMap<u16, &'a openkart_resources::AssetField>,
        }
        serde_json::to_string(&Projection {
            root,
            objects: self.graph.objects_view(),
            fields: self.graph.fields_view(),
        })
        .map_err(|e| RuntimeError::message(&e.to_string()))
    }

    /// Cold attachment metadata only. Geometry/skin/key arenas stay resident and
    /// are consumed directly by actor_asset, never projected into host arrays.
    pub fn actor_metadata(&self) -> std::result::Result<String, RuntimeError> {
        let out =
            openkart_resources::skid_metadata::actor_metadata(&self.graph).map_err(byte_error)?;
        serde_json::to_string(&out).map_err(|e| RuntimeError::message(&e.to_string()))
    }

    pub fn actor_attachments(&self) -> std::result::Result<String, RuntimeError> {
        let rows = openkart_resources::skid_metadata::actor_attachments(&self.graph)
            .map_err(byte_error)?;
        serde_json::to_string(&rows).map_err(|e| RuntimeError::message(&e.to_string()))
    }

    pub fn character_socket_topology(&self) -> std::result::Result<Vec<u32>, RuntimeError> {
        openkart_resources::skid_metadata::character_socket_topology(&self.graph)
            .map_err(byte_error)
    }

    pub fn character_metadata(&self) -> std::result::Result<String, RuntimeError> {
        let out = openkart_resources::skid_metadata::character_metadata(&self.graph)
            .map_err(byte_error)?;
        serde_json::to_string(&out).map_err(|e| RuntimeError::message(&e.to_string()))
    }
}

pub fn resource_parse(kind: &str, bytes: &[u8]) -> std::result::Result<String, RuntimeError> {
    let value = match kind {
        "binaryXml" => {
            let mut r = Reader::new(bytes, 1_000_000);
            let value = read_binary_xml(&mut r).map_err(byte_error)?;
            r.finish().map_err(byte_error)?;
            return serde_json::to_string(&value)
                .map_err(|e| RuntimeError::message(&e.to_string()));
        }
        "textXml" => text_xml(bytes).map_err(byte_error)?,
        "aiParameters" => openkart_resources::ai::parameters(bytes).map_err(byte_error)?,
        "textContentConfig" => text_content_config(bytes).map_err(byte_error)?,
        "textArchiveXml" => text_archive_xml(bytes).map_err(byte_error)?,
        "textShopXml" => openkart_resources::text_shop_xml(bytes).map_err(byte_error)?,
        "textXml2009" => text_xml_root(bytes, true).map_err(byte_error)?,
        "uiTemplate" => crate::ui::dialect::template(bytes).map_err(byte_error)?,
        "uiStageProfile" => crate::ui::dialect::stage_profile(bytes).map_err(byte_error)?,
        _ => return ResourceAsset::new(kind, bytes)?.projection(),
    };
    serde_json::to_string(&value).map_err(|e| RuntimeError::message(&e.to_string()))
}

pub fn resource_decode_dxt(
    bytes: &[u8],
    width: u32,
    height: u32,
    format: &str,
) -> std::result::Result<Vec<u8>, RuntimeError> {
    openkart_resources::image_codecs::decode_dxt(bytes, width as usize, height as usize, format)
        .map_err(byte_error)
}

pub fn resource_decode_png(bytes: &[u8]) -> std::result::Result<Vec<u8>, RuntimeError> {
    let (width, height, pixels) =
        openkart_resources::image_codecs::decode_png(bytes).map_err(byte_error)?;
    let mut output = Vec::with_capacity(8 + pixels.len());
    output.extend_from_slice(&width.to_le_bytes());
    output.extend_from_slice(&height.to_le_bytes());
    output.extend_from_slice(&pixels);
    Ok(output)
}

pub fn resource_body_spec(
    attributes: &str,
    baseline: &str,
    speed_only: bool,
    p1141_start_time: Option<bool>,
) -> std::result::Result<String, RuntimeError> {
    let attributes =
        serde_json::from_str(attributes).map_err(|e| RuntimeError::message(&e.to_string()))?;
    let baseline =
        serde_json::from_str(baseline).map_err(|e| RuntimeError::message(&e.to_string()))?;
    let value = openkart_resources::body_spec::body_spec(
        &attributes,
        &baseline,
        speed_only,
        p1141_start_time.unwrap_or(false),
    )
    .map_err(byte_error)?;
    serde_json::to_string(&value).map_err(|e| RuntimeError::message(&e.to_string()))
}

/// Counts only: source byte sum is parsed input volume, not resident allocation.
pub fn resource_asset_stats() -> Vec<f64> {
    ASSETS.with(|assets| {
        let assets = assets.borrow();
        vec![
            assets.len() as f64,
            assets.values().map(|entry| entry.1).sum::<usize>() as f64,
            assets
                .values()
                .map(|entry| entry.0.object_ids().len())
                .sum::<usize>() as f64,
            assets
                .values()
                .map(|entry| entry.0.fields_view().len())
                .sum::<usize>() as f64,
        ]
    })
}

pub fn resource_decode_tga(bytes: &[u8]) -> std::result::Result<Vec<u8>, RuntimeError> {
    openkart_resources::textures::tga(bytes).map_err(byte_error)
}

pub fn resource_decode_dds(bytes: &[u8]) -> std::result::Result<Vec<u8>, RuntimeError> {
    openkart_resources::textures::dds(bytes).map_err(byte_error)
}

pub fn resource_compose_character(
    body: &[u8],
    high: &[u8],
    primary: u32,
    highlight: u32,
) -> std::result::Result<Vec<u8>, RuntimeError> {
    openkart_resources::textures::compose_character(body, high, primary, highlight)
        .map_err(byte_error)
}

pub fn resource_compose_kart(
    base: &[u8],
    first: &[u8],
    second: &[u8],
    primary: u32,
    high: u32,
    secondary: u32,
    secondary_high: u32,
) -> std::result::Result<Vec<u8>, RuntimeError> {
    openkart_resources::textures::compose_kart(
        base,
        first,
        second,
        primary,
        high,
        secondary,
        secondary_high,
    )
    .map_err(byte_error)
}

pub fn resource_prepare_effect(
    bytes: &[u8],
    width: u32,
    height: u32,
) -> std::result::Result<Vec<u8>, RuntimeError> {
    openkart_resources::textures::prepare_effect(bytes, width, height).map_err(byte_error)
}

pub fn resource_rgba_opaque(bytes: &[u8]) -> bool {
    openkart_resources::textures::rgba_opaque(bytes)
}

pub fn resource_vehicle_footprint(values: &[f64]) -> std::result::Result<Vec<f64>, RuntimeError> {
    openkart_resources::vehicle::vehicle_footprint(values).map_err(byte_error)
}

pub fn resource_ai_path(
    bytes: &[u8],
    track_hash: u32,
) -> std::result::Result<String, RuntimeError> {
    let value = openkart_resources::ai::path(bytes, track_hash).map_err(byte_error)?;
    serde_json::to_string(&value).map_err(|e| RuntimeError::message(&e.to_string()))
}

pub fn resource_ai_targets(bytes: &[u8], riders: u32) -> std::result::Result<String, RuntimeError> {
    let value = openkart_resources::ai::target_ranks(bytes, riders).map_err(byte_error)?;
    serde_json::to_string(&value).map_err(|e| RuntimeError::message(&e.to_string()))
}

pub fn resource_parameter(
    operation: &str,
    input: &str,
) -> std::result::Result<String, RuntimeError> {
    if operation == "classicRaceRiderPortrait" {
        return openkart_race_hud::rider_portrait::parameter(input).map_err(byte_error);
    }
    if operation == "ordinaryRaceHudSurface" {
        return openkart_race_hud::hud_surface_parameter(input).map_err(byte_error);
    }
    let input = serde_json::from_str(input).map_err(|e| RuntimeError::message(&e.to_string()))?;
    let value = openkart_resources::parameters::apply(operation, &input).map_err(byte_error)?;
    serde_json::to_string(&value).map_err(|e| RuntimeError::message(&e.to_string()))
}
