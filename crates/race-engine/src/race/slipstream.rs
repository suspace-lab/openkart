//! Read only the draft results attached to this race. No independent mode,
//! timers or simulation handles are created for graphics and audio.
use crate::{
    race_lifecycle::{self, DriverParams},
    RuntimeError, RuntimeErrorExt,
};
use bevy::prelude::*;
use openkart_rules::slipstream::Output;
use std::collections::BTreeMap;

#[derive(Component, Default)]
pub(crate) struct Presentation {
    pub local: Output,
    pub peers: BTreeMap<String, Output>,
}

fn flags(out: &Output) -> (bool, bool) {
    (out.charging, out.hud_active)
}

pub(crate) fn audio_draft(world: &World, session: u32, race: u32) -> (bool, bool) {
    race_lifecycle::race_entity(world, session, race)
        .and_then(|entity| world.get::<Presentation>(entity))
        .map(|p| flags(&p.local))
        .unwrap_or_default()
}

impl DriverParams<'_, '_> {
    pub(crate) fn draft_flags(
        &self,
        session: u32,
        subject: Option<&str>,
        local: bool,
    ) -> Result<(bool, bool), RuntimeError> {
        let mut matches = self.drafts.iter().filter_map(|(id, p)| {
            if id.session != session {
                return None;
            }
            if local {
                Some(&p.local)
            } else {
                p.peers.get(subject?)
            }
        });
        let first = matches.next().map(flags).unwrap_or_default();
        if matches.next().is_some() {
            return Err(RuntimeError::message("Ambiguous draft presentation owner"));
        }
        Ok(first)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::ecs::system::SystemState;
    use openkart_rules::slipstream::{Follower, Slipstream, Trail};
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

    #[test]
    fn draft_inputs_match_session_race_and_subject() {
        let mut world = World::new();
        world.init_resource::<crate::simulation::Owner>();
        world.init_resource::<race_lifecycle::Sessions>();
        let session = crate::simulation::begin(&mut world).unwrap();
        let race = race_lifecycle::create(&mut world, session, &[], true).unwrap();
        let entity = race_lifecycle::race_entity(&world, session, race).unwrap();
        assert_eq!(audio_draft(&world, session, race), (false, false));
        world.entity_mut(entity).insert(Presentation {
            local: Output {
                charging: true,
                ..Output::default()
            },
            peers: BTreeMap::from([(
                "peer".into(),
                Output {
                    hud_active: true,
                    ..Output::default()
                },
            )]),
        });
        assert_eq!(audio_draft(&world, session, race), (true, false));
        assert_eq!(audio_draft(&world, session, race + 1), (false, false));
        assert_eq!(audio_draft(&world, session + 1, race), (false, false));
        let mut state = SystemState::<DriverParams>::new(&mut world);
        let drivers = state.get_mut(&mut world);
        assert_eq!(
            drivers.draft_flags(session, None, true).unwrap(),
            (true, false)
        );
        assert_eq!(
            drivers.draft_flags(session, Some("peer"), false).unwrap(),
            (false, true)
        );
        assert_eq!(
            drivers.draft_flags(session, Some("other"), false).unwrap(),
            (false, false)
        );
        assert_eq!(
            drivers.draft_flags(session, None, false).unwrap(),
            (false, false)
        );
        assert_eq!(
            drivers
                .draft_flags(session + 1, Some("peer"), false)
                .unwrap(),
            (false, false)
        );
        race_lifecycle::clear(&mut world);
        assert_eq!(audio_draft(&world, session, race), (false, false));
        assert!(world.get::<Presentation>(entity).is_none());
    }
}
