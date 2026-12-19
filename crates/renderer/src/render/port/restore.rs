//! CPU-only restoration recipes for the existing native composition Port.
//!
//! Capture while the old context is lost, then drop the Port and every old
//! device-bound object before creating/configuring the replacement context.
//! Recipes keep no Buffer, Texture, View, Sampler, BindGroup or Pipeline handle.
//! Rebuild uses the same Port constructors once per physical source and keeps
//! shared texture aliases attached to the one freshly prepared GPU allocation.
use super::*;

type ProgramRecipe = (String, String, u32, Vec<u32>, u32, Vec<u32>);

struct MeshRecipe {
    values: Vec<f32>,
    indices: Vec<u32>,
    stride: usize,
}

struct ImageRecipe {
    restore: Arc<Mutex<ImageRestore>>,
    alias_sampler: Option<[u32; 4]>,
    size: [u32; 2],
}

pub(crate) struct RestoreRecipe {
    programs: BTreeMap<u32, ProgramRecipe>,
    meshes: BTreeMap<u32, MeshRecipe>,
    images: BTreeMap<u32, ImageRecipe>,
    next: u32,
    counters: [f64; 8],
    builtins: [Option<(u32, u32)>; 2],
}

impl RestoreRecipe {
    pub(crate) fn images_released(&self, images: &[u32]) -> bool {
        images.iter().all(|id| !self.images.contains_key(id))
    }

    /// While the device is retired this recipe is the only Port resource owner.
    /// A view may leave before replacement succeeds; remove its retained source
    /// now so a later retry cannot resurrect that released host handle. Shared
    /// image bytes remain alive only while another recipe alias still owns them.
    pub(crate) fn remove(&mut self, kind: u32, id: u32) -> Result<(), String> {
        match kind {
            0 => {
                self.programs.remove(&id);
            }
            1 => {
                self.meshes.remove(&id);
            }
            2 => {
                self.images.remove(&id);
            }
            _ => return Err("M4 resource kind".into()),
        }
        Ok(())
    }

    pub(crate) fn capture(port: Port) -> Self {
        Self {
            programs: port
                .programs
                .into_iter()
                .map(|(id, program)| (id, program.restore))
                .collect(),
            meshes: port
                .meshes
                .into_iter()
                .map(|(id, mesh)| {
                    (
                        id,
                        MeshRecipe {
                            values: mesh.values,
                            indices: mesh.indices,
                            stride: mesh.stride,
                        },
                    )
                })
                .collect(),
            images: port
                .images
                .into_iter()
                .map(|(id, image)| {
                    (
                        id,
                        ImageRecipe {
                            restore: image.restore,
                            alias_sampler: image.alias_sampler,
                            size: image.size,
                        },
                    )
                })
                .collect(),
            next: port.next,
            counters: port.counters,
            builtins: port.builtins,
        }
    }

    pub(crate) fn rebuild(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
    ) -> Result<Port, String> {
        let mut restored = Port::new(device, format);
        for (&id, program) in &self.programs {
            let (vertex, fragment, bytes, attributes, samplers, fields) = program;
            restored.next = id;
            restored.program(
                device, vertex, fragment, *bytes, attributes, *samplers, fields,
            )?;
        }
        for (&id, mesh) in &self.meshes {
            restored.next = id;
            restored.geometry(device, &mesh.values, &mesh.indices, mesh.stride as u32)?;
        }
        let mut shared = BTreeMap::new();
        for (&id, image) in &self.images {
            // These identities are retained CPU recipe allocations, not stale
            // GL names, numeric host handles or prepared-object addresses.
            let key = Arc::as_ptr(&image.restore) as usize;
            if let Some(&source) = shared.get(&key) {
                let flags = image
                    .alias_sampler
                    .ok_or("M4 texture alias restoration has no sampler override")?;
                let original: &Image = &restored.images[&source];
                restored.images.insert(
                    id,
                    Image {
                        restore: image.restore.clone(),
                        alias_sampler: image.alias_sampler,
                        present_group: OnceLock::new(),
                        texture: original.texture.clone(),
                        view: original.view.clone(),
                        sampler: sampler(device, &flags),
                        depth: None,
                        world_depth: None,
                        target: false,
                        size: image.size,
                    },
                );
            } else {
                restored.next = id;
                match &*image
                    .restore
                    .lock()
                    .map_err(|_| "M4 texture restoration recipe is poisoned")?
                {
                    ImageRestore::Raw {
                        size,
                        flags,
                        rgba,
                        target,
                    } => {
                        restored.image(device, queue, size[0], size[1], flags, rgba, *target)?;
                    }
                    ImageRestore::Encoded {
                        layout,
                        bytes,
                        flip,
                        srgb,
                        base_rgba,
                    } => {
                        restored.encoded_image(
                            device,
                            queue,
                            layout,
                            bytes,
                            *flip,
                            *srgb,
                            base_rgba.as_deref(),
                        )?;
                    }
                }
                let value = restored
                    .images
                    .get_mut(&id)
                    .ok_or("M4 texture restoration changed a retained host handle")?;
                value.restore = image.restore.clone();
                value.alias_sampler = image.alias_sampler;
                if let Some(flags) = image.alias_sampler {
                    // The source owner can already have been released. The
                    // first remaining alias uploads its shared CPU bytes once,
                    // keeps its sampler policy, and remains a non-target alias.
                    value.sampler = sampler(device, &flags);
                    value.present_group.take();
                    value.depth = None;
                    value.target = false;
                }
                shared.insert(key, id);
            }
        }
        restored.next = self.next;
        restored.counters = self.counters;
        restored.builtins = self.builtins;
        Ok(restored)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn empty_recipe() -> RestoreRecipe {
        RestoreRecipe {
            programs: BTreeMap::new(),
            meshes: BTreeMap::new(),
            images: BTreeMap::new(),
            next: 9,
            counters: [0.; 8],
            builtins: [None; 2],
        }
    }

    #[test]
    fn leave_while_lost_releases_only_the_last_shared_source_and_does_not_reuse_ids() {
        let mut recipe = empty_recipe();
        let source = Arc::new(Mutex::new(ImageRestore::Raw {
            size: [1, 1],
            flags: vec![1001, 1001, 1006, 1006],
            rgba: vec![11, 22, 33, 255],
            target: false,
        }));
        let weak = Arc::downgrade(&source);
        recipe.images.insert(
            3,
            ImageRecipe {
                restore: source.clone(),
                alias_sampler: None,
                size: [1, 1],
            },
        );
        recipe.images.insert(
            7,
            ImageRecipe {
                restore: source,
                alias_sampler: Some([1000, 1000, 1003, 1003]),
                size: [1, 1],
            },
        );
        recipe.remove(2, 3).unwrap();
        recipe.remove(2, 3).unwrap(); // repeated leave must not remove the alias
        assert_eq!(weak.strong_count(), 1);
        assert_eq!(recipe.images.keys().copied().collect::<Vec<_>>(), [7]);
        assert_eq!(recipe.images[&7].alias_sampler, Some([1000, 1000, 1003, 1003]));
        assert_eq!(recipe.next, 9); // no old numeric identity can be allocated again
        recipe.remove(2, 7).unwrap();
        assert!(weak.upgrade().is_none());
        assert!(recipe.images.is_empty());
        assert_eq!(recipe.next, 9);
    }

    #[test]
    fn invalid_release_kind_preserves_the_complete_restore_recipe() {
        let mut recipe = empty_recipe();
        recipe.meshes.insert(
            4,
            MeshRecipe {
                values: vec![1., 2., 3.],
                indices: vec![0, 0, 0],
                stride: 3,
            },
        );
        assert_eq!(recipe.remove(3, 4), Err("M4 resource kind".into()));
        assert!(recipe.meshes.contains_key(&4));
        recipe.remove(1, 4).unwrap();
        recipe.remove(1, 4).unwrap();
        assert!(recipe.meshes.is_empty());
    }
}
