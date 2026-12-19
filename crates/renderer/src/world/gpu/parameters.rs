//! Exact camera/object/material banks for the existing 128-word shader rows.
//! Only storage and bindings change; no numerical expressions are recomputed.
use std::{collections::BTreeMap, num::NonZeroU64, ops::Range};

const ROW_WORDS: usize = 128;
const STRIDE_WORDS: usize = 64;
const STRIDE_BYTES: usize = STRIDE_WORDS * 4;

#[derive(Default)]
struct ParameterPlan {
    // Padding is always zero; retained GPU tails are never shader-addressable.
    words: [Vec<u32>; 3],
    offsets: Vec<[u32; 3]>,
    cameras: BTreeMap<[u32; 16], u32>,
    objects: BTreeMap<[u32; 48], u32>,
    materials: BTreeMap<[u32; 64], u32>,
}
impl ParameterPlan {
    fn stage(&mut self, expanded: &[f32], capacity: usize) -> Result<(), &'static str> {
        if expanded.len() % ROW_WORDS != 0 || expanded.len() / ROW_WORDS > capacity {
            return Err("World parameter row capacity");
        }
        for words in &mut self.words {
            words.clear();
        }
        self.offsets.clear();
        self.cameras.clear();
        self.objects.clear();
        self.materials.clear();
        for row in expanded.chunks_exact(ROW_WORDS) {
            let camera = std::array::from_fn(|i| row[i].to_bits());
            let camera_offset = if let Some(offset) = self.cameras.get(&camera) {
                *offset
            } else {
                let offset = (self.words[0].len() * 4) as u32;
                self.words[0].extend_from_slice(&camera);
                self.words[0].resize(self.words[0].len() + 48, 0);
                self.cameras.insert(camera, offset);
                offset
            };
            let object =
                std::array::from_fn(|i| row[if i < 16 { 16 + i } else { 48 + i }].to_bits());
            let object_offset = if let Some(offset) = self.objects.get(&object) {
                *offset
            } else {
                let offset = (self.words[1].len() * 4) as u32;
                self.words[1].extend_from_slice(&object);
                self.words[1].resize(self.words[1].len() + 16, 0);
                self.objects.insert(object, offset);
                offset
            };
            let material =
                std::array::from_fn(|i| row[if i < 32 { 32 + i } else { 64 + i }].to_bits());
            let material_offset = if let Some(offset) = self.materials.get(&material) {
                *offset
            } else {
                let offset = (self.words[2].len() * 4) as u32;
                self.words[2].extend_from_slice(&material);
                self.materials.insert(material, offset);
                offset
            };
            self.offsets
                .push([camera_offset, object_offset, material_offset]);
        }
        Ok(())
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
    fn accept(&mut self, next: &[u32]) {
        self.words.clear();
        self.words.extend_from_slice(next);
        self.current = true;
    }
}

pub(super) struct ParameterUploadStats {
    /// Actual queue-write bytes, including any unchanged gaps and row padding.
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
    /// validation succeeded. Mapping publication follows all queue writes.
    pub(super) fn stage_and_upload(
        &mut self,
        queue: &wgpu::Queue,
        expanded_rows: &[f32],
    ) -> Result<ParameterUploadStats, &'static str> {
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
                self.accepted[i].accept(&self.pending.words[i]);
            }
            self.accepted_offsets.clone_from(&self.pending.offsets);
        }
        #[cfg(feature = "diagnostics")]
        for i in 0..3 {
            crate::diagnostics::parameter_bank(
                i,
                expanded_rows.len() / ROW_WORDS,
                self.pending.words[i].len() / STRIDE_WORDS,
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

// Optimization note (world-parameter-bank-packing): exact first-use camera/material
// and object dedup preserve every original bit, including NaN payload and signed zero.
// Dynamic bindings require 256-byte alignment; tightly packed storage buffers,
// retained hash indices, fewer bindings and native SIMD remain
// NOT_MEASURED. Compare real CPU/GPU frames, cold pipeline count, multiple
// projections, inherited materials, all shader kinds, retries and device loss.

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
}
