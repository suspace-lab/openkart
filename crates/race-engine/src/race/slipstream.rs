//! Read committed outputs from the same field that owns the timers and trails.
#[cfg(not(target_arch = "wasm32"))]
use crate::race_lifecycle::closed::grid::RaceField;
use crate::race_lifecycle::{self, RaceIdentity, Sessions};
use bevy::{ecs::system::SystemParam, prelude::*};
use openkart_rules::slipstream::Output;

/// Observation runs after simulation, which borrows the field mutably.
#[derive(SystemParam)]
pub(crate) struct DraftRead<'w, 's> {
    sessions: Res<'w, Sessions>,
    identities: Query<'w, 's, &'static RaceIdentity>,
    #[cfg(not(target_arch = "wasm32"))]
    fields: Query<'w, 's, &'static RaceField>,
}

impl DraftRead<'_, '_> {
    pub(crate) fn draft_output(&self, session: u32, race: u32) -> Output {
        let Some(entity) = self.sessions.indexed_entity(session, race) else {
            return Output::default();
        };
        if !self
            .identities
            .get(entity)
            .is_ok_and(|id| id.session == session && id.handle == race)
        {
            return Output::default();
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Ok(field) = self.fields.get(entity) {
            return field.frames()[0].draft;
        }
        Output::default()
    }
}

pub(crate) fn audio_draft(world: &World, session: u32, race: u32) -> (bool, bool) {
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(field) = race_lifecycle::race_entity(world, session, race)
        .and_then(|entity| world.get::<RaceField>(entity))
    {
        let draft = field.frames()[0].draft;
        return (draft.charging, draft.hud_active);
    }
    (false, false)
}

#[cfg(test)]
mod tests {
    use bevy::prelude::*;
    use openkart_rules::slipstream::{Follower, Output, Slipstream, Trail};
    use openkart_simulation::{
        app_runtime::{self as core, Kernel},
        peer_driving,
    };

    #[test]
    fn per_kart_draft_changes_longitudinal_force_only_inside_burst() {
        for (duration, multiplier) in [(2000., 1.10f32), (2000., 1.15), (2000., 1.), (0., 1.15)] {
            let mut world = World::new();
            world.init_resource::<crate::simulation::Owner>();
            world.init_resource::<crate::race_lifecycle::Sessions>();
            let session = crate::simulation::begin(&mut world).unwrap();
            let race = crate::race_lifecycle::create(&mut world, session, &[], true).unwrap();
            assert_eq!(
                core::batch_in_world(&mut world, &[51], &[1., 2., 0., 0., 0., 0.]).unwrap(),
                [0.]
            );
            let mut kart = [0.; 512];
            kart[5] = 40.;
            kart[9] = 1.;
            kart[72] = 2000.; // live forward acceleration
            kart[71] = 1.; // drive scale
            kart[196] = 1.; // average ground normal Y
            kart[384] = 1.; // throttle
            kart[peer_driving::DRAFT_SCALE] = 1.;
            kart[peer_driving::DRAFT_TICK] = duration;
            kart[peer_driving::CONFIG_OFFSET..][..peer_driving::CONFIG_LEN].copy_from_slice(
                &peer_driving::Parameters {
                    draft_multiplier: multiplier.into(),
                    ..Default::default()
                }
                .encode(),
            );
            core::buffer_in_world(&mut world, 1, 0, 0, 0, kart.len(), Some(&kart)).unwrap();
            let mut packet = [0.; 43];
            packet[1] = -1.;
            crate::race_lifecycle::closed::configure(&mut world, session, race, &packet).unwrap();

            let mut stream = Slipstream::default();
            let mut lead = Trail::default();
            let mut advance = |world: &mut World, time, x, restart| {
                if restart {
                    stream = Slipstream::default();
                    lead = Trail::default();
                }
                lead.sample([x, 0., 0.], [1., 0., 0.], false);
                let words = core::buffer_in_world(
                    world,
                    1,
                    0,
                    0,
                    0,
                    peer_driving::CONFIG_OFFSET + peer_driving::CONFIG_LEN,
                    None,
                )
                .unwrap();
                let params =
                    peer_driving::Parameters::decode(&words[peer_driving::CONFIG_OFFSET..])
                        .unwrap();
                let driver = Follower {
                    position: std::array::from_fn(|i| words[i] as f32),
                    velocity: std::array::from_fn(|i| words[3 + i] as f32),
                    locked: false,
                    duration_ms: words[peer_driving::DRAFT_TICK] as u32,
                    multiplier: params.draft_multiplier as f32,
                };
                let out = stream.advance(time, driver, [&lead]);
                core::buffer_in_world(
                    world,
                    1,
                    0,
                    0,
                    peer_driving::DRAFT_SCALE,
                    1,
                    Some(&[out.scale.into()]),
                )
                .unwrap();
                let force = core::with_kernel(world, |kernel| {
                    kernel.physics(|phase| Ok(phase.probe_longitudinal_force(0.002)[2]))
                })
                .unwrap();
                assert_eq!(force, f64::from(2000. * out.scale));
                out
            };
            let enabled = duration > 0.;
            let boosted = if enabled { multiplier } else { 1. };
            assert_eq!(advance(&mut world, 3900, 0., false), Output::default());
            assert_eq!(advance(&mut world, 4000, 10., false).charging, enabled);
            assert_eq!(advance(&mut world, 6500, 10., false).scale, 1.);
            assert_eq!(advance(&mut world, 6501, 10., false).scale, boosted);
            assert_eq!(
                advance(&mut world, 8501, 10., false),
                Output {
                    hud_active: enabled,
                    scale: boosted,
                    ..Output::default()
                }
            );
            assert_eq!(
                advance(&mut world, 8502, 10., false),
                Output {
                    hud_active: enabled,
                    ..Output::default()
                }
            );
            assert_eq!(advance(&mut world, 8503, 10., false), Output::default());
            assert_eq!(advance(&mut world, 11502, 10., false).charging, enabled);
            assert_eq!(advance(&mut world, 14003, 10., false).scale, boosted);
            assert_eq!(advance(&mut world, 14004, 10., true), Output::default());
            assert_eq!(
                core::buffer_in_world(&mut world, 1, 0, 0, peer_driving::DRAFT_SCALE, 1, None)
                    .unwrap(),
                [1.]
            );
        }
    }
}
