//! CPU semantics lower into the existing ordered raster contract, once per host frame.
use super::*;
use bevy::render::render_resource::RawBufferVec;
#[derive(Clone)]
pub(super) struct UniformField {
    offset: usize,
    stride: usize,
    count: usize,
    columns: usize,
    rows: usize,
    integer: bool,
}
pub(super) fn fields(layout: &[u32], bytes: usize) -> Result<Vec<UniformField>, String> {
    if layout.len() % 6 != 0 || layout.len() > 4096 * 6 {
        return Err(fail("Uniform layout budget"));
    }
    let mut out = Vec::new();
    let mut end = 0;
    for f in layout.chunks_exact(6) {
        let (offset, stride, count, columns, rows) = (
            f[0] as usize,
            f[1] as usize,
            f[2] as usize,
            f[3] as usize,
            f[4] as usize,
        );
        if offset % 4 != 0
            || offset < end
            || count == 0
            || count > 16384
            || !(1..=4).contains(&columns)
            || !(1..=4).contains(&rows)
            || f[5] > 1
            || (columns > 1 && (columns != rows || f[5] != 0))
        {
            return Err(fail("Uniform field shape"));
        }
        let size = if columns > 1 {
            (columns - 1) * 16 + rows * 4
        } else {
            rows * 4
        };
        if stride < size || stride % 4 != 0 {
            return Err(fail("Uniform field stride"));
        }
        end = offset
            .checked_add((count - 1) * stride + size)
            .ok_or("Uniform field overflow")?;
        if end > bytes {
            return Err(fail("Uniform field range"));
        }
        out.push(UniformField {
            offset,
            stride,
            count,
            columns,
            rows,
            integer: f[5] != 0,
        });
    }
    Ok(out)
}
pub(super) fn numbers(data: &[u8], offset: u32, n: usize) -> Result<Vec<f64>, String> {
    let start = offset as usize;
    let end = start
        .checked_add(n.checked_mul(8).ok_or("Semantic budget")?)
        .ok_or("Semantic budget")?;
    if start % 8 != 0 || end > data.len() {
        return Err(fail("Semantic range"));
    }
    Ok(data[start..end]
        .chunks_exact(8)
        .map(|b| f64::from_le_bytes(b.try_into().unwrap()))
        .collect())
}
fn uniform(bytes: &mut std::borrow::Cow<'_, [u8]>, size: usize) -> Result<usize, String> {
    let start = (bytes.len() + 255) & !255;
    if start + size > MAX_BYTES {
        return Err(fail("Native uniform budget"));
    }
    bytes.to_mut().resize(start + size, 0);
    Ok(start)
}
fn put(bytes: &mut [u8], at: usize, value: f64) {
    bytes[at..at + 4].copy_from_slice(&(value as f32).to_le_bytes());
}
fn int32(value: f64) -> i32 {
    // packed buffer.setInt32's ToInt32 wraps, unlike Rust's saturating float cast.
    if !value.is_finite() || value == 0. {
        0
    } else {
        value.trunc().rem_euclid(4_294_967_296.) as u32 as i32
    }
}
struct Slot(RawBufferVec<u8>);

impl Slot {
    fn new(usage: wgpu::BufferUsages, label: &str) -> Self {
        let mut buffer = RawBufferVec::new(usage | wgpu::BufferUsages::COPY_SRC);
        buffer.set_label(Some(label));
        Self(buffer)
    }

    fn upload(
        &mut self,
        device: &RenderDevice,
        queue: &RenderQueue,
        bytes: &[u8],
    ) -> (Buffer, bool, bool) {
        let grow = self.0.buffer().is_none() || bytes.len() > self.0.capacity();
        if grow {
            self.0
                .reserve(bytes.len().next_power_of_two().max(256), device);
        }
        let write = !bytes.is_empty() && (grow || bytes != self.0.values().as_slice());
        if write {
            self.0.clear();
            self.0.values_mut().extend_from_slice(bytes);
            self.0.write_buffer(device, queue);
        }
        (self.0.buffer().unwrap().clone(), grow, write)
    }
}

pub(super) struct FrameArena {
    bytes: Slot,
    floats: Slot,
    indices: Slot,
    pub(super) groups: BTreeMap<u32, BindGroup>,
}
impl Default for FrameArena {
    fn default() -> Self {
        Self {
            bytes: Slot::new(wgpu::BufferUsages::UNIFORM, "Ordered uniform/upload arena"),
            floats: Slot::new(wgpu::BufferUsages::VERTEX, "Ordered vertex arena"),
            indices: Slot::new(wgpu::BufferUsages::INDEX, "Ordered index arena"),
            groups: BTreeMap::new(),
        }
    }
}
impl FrameArena {
    pub(super) fn upload(
        &mut self,
        device: &RenderDevice,
        queue: &RenderQueue,
        bytes: &[u8],
        floats: &[u8],
        indices: &[u8],
    ) -> ([Buffer; 3], [f64; 2]) {
        let (b, bg, bw) = self.bytes.upload(device, queue, bytes);
        if bg {
            self.groups.clear();
        }
        let (f, fg, fw) = self.floats.upload(device, queue, floats);
        let (i, ig, iw) = self.indices.upload(device, queue, indices);
        (
            [b, f, i],
            [
                (bg as u32 + fg as u32 + ig as u32) as f64,
                (bw as u32 + fw as u32 + iw as u32) as f64,
            ],
        )
    }
    pub(super) fn capacities(&self) -> [f64; 3] {
        [
            self.bytes.0.capacity() as f64,
            self.floats.0.capacity() as f64,
            self.indices.0.capacity() as f64,
        ]
    }
}
impl Port {
    fn builtin(&mut self, device: &wgpu::Device, clear: bool) -> Result<(u32, u32), String> {
        let at = usize::from(clear);
        if let Some(ids) = self.builtins[at] {
            return Ok(ids);
        }
        let (vertex, fragment, attrs, values, indices, samplers, layout): (
            &str,
            &str,
            &[u32],
            &[f32],
            &[u32],
            u32,
            &[u32],
        ) = if clear {
            (
                include_str!("../../frame-clear.vert.glsl"),
                include_str!("../../frame-clear.frag.glsl"),
                &[0, 3],
                &[-1., -1., 0., 3., -1., 0., -1., 3., 0.],
                &[0, 1, 2],
                0,
                &[0, 16, 1, 1, 4, 0, 16, 16, 1, 1, 4, 0],
            )
        } else {
            (
                include_str!("../../frame-blit.vert.glsl"),
                include_str!("../../frame-blit.frag.glsl"),
                &[0, 2, 1, 3],
                &[
                    0., 0., -1., -1., 0., 1., 0., 1., -1., 0., 1., 1., 1., 1., 0., 0., 1., -1., 1.,
                    0.,
                ],
                &[0, 1, 2, 0, 2, 3],
                1,
                &[0, 4, 1, 1, 1, 0, 16, 16, 1, 1, 4, 0],
            )
        };
        let p = self.program(device, vertex, fragment, 32, attrs, samplers, layout)?;
        let g = self.geometry(device, values, indices, if clear { 3 } else { 5 })?;
        self.builtins[at] = Some((p, g));
        Ok((p, g))
    }
    pub(super) fn lower(
        &mut self,
        device: &wgpu::Device,
        rows: &mut [[u32; STRIDE]],
        floats: &mut std::borrow::Cow<'_, [f32]>,
        bytes: &mut std::borrow::Cow<'_, [u8]>,
        semantics: &[u8],
    ) -> Result<[f64; 2], String> {
        let mut counts = [0.; 2];
        for r in rows {
            if r[0] == 20 {
                if r[3..].iter().any(|value| *value != 0) {
                    return Err(fail("Native blur semantic row"));
                }
                self.target(r[1])?;
                r[0] = 13;
                continue;
            }
            let native_draw = r[0] == 15;
            if native_draw {
                if r[6] > 5 || r[12] > 7 || r[34] > 3 || r[33] != 1 {
                    return Err(fail("Native draw raster flags"));
                }
                let p = self
                    .programs
                    .get(&r[2])
                    .ok_or("Stale native draw program")?;
                let last = p.fields.last().ok_or("Missing viewport field")?;
                if last.count != 1 || last.columns != 1 || last.rows != 4 || last.integer {
                    return Err(fail("Native viewport field contract"));
                }
                let at = r[20] as usize;
                if at.checked_add(2).is_none_or(|end| end > floats.len()) {
                    return Err(fail("Native draw depth range"));
                }
                let depths = [floats[at], floats[at + 1]];
                let size = self.target(r[1])?.size;
                let offset = floats.len();
                floats.to_mut().extend_from_slice(&[
                    0.,
                    0.,
                    size[0] as f32,
                    size[1] as f32,
                    depths[0],
                    depths[1],
                ]);
                r[20] = offset as u32;
                let mode = r[6];
                let premultiplied = r[34] & 1 != 0;
                let factors = if mode == 5 {
                    let mut f = [0; 4];
                    for i in 0..4 {
                        let raw = r[7 + i];
                        if !(200..=210).contains(&raw) {
                            return Err(fail("Unadmitted constant blend factor"));
                        }
                        f[i] = raw - 199;
                    }
                    f
                } else {
                    match mode {
                        2 => [if premultiplied { 2 } else { 5 }, 2, 2, 2],
                        3 | 4 => {
                            if !premultiplied {
                                return Err(fail("Subtract/multiply requires premultiplied alpha"));
                            }
                            if mode == 3 {
                                [1, 4, 1, 2]
                            } else {
                                [9, 6, 1, 2]
                            }
                        }
                        _ => [if premultiplied { 2 } else { 5 }, 6, 2, 6],
                    }
                };
                r[6] = u32::from(mode != 0 && !(mode == 1 && r[34] & 2 == 0));
                r[7..11].copy_from_slice(&factors);
                r[12] = [1, 8, 2, 4, 3, 7, 5, 6][r[12] as usize];
                for at in [17, 18] {
                    r[at] = if mode == 5 && (100..=104).contains(&r[at]) {
                        r[at] - 100
                    } else {
                        0
                    };
                }
                r[0] = 1;
                r[34] = 0;
            }
            if r[0] == 1 && r[33] != 0 {
                if r[33] != 1 {
                    return Err(fail("Uniform semantic flags"));
                }
                let p = self.programs.get(&r[2]).ok_or("Stale semantic program")?;
                if p.fields.is_empty() {
                    return Err(fail("Missing uniform layout"));
                }
                let n = p.fields.iter().map(|f| f.count * f.columns * f.rows).sum();
                let mut values = numbers(semantics, r[19], n)?;
                if native_draw {
                    let size = self.target(r[1])?.size;
                    let v = &values[n - 4..];
                    if v.iter().any(|v| !v.is_finite()) {
                        return Err(fail("Native draw viewport"));
                    }
                    let result = [
                        v[2] / size[0] as f64,
                        v[3] / size[1] as f64,
                        (2. * v[0] + v[2]) / size[0] as f64 - 1.,
                        (2. * v[1] + v[3]) / size[1] as f64 - 1.,
                    ];
                    values[n - 4..].copy_from_slice(&result);
                }
                let at = uniform(bytes, p.bytes as usize)?;
                let data = bytes.to_mut();
                let mut read = 0;
                for f in &p.fields {
                    for a in 0..f.count {
                        for column in 0..f.columns {
                            for row in 0..f.rows {
                                let to = at
                                    + f.offset
                                    + a * f.stride
                                    + column * (if f.columns > 1 { 16 } else { 0 })
                                    + row * 4;
                                let v = values[read];
                                read += 1;
                                if f.integer {
                                    data[to..to + 4].copy_from_slice(&int32(v).to_le_bytes());
                                } else {
                                    put(data, to, v);
                                }
                            }
                        }
                    }
                }
                r[19] = at as u32;
                r[33] = 0;
                counts[1] += 1.;
            } else if r[0] == 13 || r[0] == 14 {
                let clear = r[0] == 14;
                let size = self.target(r[1])?.size;
                let flags = r[2];
                if flags > 3 {
                    return Err(fail("Native compositor flags"));
                }
                let values = numbers(semantics, r[3], if clear { 6 } else { 6 })?;
                if values.iter().any(|v| !v.is_finite()) {
                    return Err(fail("Native compositor numbers"));
                }
                let (clip, transform) = if clear {
                    if r[4].saturating_add(r[6]) > size[0] || r[5].saturating_add(r[7]) > size[1] {
                        return Err(fail("Native clear clip"));
                    }
                    ([r[4], r[5], r[6], r[7]], [1., 1., 0., 0.])
                } else {
                    let image = self.images.get(&r[8]).ok_or("Stale compositor source")?;
                    if image.texture == self.images[&r[1]].texture
                        || values[2] <= 0.
                        || values[3] <= 0.
                    {
                        return Err(fail("Native compositor rectangle/feedback"));
                    }
                    let (x, y, w, h) = (
                        values[0],
                        size[1] as f64 - values[1] - values[3],
                        values[2],
                        values[3],
                    );
                    let left = x.floor().max(0.).min(size[0] as f64);
                    let bottom = y.floor().max(0.).min(size[1] as f64);
                    let right = (x + w).ceil().min(size[0] as f64).max(left);
                    let top = (y + h).ceil().min(size[1] as f64).max(bottom);
                    (
                        [
                            left as u32,
                            bottom as u32,
                            (right - left) as u32,
                            (top - bottom) as u32,
                        ],
                        [
                            w / size[0] as f64,
                            h / size[1] as f64,
                            (2. * x + w) / size[0] as f64 - 1.,
                            (2. * y + h) / size[1] as f64 - 1.,
                        ],
                    )
                };
                if !(0. ..=1.).contains(&(values[4] as f32))
                    || !(0. ..=1.).contains(&(values[5] as f32))
                {
                    return Err(fail("Native compositor depth range"));
                }
                let at = uniform(bytes, 32)?;
                let data = bytes.to_mut();
                if clear {
                    for i in 0..4 {
                        put(
                            data,
                            at + i * 4,
                            if i == 3 {
                                values[3]
                            } else {
                                values[i] * values[3]
                            },
                        );
                    }
                } else {
                    put(data, at, ((flags >> 1) & 1) as f64);
                }
                for i in 0..4 {
                    put(data, at + 16 + i * 4, transform[i]);
                }
                let offset = floats.len();
                floats.to_mut().extend_from_slice(&[
                    0.,
                    0.,
                    size[0] as f32,
                    size[1] as f32,
                    values[4] as f32,
                    values[5] as f32,
                ]);
                let (program, geometry) = self.builtin(device, clear)?;
                let target = r[1];
                let source = r[8];
                *r = [0; STRIDE];
                r[..6].copy_from_slice(&[
                    1,
                    target,
                    program,
                    geometry,
                    0,
                    if clear { 3 } else { 6 },
                ]);
                r[6] = if clear { 0 } else { flags & 1 };
                r[7..11].copy_from_slice(&[2, 6, 2, 6]);
                r[11] = if clear { (flags >> 1) & 1 } else { 0 };
                r[12] = if clear { 8 } else { 4 };
                r[13] = if clear { (flags >> 1) & 1 } else { 1 };
                r[16] = if clear { flags & 1 } else { 1 };
                r[19] = at as u32;
                r[20] = offset as u32;
                r[21..25].copy_from_slice(&clip);
                if !clear {
                    r[25] = source;
                }
                counts[0] += 1.;
            }
        }
        Ok(counts)
    }
}
// PARITY-LOCK(frame-uniform-rounding): preserve std140 layout, f64 arithmetic
// followed by f32/packed buffer ToInt32 boundaries, and original GLSL/Naga raster.
// F32-only/FMA/SIMD packing is NOT_MEASURED; prove matrices/arrays/integers,
// negative/fractional viewports, alpha/depth/order and independent A/B first.
// Optimization note (frame-arena-ring): one retained arena follows Queue ordering;
// ring/mapped staging may reduce waits at higher peak memory (NOT_MEASURED).
// Require in-flight ordering, growth, dirty writes, release/recovery and A/B.

// Optimization note (frame-semantic-scratch): bounded CPU decoding/packing vectors
// keep validation and ordered snapshots isolated. Scratch pooling/streamed
// decoding could reduce CPU allocations (NOT_MEASURED); prove failed frames,
// retained tails, mixed command order, grow/restore and A/B before reuse.
impl Port {
    pub(super) fn partition(
        &self,
        rows: &mut [[u32; STRIDE]],
        bytes: &[u8],
    ) -> Result<(Vec<u8>, Vec<u8>), String> {
        let mut uniforms = vec![0; 256];
        let mut uploads = Vec::new();
        let mut uniform_offsets = BTreeMap::new();
        let mut upload_offsets = BTreeMap::new();
        for r in rows {
            if r[0] == 1 {
                let key = (r[19] as usize, self.programs[&r[2]].bytes as usize);
                let offset = if let Some(offset) = uniform_offsets.get(&key) {
                    *offset
                } else {
                    let offset = (uniforms.len() + 255) & !255;
                    if offset + key.1 > MAX_BYTES {
                        return Err(fail("Compacted uniform budget"));
                    }
                    uniforms.resize(offset + key.1, 0);
                    uniforms[offset..offset + key.1].copy_from_slice(&bytes[key.0..key.0 + key.1]);
                    uniform_offsets.insert(key, offset);
                    offset
                };
                r[19] = offset as u32;
            } else if r[0] == 5 {
                let key = (r[6] as usize, r[7] as usize * r[5] as usize);
                let offset = if let Some(offset) = upload_offsets.get(&key) {
                    *offset
                } else {
                    let offset = (uploads.len() + 255) & !255;
                    if offset + key.1 > MAX_BYTES {
                        return Err(fail("Compacted upload budget"));
                    }
                    uploads.resize(offset + key.1, 0);
                    uploads[offset..offset + key.1].copy_from_slice(&bytes[key.0..key.0 + key.1]);
                    upload_offsets.insert(key, offset);
                    offset
                };
                r[6] = offset as u32;
            }
        }
        Ok((uniforms, uploads))
    }
}
impl Port {
    pub(super) fn partition_vertices(
        &self,
        rows: &mut [[u32; STRIDE]],
        data: &[f32],
        commits: &mut BTreeMap<u32, [u64; 2]>,
    ) -> Result<Vec<f32>, String> {
        let mut result = Vec::new();
        let mut offsets = BTreeMap::new();
        let mut copy = |start: usize, count: usize| -> Result<usize, String> {
            if let Some(offset) = offsets.get(&(start, count)) {
                return Ok(*offset);
            }
            let offset = result.len();
            if (offset + count) * 4 > MAX_BYTES {
                return Err(fail("Compacted vertex budget"));
            }
            result.extend_from_slice(&data[start..start + count]);
            offsets.insert((start, count), offset);
            Ok(offset)
        };
        for r in rows {
            if r[0] == 3 {
                r[2] = copy(r[2] as usize, r[3] as usize)? as u32;
            }
        }
        for range in commits.values_mut() {
            range[0] = (copy(range[0] as usize / 4, range[1] as usize / 4)? * 4) as u64;
        }
        Ok(result)
    }
}
impl Port {
    // Input ranges must stay bounded by the caller's arrays. Lowering appends
    // private values; a legacy row may never read those generated bytes/floats.
    pub(super) fn validate_sources(
        &self,
        commands: &[u32],
        floats: usize,
        bytes: usize,
        semantics: usize,
    ) -> Result<(), String> {
        frame_input_ranges::validate(
            commands,
            floats,
            bytes,
            semantics,
            crate::ui_quads::STRIDE,
            |id| {
                let program = self.programs.get(&id).ok_or("Stale M4 program")?;
                let values = program
                    .fields
                    .iter()
                    .try_fold(0usize, |sum, field| {
                        field
                            .count
                            .checked_mul(field.columns)?
                            .checked_mul(field.rows)?
                            .checked_add(sum)
                    })
                    .ok_or("Uniform semantic input budget")?;
                Ok((program.bytes as usize, values))
            },
        )
    }
}
