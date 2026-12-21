//! Character and pet clip input from Object47 sequence and controller rows.
use super::{arr, index, mesh_wires::finite_word, num, AssetGraph, R};
use crate::actor::animation_source::ModelKeys;
use openkart_resources::asset_graph::ModelAnimationRef;
use serde_json::Value;
use std::sync::Arc;

pub(super) use openkart_race_core::sequence::Sequence;

pub(super) fn is_prs(controller: ModelAnimationRef<'_>) -> bool {
    match controller {
        ModelAnimationRef::Prs(_) => true,
        ModelAnimationRef::Edited(row) => row["className"] == "PRSTontroller",
        _ => false,
    }
}

pub(super) fn is_integer(controller: ModelAnimationRef<'_>) -> bool {
    match controller {
        ModelAnimationRef::Integer(_) => true,
        ModelAnimationRef::Edited(row) => row["className"] == "IntTontroller",
        _ => false,
    }
}

#[derive(Clone, Copy)]
pub(super) enum TrackKind {
    Position,
    Rotation,
    Scale,
    Integer,
}

impl TrackKind {
    fn field(self) -> &'static str {
        match self {
            Self::Position => "position",
            Self::Rotation => "rotation",
            Self::Scale => "scale",
            Self::Integer => "keys",
        }
    }

    pub(super) fn keys<'a>(
        self,
        graph: &'a AssetGraph,
        controller: ModelAnimationRef<'a>,
    ) -> R<ModelKeys<'a>> {
        let id = match (controller, self) {
            (ModelAnimationRef::Prs(prs), Self::Position) => prs.position,
            (ModelAnimationRef::Prs(prs), Self::Rotation) => prs.rotation,
            (ModelAnimationRef::Prs(prs), Self::Scale) => prs.scale,
            (ModelAnimationRef::Integer(integer), Self::Integer) => Some(integer.keys),
            (ModelAnimationRef::Edited(row), _) => {
                return Ok(ModelKeys::read(graph, &row[self.field()])?)
            }
            _ => return Err("Unsupported raw character animation track".into()),
        };
        Ok(ModelKeys::authored(graph, id)?)
    }
}

pub(super) fn pack_track(
    wire: &mut Vec<f64>,
    graph: &AssetGraph,
    controller: ModelAnimationRef<'_>,
    kind: TrackKind,
) -> R<bool> {
    let base = match controller {
        ModelAnimationRef::Prs(prs) => prs.clock,
        ModelAnimationRef::Integer(integer) => integer.clock,
        ModelAnimationRef::Edited(row) => {
            let base = &row["base"];
            wire.extend([
                num(&base["phase"])?,
                num(&base["frequency"])?,
                num(&base["cycleMode"])?,
            ]);
            return pack_rows(wire, kind.keys(graph, controller)?, kind);
        }
        _ => return Err("Unsupported raw character animation track".into()),
    };
    wire.extend([
        f64::from(base.phase),
        finite_word(base.frequency)?,
        f64::from(base.cycle),
    ]);
    pack_rows(wire, kind.keys(graph, controller)?, kind)
}

fn pack_rows(wire: &mut Vec<f64>, keys: ModelKeys<'_>, kind: TrackKind) -> R<bool> {
    if keys.is_null() {
        wire.push(0.);
        return Ok(false);
    }
    let (expected, size) = match kind {
        TrackKind::Position | TrackKind::Scale => (1, 16),
        TrackKind::Rotation => (1, 20),
        TrackKind::Integer => (3, 8),
    };
    if !keys.is_fixed(expected, None) {
        return Err("Unsupported raw character animation track".into());
    }
    // The old packer validated each record's bytes before its size, in order.
    // Retain that order for edited input while borrowing decoded binary rows.
    let append = |wire: &mut Vec<f64>, raw: &[u8]| -> R<()> {
        if raw.len() != size {
            return Err("Raw character key record size".into());
        }
        let u32_at = |at: usize| u32::from_le_bytes(raw[at..at + 4].try_into().unwrap());
        let f32_at = |at: usize| f32::from_bits(u32_at(at)) as f64;
        wire.push(u32_at(0) as f64);
        match kind {
            TrackKind::Position | TrackKind::Scale => {
                wire.extend([f32_at(4), f32_at(8), f32_at(12)])
            }
            TrackKind::Rotation => wire.extend([f32_at(8), f32_at(12), f32_at(16), f32_at(4)]),
            TrackKind::Integer => {
                wire.push(i32::from_le_bytes(raw[4..8].try_into().unwrap()) as f64)
            }
        }
        Ok(())
    };
    match keys {
        ModelKeys::Edited(row) => {
            let rows = arr(&row["records"])?;
            wire.push(rows.len() as f64);
            for row in rows {
                let raw = arr(&row["$bytes"])?
                    .iter()
                    .map(|n| {
                        n.as_u64()
                            .and_then(|byte| u8::try_from(byte).ok())
                            .ok_or("Raw key byte invalid")
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                append(wire, &raw)?;
            }
        }
        _ => {
            let rows = keys.rows("Raw actor array missing", "Raw key byte invalid")?;
            wire.push(rows.len() as f64);
            for row in rows {
                append(wire, &row)?;
            }
        }
    }
    Ok(true)
}

pub(super) fn pack_clip(wire: &mut Vec<f64>, entry: &Value, assets: &[Arc<AssetGraph>]) -> R<()> {
    let g = &assets[index(
        if entry.is_object() {
            &entry["base"]
        } else {
            entry
        },
        assets.len(),
    )?];
    let replacements = if entry.is_object() {
        let rows = arr(&entry["channels"])?;
        if rows.len() != 24 {
            return Err("Raw composite clip channel count".into());
        }
        Some(rows)
    } else {
        None
    };
    let sequence = Sequence::character(g)?;
    wire.push(sequence.span()?);
    for (i, channel) in sequence.channels()?.iter().enumerate() {
        let (channel_graph, prs) = if let Some(rows) = replacements {
            let graph = &assets[index(&rows[i][0], assets.len())?];
            let id = num(&rows[i][1])?;
            if id < 0. || id > 65535. || id.fract() != 0. {
                return Err("Raw composite Object47 id".into());
            }
            (
                graph.as_ref(),
                graph
                    .model_animation(id as u16)
                    .ok_or("Raw composite PRS source missing")?,
            )
        } else {
            (g.as_ref(), channel.read(g)?)
        };
        if !is_prs(prs) {
            return Err("Raw character PRS channel".into());
        }
        pack_track(wire, channel_graph, prs, TrackKind::Position)?;
        pack_track(wire, channel_graph, prs, TrackKind::Rotation)?;
    }
    let root = sequence.integer().read(g)?;
    if !is_integer(root) {
        return Err("Raw character integer channel".into());
    }
    pack_track(wire, g, root, TrackKind::Integer)?;
    sequence.map()?.append(wire)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actor::animation_source::tests::{bits, edited, sequence, Fixture};
    use serde_json::json;

    #[test]
    fn character_sequence_and_composite_clips_keep_wire_bits_and_dangling_field_error() {
        let native = Arc::new(sequence(Fixture::Character));
        let edited = Arc::new(edited(Fixture::Character));
        let replacement = json!({"base":0,"channels":vec![json!([1,2]);24]});
        let assets = [native.clone(), edited.clone()];
        let mut before = Vec::new();
        let mut after = Vec::new();
        pack_clip(&mut before, &json!(0), &assets).unwrap();
        pack_clip(&mut after, &json!(1), &assets).unwrap();
        assert_eq!(bits(&before), bits(&after));
        assert_eq!(before[6].to_bits(), (-0_f64).to_bits());
        after.clear();
        pack_clip(&mut after, &replacement, &assets).unwrap();
        assert_eq!(bits(&before), bits(&after));

        let mut broken = sequence(Fixture::Character);
        broken.fields.remove(&40);
        assert_eq!(
            pack_clip(&mut Vec::new(), &json!(0), &[Arc::new(broken)]).unwrap_err(),
            "Asset graph field reference is dangling"
        );
    }
}
