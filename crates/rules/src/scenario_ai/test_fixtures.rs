use super::*;
use bevy_ecs::world::World;
use serde_json::json;

pub(super) fn setup(world: &mut World) -> ScenarioFleet {
    setup_route(world, false)
}
pub fn prepare_course(world: &mut World, tagged: bool) {
    core::in_world(world, || {
        core::prepare();
        assert_eq!(core::batch(&[1], &[1., 4.]).unwrap(), vec![0.]);
        core::buffer(
            0,
            0,
            0,
            0,
            12,
            Some(&[-100., 0., -100., 0., 0., 100., 100., 0., -100., 0., 1., 0.]),
        )
        .unwrap();
        assert_eq!(core::batch(&[43], &[]).unwrap(), vec![0.]);
        assert_eq!(core::batch(&[46], &[1., 1., 0.]).unwrap(), vec![0.]);
        if tagged {
            assert_eq!(
                core::batch(&[51], &[2., 4., 1., 2., 0., 0.]).unwrap(),
                vec![0.]
            );
            core::buffer(
                3,
                0,
                0,
                0,
                16,
                Some(&[
                    100., 0., 2., 0., 1., 0., 0., 0., 100., 2., 2., 1., 0., 1., 1., 2.,
                ]),
            )
            .unwrap();
            core::buffer(
                3,
                1,
                0,
                0,
                36,
                Some(&[
                    0., 0., 0., 0., 0., 1., 0., 1., 0., 0., 0., 100., 0., 0., 1., 0., 1., 0., 0.,
                    0., 100., 0., 0., 1., 0., 1., 0., 0., 0., 200., 0., 0., 1., 0., 1., 0.,
                ]),
            )
            .unwrap();
            core::buffer(
                3,
                2,
                0,
                0,
                22,
                Some(&[
                    -10., -10., 100., 10., -10., 100., 10., 10., 100., -10., -10., 100., 10., 10.,
                    100., -10., 10., 100., 0., 0., 1., 0.,
                ]),
            )
            .unwrap();
            core::buffer(3, 3, 0, 0, 4, Some(&[1., 0., 0., 0.])).unwrap();
            assert_eq!(core::batch(&[57], &[]).unwrap(), vec![0.]);
        } else {
            assert_eq!(
                core::batch(&[51], &[1., 2., 0., 0., 0., 0.]).unwrap(),
                vec![0.]
            );
            core::buffer(3, 0, 0, 0, 8, Some(&[100., 0., 2., 0., 0., 0., 0., 0.])).unwrap();
            core::buffer(
                3,
                1,
                0,
                0,
                18,
                Some(&[
                    0., 0., 0., 0., 0., 1., 0., 1., 0., 0., 0., 100., 0., 0., 1., 0., 1., 0.,
                ]),
            )
            .unwrap();
        }
        core::buffer(2, 1, 0, 0, 4, Some(&[0., 0., 1., 0.])).unwrap();
        core::buffer(2, 0, 0, 40, 1, Some(&[1.])).unwrap();
        core::buffer(
            2,
            2,
            0,
            0,
            12,
            Some(&[0., 0., 0., 0., 0., 0., 0., 0., 0., 1., 0., 0.]),
        )
        .unwrap();
        core::route::initialize(0, [0., 1., 0.]).unwrap();
    });
}

pub(super) fn setup_route(world: &mut World, tagged: bool) -> ScenarioFleet {
    prepare_course(world, tagged);
    core::in_world(world, || {
        let config:Configuration=serde_json::from_value(json!({"drivers":[{"speed":10.,"accel":2.,"startTick":0,"mass":100.,"halfWidth":0.7,"halfLength":1.4}],"totalLaps":2,"start":{"position":{"x":0.,"y":0.,"z":0.},"forward":{"x":0.,"y":0.,"z":1.},"up":{"x":0.,"y":1.,"z":0.}},"surfaces":if tagged{vec!["","event:swaterbomb"]}else{vec![""]},"roadSurfaces":[""]})).unwrap();
        let mut fleet = ScenarioFleet::new(config).unwrap();
        fleet.initialize().unwrap();
        fleet
    })
}
pub fn license_trap_fixture(world: &mut World, tag: &str) -> ScenarioFleet {
    let mut seed = setup(world);
    core::in_world(world, || {
        let mut config = (*seed.config).clone();
        config.exam = "42".into();
        config.surfaces.push(tag.into());
        core::buffer(3, 0, 0, 7, 1, Some(&[2.])).unwrap();
        let mut enemy = config.drivers[0].clone();
        enemy.team = 1;
        config.drivers.extend([enemy.clone(), enemy]);
        seed.reset().unwrap();
        let mut fleet = ScenarioFleet::new(config).unwrap();
        fleet.initialize().unwrap();
        fleet
    })
}
