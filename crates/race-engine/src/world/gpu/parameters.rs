//! Exact camera/object/material banks for the existing 128-word shader rows.
//! Only storage and bindings change; no numerical expressions are recomputed.
use bevy::platform::hash::FixedHasher;
use std::{hash::BuildHasher, num::NonZeroU64, ops::Range};

const ROW_WORDS: usize = 128;
const STRIDE_WORDS: usize = 64;
const STRIDE_BYTES: usize = STRIDE_WORDS * 4;

#[derive(Default)]
struct ParameterPlan {
    words: [Vec<u32>; 3],
    offsets: Vec<[u32; 3]>,
    cameras: BankIndex,
    objects: BankIndex,
    materials: BankIndex,
    object_offsets: Vec<u32>,
}

// Only store indices into the packed output. No second copy of each 256-byte key.
#[derive(Default)]
struct BankIndex(Vec<u32>);
impl BankIndex {
    fn reset(&mut self, rows: usize) {
        self.0.clear();
        self.0.resize((rows * 2).next_power_of_two(), u32::MAX);
    }
}

// At most one new row per draw. The table stays at most half full.
// Hash collisions always compare every word, including NaNs and signed zero.
fn intern<const N: usize>(index: &mut BankIndex, words: &mut Vec<u32>, key: [u32; N]) -> u32 {
    let mask = index.0.len() - 1;
    let mut slot = FixedHasher.hash_one(key) as usize & mask;
    loop {
        let offset = index.0[slot];
        if offset == u32::MAX {
            let offset = (words.len() * 4) as u32;
            index.0[slot] = offset;
            words.extend_from_slice(&key);
            words.resize(words.len() + STRIDE_WORDS - N, 0);
            return offset;
        }
        let start = offset as usize / 4;
        if words[start..start + N] == key {
            return offset;
        }
        slot = (slot + 1) & mask;
    }
}

impl ParameterPlan {
    fn stage(&mut self, expanded: &[f32], capacity: usize) -> Result<(), &'static str> {
        if expanded.len() % ROW_WORDS != 0 || expanded.len() / ROW_WORDS > capacity {
            return Err("World parameter row capacity");
        }
        self.pack(
            expanded,
            cfg!(all(feature = "desktop", not(target_arch = "wasm32")))
                && expanded.len() / ROW_WORDS >= 16384,
        );
        Ok(())
    }

    fn pack(&mut self, expanded: &[f32], parallel: bool) {
        let [camera_words, object_words, material_words] = &mut self.words;
        camera_words.clear();
        object_words.clear();
        material_words.clear();
        self.offsets.clear();
        self.cameras.reset(expanded.len() / ROW_WORDS);
        self.objects.reset(expanded.len() / ROW_WORDS);
        self.materials.reset(expanded.len() / ROW_WORDS);
        let mut object = |row: &[f32]| {
            let key: [u32; 48] =
                std::array::from_fn(|i| row[if i < 16 { 16 + i } else { 48 + i }].to_bits());
            intern(&mut self.objects, object_words, key)
        };
        let mut rest = |row: &[f32], offset| {
            let camera: [u32; 16] = std::array::from_fn(|i| row[i].to_bits());
            let material: [u32; 64] =
                std::array::from_fn(|i| row[if i < 32 { 32 + i } else { 64 + i }].to_bits());
            self.offsets.push([
                intern(&mut self.cameras, camera_words, camera),
                offset,
                intern(&mut self.materials, material_words, material),
            ]);
        };
        // Only independent CPU packing can overlap. All validation, queue writes
        // and publication remain ordered on the render thread.
        if parallel {
            self.object_offsets.clear();
            let done = std::thread::scope(|scope| {
                let Ok(worker) = std::thread::Builder::new().spawn_scoped(scope, || {
                    self.object_offsets
                        .extend(expanded.chunks_exact(ROW_WORDS).map(&mut object));
                }) else {
                    return false;
                };
                for row in expanded.chunks_exact(ROW_WORDS) {
                    rest(row, 0);
                }
                worker.join().unwrap();
                true
            });
            if done {
                for (row, &offset) in self.offsets.iter_mut().zip(&self.object_offsets) {
                    row[1] = offset;
                }
                return;
            }
        }
        for row in expanded.chunks_exact(ROW_WORDS) {
            rest(row, object(row));
        }
    }
}

#[derive(Default)]
struct AcceptedBank {
    words: Vec<u32>,
    current: bool,
}
impl AcceptedBank {
    fn upload_range(&self, next: &[u32]) -> Option<Range<usize>> {
        if next.is_empty() {
            return None;
        }
        if !self.current || self.words.len() != next.len() {
            return Some(0..next.len());
        }
        let first = self
            .words
            .iter()
            .zip(next)
            .position(|(old, new)| old != new)?;
        let last = self
            .words
            .iter()
            .zip(next)
            .rposition(|(old, new)| old != new)
            .unwrap()
            + 1;
        Some(first..last)
    }
    #[cfg(test)]
    fn accept(&mut self, next: &[u32]) {
        self.words.clear();
        self.words.extend_from_slice(next);
        self.current = true;
    }
}

pub(super) struct ParameterUploadStats {
    /// Actual upload bytes, including any unchanged gaps and row padding.
    #[cfg(feature = "diagnostics")]
    pub uploaded_bytes: [usize; 3],
}
pub(super) struct UniformBanks {
    buffers: [wgpu::Buffer; 3],
    group: bevy::render::render_resource::BindGroup,
    capacity: usize,
    pending: ParameterPlan,
    accepted: [AcceptedBank; 3],
    accepted_offsets: Vec<[u32; 3]>,
}
impl UniformBanks {
    pub(super) fn stats(&self) -> serde_json::Value {
        serde_json::json!({"schema":1,"drawRows":self.accepted_offsets.len(),
            "bankRows":self.accepted.each_ref().map(|bank| bank.words.len()/STRIDE_WORDS),
            "strideBytes":STRIDE_BYTES,"bindingBytes":[64,192,256],
            "scope":"Accepted exact-bit camera/object/material rows; not frame timings."})
    }
    pub(super) fn new(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        draw_capacity: usize,
    ) -> Self {
        let capacity = draw_capacity.max(1);
        let bytes = capacity
            .checked_mul(STRIDE_BYTES)
            .expect("Validated world draw capacity");
        assert!(
            bytes <= u32::MAX as usize,
            "Validated world uniform offsets"
        );
        let labels = [
            "world camera bank",
            "world object bank",
            "world material bank",
        ];
        let buffers = std::array::from_fn(|i| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(labels[i]),
                size: bytes as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        });
        let sizes = [64, 192, 256];
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("world camera/object/material banks"),
            layout,
            entries: &std::array::from_fn::<_, 3, _>(|i| wgpu::BindGroupEntry {
                binding: i as u32,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: &buffers[i],
                    offset: 0,
                    size: NonZeroU64::new(sizes[i]),
                }),
            }),
        });
        Self {
            buffers,
            group: group.into(),
            capacity,
            pending: ParameterPlan::default(),
            accepted: std::array::from_fn(|_| AcceptedBank::default()),
            accepted_offsets: Vec::new(),
        }
    }
    pub(super) fn group(&self) -> &bevy::render::render_resource::BindGroup {
        &self.group
    }
    /// Invoke only after the original full row expansion and ordered geometry
    /// validation succeeded. Mapping publication follows all ordered uploads.
    pub(super) fn stage_and_upload(
        &mut self,
        #[cfg(not(target_os = "macos"))] queue: &wgpu::Queue,
        #[cfg(target_os = "macos")] queue: &mut super::uploads::Writer<'_>,
        expanded_rows: &[f32],
        unchanged: bool,
    ) -> Result<ParameterUploadStats, &'static str> {
        if unchanged {
            debug_assert_eq!(expanded_rows.len(), self.accepted_offsets.len() * ROW_WORDS);
            #[cfg(feature = "diagnostics")]
            for (i, bank) in self.accepted.iter().enumerate() {
                crate::diagnostics::parameter_bank(
                    i,
                    self.accepted_offsets.len(),
                    bank.words.len() / STRIDE_WORDS,
                    0,
                );
            }
            return Ok(ParameterUploadStats {
                #[cfg(feature = "diagnostics")]
                uploaded_bytes: [0; 3],
            });
        }
        {
            #[cfg(feature = "diagnostics")]
            let _trace = crate::diagnostics::span(33);
            self.pending.stage(expanded_rows, self.capacity)?;
        }
        let ranges: [Option<Range<usize>>; 3] = {
            #[cfg(feature = "diagnostics")]
            let _trace = crate::diagnostics::span(34);
            std::array::from_fn(|i| self.accepted[i].upload_range(&self.pending.words[i]))
        };
        #[cfg(feature = "diagnostics")]
        let mut uploaded_bytes = [0; 3];
        {
            #[cfg(feature = "diagnostics")]
            let _trace = crate::diagnostics::span(35);
            for (i, range) in ranges.into_iter().enumerate() {
                if let Some(range) = range {
                    #[cfg(feature = "diagnostics")]
                    {
                        uploaded_bytes[i] = range.len() * 4;
                    }
                    queue.write_buffer(
                        &self.buffers[i],
                        (range.start * 4) as u64,
                        bytemuck::cast_slice(&self.pending.words[i][range]),
                    );
                }
            }
        }
        {
            #[cfg(feature = "diagnostics")]
            let _trace = crate::diagnostics::span(36);
            for i in 0..3 {
                std::mem::swap(&mut self.accepted[i].words, &mut self.pending.words[i]);
                self.accepted[i].current = true;
            }
            std::mem::swap(&mut self.accepted_offsets, &mut self.pending.offsets);
        }
        #[cfg(feature = "diagnostics")]
        for i in 0..3 {
            crate::diagnostics::parameter_bank(
                i,
                expanded_rows.len() / ROW_WORDS,
                self.accepted[i].words.len() / STRIDE_WORDS,
                uploaded_bytes[i],
            );
        }
        Ok(ParameterUploadStats {
            #[cfg(feature = "diagnostics")]
            uploaded_bytes,
        })
    }
    pub(super) fn draw_offsets(&self, dense_slot: usize) -> [u32; 3] {
        self.accepted_offsets[dense_slot]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reconstruct(plan: &ParameterPlan, draw: usize) -> [u32; ROW_WORDS] {
        let [camera, object, material] = plan.offsets[draw].map(|offset| offset as usize / 4);
        let mut out = [0; ROW_WORDS];
        out[..16].copy_from_slice(&plan.words[0][camera..camera + 16]);
        out[16..32].copy_from_slice(&plan.words[1][object..object + 16]);
        out[32..64].copy_from_slice(&plan.words[2][material..material + 32]);
        out[64..96].copy_from_slice(&plan.words[1][object + 16..object + 48]);
        out[96..].copy_from_slice(&plan.words[2][material + 32..material + 64]);
        out
    }
    fn row(seed: u32) -> [f32; ROW_WORDS] {
        std::array::from_fn(|i| f32::from_bits(seed.wrapping_add(i as u32 * 0x1001)))
    }
    #[test]
    fn every_word_roundtrips_without_arithmetic_or_payload_loss() {
        let mut rows = vec![];
        for seed in [0, 0x80000000, 0x7fc00041, 0xff800000, 0x3f800000] {
            rows.extend_from_slice(&row(seed));
        }
        let mut plan = ParameterPlan::default();
        plan.stage(&rows, 5).unwrap();
        for (i, expected) in rows.chunks_exact(ROW_WORDS).enumerate() {
            assert_eq!(
                reconstruct(&plan, i),
                std::array::from_fn(|j| expected[j].to_bits())
            );
        }
        assert!(plan
            .offsets
            .iter()
            .flatten()
            .all(|offset| *offset % 256 == 0));
    }
    #[test]
    fn only_equal_bits_share_and_each_draw_keeps_its_projection() {
        let first = row(0x3f000000);
        let mut other = first;
        other[16] = 47.;
        let mut signed = first;
        signed[0] = -0.;
        let mut positive = signed;
        positive[0] = 0.;
        let mut material = first;
        material[49] = f32::from_bits(0x7fc00042);
        let mut rows = vec![];
        for r in [first, other, signed, positive, material] {
            rows.extend_from_slice(&r);
        }
        let mut plan = ParameterPlan::default();
        plan.stage(&rows, 5).unwrap();
        assert_eq!(plan.offsets[0], [0, 0, 0]);
        assert_eq!(plan.offsets[1], [0, 256, 0]);
        assert_eq!(plan.offsets[2], [256, 0, 0]);
        assert_eq!(plan.offsets[3], [512, 0, 0]);
        assert_eq!(plan.offsets[4], [0, 0, 256]);
        for (i, r) in rows.chunks_exact(ROW_WORDS).enumerate() {
            assert_eq!(
                reconstruct(&plan, i),
                std::array::from_fn(|j| r[j].to_bits())
            );
        }
    }
    #[test]
    fn inherited_uv_and_alpha_words_are_material_data_not_recomputed() {
        let first = row(0x3f000000);
        let mut inherited = row(0x40000000);
        inherited[36..41].copy_from_slice(&first[36..41]);
        inherited[49] = first[49];
        let rows = [first.as_slice(), inherited.as_slice()].concat();
        let mut plan = ParameterPlan::default();
        plan.stage(&rows, 2).unwrap();
        let got = reconstruct(&plan, 1);
        for i in (36..41).chain([49]) {
            assert_eq!(got[i], first[i].to_bits());
        }
        assert_eq!(got, inherited.map(f32::to_bits));
    }
    #[test]
    fn shrink_zero_regrowth_and_unaccepted_attempt_keep_gpu_prefix_correct() {
        let mut accepted = AcceptedBank::default();
        let mut gpu = [0; 128];
        let full = vec![7; 128];
        let small = vec![0; 64];
        let zero_tail = vec![0; 128];
        for next in [&full[..], &small[..], &[][..], &zero_tail[..]] {
            if let Some(range) = accepted.upload_range(next) {
                gpu[range.clone()].copy_from_slice(&next[range]);
            }
            accepted.accept(next);
            assert_eq!(&gpu[..next.len()], next);
        }
        let mut failed = zero_tail.clone();
        failed[10] = 13;
        assert_eq!(accepted.upload_range(&failed), Some(10..11));
        // An unaccepted upload attempt must not advance the CPU GPU shadow.
        assert_eq!(accepted.upload_range(&failed), Some(10..11));
        assert_eq!(accepted.upload_range(&zero_tail), None);
        accepted.accept(&failed);
        assert_eq!(accepted.upload_range(&zero_tail), Some(10..11));
    }
    #[test]
    fn invalid_rows_leave_previous_mapping_intact_and_new_generation_republishes() {
        let rows = row(0x3f000000);
        let mut plan = ParameterPlan::default();
        plan.stage(&rows, 1).unwrap();
        let old_words = plan.words.clone();
        let old_offsets = plan.offsets.clone();
        assert!(plan.stage(&rows[..127], 1).is_err());
        assert!(plan
            .stage(&[rows.as_slice(), rows.as_slice()].concat(), 1)
            .is_err());
        assert_eq!(plan.words, old_words);
        assert_eq!(plan.offsets, old_offsets);
        for words in &old_words {
            let fresh = AcceptedBank::default();
            assert_eq!(fresh.upload_range(words), Some(0..words.len()));
        }
    }

    #[test]
    fn collisions_never_alias_and_reset_forgets_old_offsets() {
        let mut index = BankIndex::default();
        index.reset(2);
        let mut words = Vec::new();
        let first = [0u32; 16];
        let bucket = |key| FixedHasher.hash_one(key) & 3;
        let second = (1..)
            .map(|i| [i; 16])
            .find(|&k| bucket(k) == bucket(first))
            .unwrap();
        assert_eq!(intern(&mut index, &mut words, first), 0);
        assert_eq!(intern(&mut index, &mut words, second), 256);
        assert_eq!(intern(&mut index, &mut words, second), 256);
        assert_eq!(intern(&mut index, &mut words, first), 0);
        index.reset(2);
        words.clear();
        assert_eq!(intern(&mut index, &mut words, second), 0);
        assert_eq!(intern(&mut index, &mut words, first), 256);
    }

    #[test]
    fn parallel_and_serial_packing_are_bit_identical_across_resizes() {
        let mut serial = ParameterPlan::default();
        let mut parallel = ParameterPlan::default();
        for n in [16385, 0, 13, 1024] {
            let rows: Vec<_> = (0..n).flat_map(|i| row(0x7fc00000 + i % 911)).collect();
            serial.pack(&rows, false);
            parallel.pack(&rows, true);
            assert_eq!(serial.words, parallel.words);
            assert_eq!(serial.offsets, parallel.offsets);
            for (i, values) in rows.chunks_exact(ROW_WORDS).enumerate() {
                assert_eq!(
                    reconstruct(&parallel, i),
                    std::array::from_fn(|j| values[j].to_bits())
                );
                assert_eq!(serial.offsets[i], [(i as u32 % 911) * 256; 3]);
            }
        }
    }
}
