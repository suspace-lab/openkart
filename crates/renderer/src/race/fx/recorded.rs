//! KSV has no physics owner. Feed the same booster clocks and drift meshes
//! from the recorded actors, without advancing a race or a wall-time RNG.
use super::*;
use openkart_replay::ghost::Ghost;

#[derive(Default, Clone, Copy)]
struct Edge {
    at: u32,
    starts: [u32; 2],
    team: bool,
    drifting: bool,
}

fn edges(stamps: &[f64], offset: f64) -> Vec<Edge> {
    let mut edges = Vec::new();
    let mut previous = 0;
    let mut edge = Edge::default();
    for row in stamps.chunks_exact(9) {
        // Ignore animation requests and unknown flags. Only the booster
        // selector, dual mode, instant acceleration and drift affect FX.
        let status = row[8] as u32 & (0x3007 | 0x8000 | 0x80);
        if status == previous {
            continue;
        }
        edge.at = (row[0] * 100. - offset).max(0.) as u32;
        if (status ^ previous) & 0x3007 != 0 {
            edge.starts[0] = edge.at;
            // A dual burst inherits the preceding booster family.
            if status & 0x3000 != 0x2000 {
                edge.team = status & 7 == 2;
            }
        }
        if (status ^ previous) & 0x8000 != 0 {
            edge.starts[1] = edge.at;
        }
        edge.drifting = status & 0x80 != 0;
        edges.push(edge);
        previous = status;
    }
    edges
}

struct RecordedDrift {
    drift: core::Drift,
    meshes: [(usize, usize); 6],
    ghost: Ghost,
    offset: f64,
    history: Vec<(u32, core::DriftPose)>,
}

impl RecordedDrift {
    fn sample(&mut self, time: u32, edges: &[Edge]) -> Result<(), &'static str> {
        // Keep a short moving window on a fixed grid. Always replay the same
        // particles after a seek, including when a host skips several frames.
        const STEP: u32 = 25;
        let end = time / STEP * STEP;
        let start = end.saturating_sub(1500);
        let first = edges
            .partition_point(|edge| edge.at < start)
            .saturating_sub(1);
        if !edges[first..].iter().any(|edge| edge.drifting) {
            self.drift.reset();
            return Ok(());
        }
        let world = |[x, y, z]: [f64; 3]| [x, z, -y];
        self.history.clear();
        let before = start.saturating_sub(STEP);
        let mut last = world(
            self.ghost
                .sample_position(self.offset + f64::from(before))
                .map_err(|_| "Invalid recorded drift position")?,
        );
        for tick in (start..=end).step_by(STEP as usize) {
            self.ghost
                .sample_position(self.offset + f64::from(tick))
                .map_err(|_| "Invalid recorded drift position")?;
            let (position, basis, _, status, _) = self.ghost.actor().ok_or("Missing drift pose")?;
            let position = world(position);
            let [right, back, up] = basis.map(world);
            let velocity =
                std::array::from_fn(|i| (position[i] - last[i]) * (1000. / f64::from(STEP)));
            last = position;
            self.history.push((
                tick,
                core::DriftPose {
                    position,
                    right,
                    forward: back.map(|v| -v),
                    up,
                    velocity,
                    drifting: status & 0x80 != 0,
                },
            ));
        }
        self.drift.replay(self.history.iter().copied())
    }
}

pub(crate) struct RecordedFx {
    actor: usize,
    timeline: BoosterTimeline,
    edges: Vec<Edge>,
    previous_starts: [u32; 2],
    drift: Option<RecordedDrift>,
}

impl RecordedFx {
    pub(crate) fn bind(
        model: &mut ModelParts<'_, impl AssetAccess>,
        actor: usize,
        nodes: usize,
        rows: &[f64],
        drift: Option<&[f64]>,
        stamps: &[f64],
        offset: f64,
    ) -> Result<(), &'static str> {
        if model
            .instance
            .recorded_fx
            .iter()
            .any(|fx| fx.actor == actor)
        {
            return Err("Duplicate replay effects");
        }
        let timeline = BoosterTimeline::read(&model, actor, rows, nodes)?;
        for source in timeline.sources() {
            model.instance.sources[source].visible = false;
        }
        crate::world_scene::mark_display_effect_sources(model.instance, timeline.sources());
        let drift = if let Some(values) = drift {
            let (drift, meshes, _) = Fx::parse_drift(model, values)?;
            let ghost = Ghost::new(stamps).map_err(|_| "Invalid recorded drift track")?;
            Some(RecordedDrift {
                drift,
                meshes,
                ghost,
                offset,
                history: Vec::new(),
            })
        } else {
            None
        };
        model.instance.recorded_fx.push(Self {
            actor,
            timeline,
            edges: edges(stamps, offset),
            previous_starts: [0; 2],
            drift,
        });
        Ok(())
    }

    pub(crate) fn reset(&mut self) {
        self.timeline.reset();
        self.previous_starts = [0; 2];
    }

    // On direct entry into an active boost, sample the kart transform at
    // its recorded edge first. Otherwise a seek can leave the nozzles hidden
    // in the first frame of the opening animation until playback resumes.
    pub(crate) fn warm_kart(
        &self,
        actors: &[bevy::prelude::Entity],
        query: &mut bevy::prelude::Query<'_, '_, &'static mut crate::actor_model::Actor>,
        time: u32,
    ) -> Result<(), &'static str> {
        let mut actor = query
            .get_mut(actors[self.actor])
            .map_err(|_| "Stale replay actor")?;
        let input = actor.input;
        if input[43] != 0. && input[43] as u32 != self.timeline.state {
            let end = self.edges.partition_point(|edge| edge.at <= time);
            if let Some(edge) = self.edges[..end].last() {
                let start = edge.starts[0].max(1);
                if start < time {
                    actor.prepare_kart_animations(start, &input)?;
                    actor.clear_prepared_kart_animations();
                }
            }
        }
        Ok(())
    }

    pub(crate) fn prepare(
        instance: &mut SceneInstance,
        scenes: &mut crate::world_scene::preparation::Scenes<'_, '_, '_>,
        time: u32,
    ) -> Result<(), &'static str> {
        let mut columns = BoosterColumns {
            actors: &instance.actors,
            head_effect: instance.race_head_effect,
            sources: &mut instance.sources,
            geometries: &mut instance.geometries,
            materials: &mut instance.materials,
            animations: &instance.animations,
            controllers: &mut instance.controllers,
            morphs: &mut instance.morphs,
        };
        for fx in &mut instance.recorded_fx {
            let input = scenes.actor(columns.actors[fx.actor])?.input;
            let visible = input[41] != 0.;
            let edges = &fx.edges[..fx.edges.partition_point(|edge| edge.at <= time)];
            let edge = edges.last().copied().unwrap_or_default();
            // A high playback rate may skip the entire inactive gap between
            // two identical boosts. Compare their recorded start times too.
            let restarted = std::array::from_fn(|i| edge.starts[i] != fx.previous_starts[i]);
            fx.timeline.prepare_at(
                &mut columns,
                scenes,
                edge.starts,
                restarted,
                core::DriftTimeline {
                    state: if visible { input[43] as u32 } else { 0 },
                    mode: if visible { input[42] as u32 } else { 0 },
                    exceed: visible && input[4] != 0.,
                    team: edge.team,
                },
                true,
            )?;
            fx.previous_starts = edge.starts;
            if let Some(d) = &mut fx.drift {
                if visible {
                    d.sample(time, edges)?;
                } else {
                    d.drift.reset();
                }
                Fx::publish_columns(&d.drift, d.meshes, columns.geometries, &mut instance.draws)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stamps(states: &[u32]) -> Vec<f64> {
        states
            .iter()
            .enumerate()
            .flat_map(|(i, &status)| {
                [
                    i as f64,
                    0.,
                    -(i as f64) * 30.,
                    0.,
                    10000.,
                    0.,
                    0.,
                    0.,
                    status as f64,
                ]
            })
            .collect()
    }

    #[test]
    fn boost_epochs_ignore_motion_and_drift_and_keep_dual_team() {
        let data = stamps(&[0, 2, 2 | 0x78, 0x8082, 0x9082, 0xa000, 0x2000, 0]);
        let events = edges(&data, 100.);
        assert_eq!(events.len(), 6);
        assert_eq!(events[1].starts, [0, 200]);
        assert!(events[1].drifting);
        assert_eq!(events[2].starts, [300, 200]);
        assert_eq!(events[3].starts, [400, 200]);
        assert_eq!(events[4].starts, [400, 500]);
        assert!(events[4].team);
        assert!(!events[5].team);
    }

    #[test]
    fn seek_rebuilds_drift_meshes_without_input_history_or_physics() {
        let data = stamps(&[0, 128, 128, 128, 128, 128, 0, 0]);
        let events = edges(&data, 0.);
        let mut d = RecordedDrift {
            drift: core::Drift::new(0, vec![[-0.5, 0., 0.], [0.5, 0., 0.]], 0.2, [-0.1, 0.1]),
            meshes: [(0, 0); 6],
            ghost: Ghost::new(&data).unwrap(),
            offset: 0.,
            history: Vec::new(),
        };
        d.sample(450, &events[..1]).unwrap();
        let strips = d.drift.skid.clone();
        let particles = d.drift.trail.clone();
        assert!(!strips.is_empty() && !particles.is_empty());
        d.sample(3000, &events).unwrap();
        assert!(d.drift.skid.is_empty() && d.drift.trail.is_empty());
        d.sample(50, &[]).unwrap();
        assert!(d.drift.skid.is_empty() && d.drift.trail.is_empty());
        d.sample(450, &events[..1]).unwrap();
        assert_eq!(strips, d.drift.skid);
        assert_eq!(particles, d.drift.trail);
        d.sample(451, &events[..1]).unwrap();
        assert_eq!(particles, d.drift.trail);
    }

    #[test]
    fn motion_or_speed_alone_never_starts_a_drift_or_boost() {
        assert!(edges(&stamps(&[0, 0x78, 0x4000, 0xf00, 0]), 0.).is_empty());
    }
}
