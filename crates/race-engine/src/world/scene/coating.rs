//! Resident coating windows read the same ProcessFX clock and atlas owners.
use super::*;
use bevy::ecs::system::SystemParam;
#[derive(SystemParam)]
pub(crate) struct CoatingPreparation<'w, 's> {
    index: Res<'w, Handles>,
    models: Query<
        'w,
        's,
        (
            &'static Model,
            &'static SceneAssets,
            &'static mut SceneInstance,
            &'static ViewPacket,
        ),
    >,
    effects: Option<ResMut<'w, crate::process_fx::FxOwners>>,
    publications: ResMut<'w, crate::gpu_publication::Queue>,
}
impl CoatingPreparation<'_, '_> {
    pub(crate) fn prepare(&mut self, view: u32, time: f64) -> Result<(), RuntimeError> {
        let entity = *self
            .index
            .models
            .get(&view)
            .ok_or_else(|| error("Stale coating view"))?;
        let (identity, assets, mut instance, packet) = self
            .models
            .get_mut(entity)
            .map_err(|_| error("Stale coating view"))?;
        let bindings = instance
            .materials
            .iter()
            .filter_map(|material| {
                material.coating.as_ref().filter(|c| c[7] != 0.).map(|c| {
                    (
                        c[7] as u32,
                        c[8] as u32,
                        c[12] as u32,
                        material.values[27] as usize,
                    )
                })
            })
            .collect::<Vec<_>>();
        if bindings.is_empty() {
            return Ok(());
        }
        self.publications.mark(
            entity,
            ModelRef {
                session: identity.session,
                assets,
                instance: &instance,
                view: packet,
            }
            .preparation_domains(),
        );
        let effects = self
            .effects
            .as_mut()
            .ok_or_else(|| error("Process FX owner disposed"))?;
        let clocks = bindings
            .iter()
            .map(|row| row.0)
            .collect::<std::collections::BTreeSet<_>>();
        let fresh = clocks
            .difference(&instance.coating_clocks)
            .copied()
            .collect::<Vec<_>>();
        let mut acquired = vec![];
        for clock in fresh {
            if let Err(failure) = effects.bind_coating_draw(clock) {
                for owner in acquired {
                    let _ = effects.unbind_coating_draw(owner);
                }
                return Err(failure);
            }
            acquired.push(clock);
        }
        instance.coating_clocks.extend(acquired);
        for clock in clocks {
            let leases = bindings
                .iter()
                .filter(|row| row.0 == clock)
                .map(|row| row.1)
                .collect::<Vec<_>>();
            let frames = effects.coating_frame(clock, time, &leases)?;
            for &(_, lease, source, id) in bindings.iter().filter(|row| row.0 == clock) {
                let frame = frames
                    .iter()
                    .find(|frame| frame.index == lease)
                    .ok_or_else(|| error("Coating atlas lease missing"))?;
                let changed = instance.dynamic_textures.get(&id) != Some(&frame.revision);
                let texture = instance
                    .texture_mut(assets, id)
                    .ok_or_else(|| error("Coating texture resource missing"))?;
                if texture.borrowed_target.is_some()
                    || texture.layout.len() < 4
                    || frame.source_index != source
                    || frame.width != 128
                    || ![128, 256].contains(&frame.height)
                    || texture.layout[0] != 0
                    || texture.layout[1] != frame.width
                    || texture.layout[2] != frame.height
                    || texture.layout[3] != 1
                    || texture.data.len() != frame.bytes.len()
                {
                    return Err(error("Coating atlas texture schema"));
                }
                if changed {
                    texture.data.copy_from_slice(&frame.bytes);
                    instance.dynamic_textures.insert(id, frame.revision);
                }
            }
        }
        Ok(())
    }
}
// Optimization note (coating-window-upload): copy only changed resident window bytes
// into the existing GPU texture, preserving index255's untouched lower rows.
// Atlas UV remapping would change repeat/filter boundaries; gain NOT_MEASURED,
// require shared clocks/leases, initial windows, wrap and image/CPU/GPU A/B.
