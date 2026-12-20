use super::{integer, key, shape, Compute};
use bevy_ecs::world::World;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

// Keep overflow local to a set instead of flushing every glyph on a scan
// just larger than the cache. Empty sets borrow the globally oldest slot.
fn victim<K>(queue: &VecDeque<K>, code: u32, glyph: impl Fn(&K) -> u32) -> usize {
    queue
        .iter()
        .position(|key| glyph(key) % 64 == code % 64)
        .unwrap_or(0)
}

fn touch<K: PartialEq + Copy>(queue: &mut VecDeque<K>, key: K) {
    if let Some(index) = queue.iter().position(|k| *k == key) {
        queue.remove(index);
    }
    queue.push_back(key);
}

#[derive(Clone)]
pub(super) struct Raster {
    pub(super) width: usize,
    pub(super) height: usize,
    pub(super) data: Vec<u8>,
}

#[derive(Clone)]
pub(super) enum Font {
    Bitmap {
        height: usize,
        default: usize,
        depth: usize,
        data: Vec<u8>,
        entries: BTreeMap<u32, (usize, usize)>,
    },
    Filter {
        base: u32,
        bold: bool,
        vertical: bool,
        thickness: usize,
        value: u8,
    },
    Face {
        height: usize,
        stroke: usize,
        style: Option<StyleFilter>,
        glyphs: BTreeMap<u32, Glyph>,
        advances: BTreeMap<u32, usize>,
        advance_leases: Vec<BTreeSet<u32>>,
        order: VecDeque<u32>,
    },
}

#[derive(Clone, Copy)]
pub(super) struct StyleFilter {
    pub(super) outline: i32,
    pub(super) shadow: [i32; 2],
}

impl StyleFilter {
    pub(super) fn padding(self, axis: usize) -> usize {
        (self.outline * 2 + self.shadow[axis].abs()) as usize
    }

    pub(super) fn origin(self) -> [i32; 2] {
        self.shadow.map(|value| self.outline + (-value).max(0))
    }

    // StyleFilterFont builds radial outline weights and adds the weighted
    // coverage, saturated to four bits.
    pub(super) fn raster(self, fill: &Raster) -> Result<Raster, String> {
        let width = fill.width + self.padding(0);
        let height = fill.height + self.padding(1);
        let mut data = vec![0u8; shape(width, height)?];
        let [left, top] = self.origin();
        let radius = self.outline;
        let mut weights = Vec::new();
        for dy in -radius..=radius {
            for dx in -radius..=radius {
                let distance = ((dx * dx + dy * dy) as f32).sqrt();
                let weight = (radius as f32 + 1. - distance).clamp(0., 1.);
                if weight > 0. {
                    weights.push((dx, dy, weight));
                }
            }
        }
        if fill.data.len().saturating_mul(weights.len()) > 16 * 1024 * 1024 {
            return Err("UI style filter work budget".into());
        }
        for (index, &alpha) in fill.data.iter().enumerate() {
            let coverage = alpha >> 4;
            if coverage == 0 {
                continue;
            }
            let x = (index % fill.width) as i32 + left;
            let y = (index / fill.width) as i32 + top;
            for &(dx, dy, weight) in &weights {
                let contribution = (f32::from(coverage) * weight) as u8;
                let mut add = |x: i32, y: i32| {
                    let pixel = &mut data[y as usize * width + x as usize];
                    *pixel = (*pixel + contribution).min(15);
                };
                if radius > 0 {
                    add(x + dx, y + dy);
                }
                if self.shadow != [0, 0] {
                    add(x + dx + self.shadow[0], y + dy + self.shadow[1]);
                }
            }
        }
        data.iter_mut().for_each(|alpha| *alpha *= 17);
        Ok(Raster {
            width,
            height,
            data,
        })
    }
}

#[cfg(test)]
#[test]
fn style_filter_adds_soft_diagonals_and_preserves_shadow_origin() {
    let filter = StyleFilter {
        outline: 1,
        shadow: [-1, 1],
    };
    assert_eq!(filter.origin(), [2, 1]);
    assert_eq!([filter.padding(0), filter.padding(1)], [3, 3]);
    let glyph = Raster {
        width: 1,
        height: 1,
        data: vec![255],
    };
    let mask = filter.raster(&glyph).unwrap();
    assert_eq!((mask.width, mask.height), (4, 4));
    assert_eq!(
        mask.data,
        [0, 136, 255, 136, 136, 255, 255, 255, 255, 255, 255, 136, 136, 255, 136, 0,]
    );
}

#[derive(Clone)]
pub(super) struct Glyph {
    pub(super) left: i32,
    pub(super) top: i32,
    pub(super) fill: Raster,
    pub(super) outline: Option<Raster>,
}

impl Compute {
    pub(super) fn height(&self, id: u32) -> Result<usize, String> {
        match self.fonts.get(&id).ok_or("Stale UI font")? {
            Font::Bitmap { height, .. } | Font::Face { height, .. } => Ok(*height),
            Font::Filter {
                base,
                bold,
                vertical,
                thickness,
                ..
            } => Ok(self.height(*base)?
                + if *bold {
                    usize::from(*vertical)
                } else {
                    thickness * 2
                }),
        }
    }
    pub(super) fn begin_advances(&mut self, id: u32, codes: Vec<u32>) -> Result<(), String> {
        match self.fonts.get_mut(&id).ok_or("Stale UI font")? {
            Font::Face { advance_leases, .. } => {
                advance_leases.push(codes.into_iter().collect());
                Ok(())
            }
            Font::Filter { base, .. } => {
                let base = *base;
                self.begin_advances(base, codes)
            }
            Font::Bitmap { .. } => Ok(()),
        }
    }
    pub(super) fn end_advances(&mut self, id: u32) {
        let base = match self.fonts.get_mut(&id) {
            Some(Font::Face {
                advance_leases,
                advances,
                glyphs,
                ..
            }) => {
                advance_leases.pop();
                advances.retain(|code, _| {
                    glyphs.contains_key(code)
                        || advance_leases.iter().any(|lease| lease.contains(code))
                });
                None
            }
            Some(Font::Filter { base, .. }) => Some(*base),
            _ => None,
        };
        if let Some(base) = base {
            self.end_advances(base);
        }
    }
    pub(super) fn advance(&self, id: u32, code: u32) -> Result<usize, String> {
        if code == 0 {
            return Ok(0);
        }
        match self.fonts.get(&id).ok_or("Stale UI font")? {
            Font::Bitmap {
                default, entries, ..
            } => Ok(entries
                .get(&code)
                .map(|e| e.0)
                .filter(|w| *w > 0)
                .unwrap_or(*default)),
            Font::Face { advances, .. } => {
                Ok(*advances.get(&code).ok_or("Unregistered FreeType glyph")?)
            }
            Font::Filter {
                base,
                bold,
                thickness,
                ..
            } => {
                let n = self.advance(*base, code)?;
                Ok(if n == 0 {
                    0
                } else {
                    n + if *bold { 1 } else { thickness * 2 } * if code > 65535 { 2 } else { 1 }
                })
            }
        }
    }
    pub(super) fn raster(&self, id: u32, code: u32) -> Result<Raster, String> {
        match self.fonts.get(&id).ok_or("Stale UI font")? {
            Font::Bitmap {
                height,
                default,
                depth,
                data,
                entries,
            } => {
                let entry = entries.get(&code);
                let width = entry.map(|e| e.0).filter(|w| *w > 0).unwrap_or(*default);
                let n = shape(width, *height)?;
                let mut out = vec![0; n];
                if let Some((w, offset)) = entry.filter(|e| e.0 > 0) {
                    let needed = (n * depth + 7) / 8;
                    if offset + needed > data.len() {
                        return Err("BitmapFont glyph bounds".into());
                    }
                    for (k, p) in out.iter_mut().enumerate() {
                        *p = (data[offset + k * depth / 8] >> (k * depth % 8)) & ((1 << depth) - 1);
                    }
                    let _ = w;
                } else {
                    for y in 2..height.saturating_sub(2) {
                        for x in 1..width.saturating_sub(1) {
                            if y == 2 || y + 3 == *height || x == 1 || x + 2 == width {
                                out[y * width + x] = 1;
                            }
                        }
                    }
                }
                Ok(Raster {
                    width,
                    height: *height,
                    data: out,
                })
            }
            Font::Filter {
                base,
                bold,
                vertical,
                thickness,
                value,
            } => {
                if code > 65535 {
                    return Err("BitmapFont filter requires one UTF-16 unit".into());
                }
                let input = self.raster(*base, code)?;
                let border = if *bold { 1 } else { thickness * 2 };
                let width = input.width + border;
                let height = input.height
                    + if *bold {
                        usize::from(*vertical)
                    } else {
                        border
                    };
                let mut data = vec![0; shape(width, height)?];
                let inset = if *bold { 0 } else { *thickness };
                for y in 0..input.height {
                    data[(y + inset) * width + inset..(y + inset) * width + inset + input.width]
                        .copy_from_slice(&input.data[y * input.width..(y + 1) * input.width]);
                }
                if *bold {
                    for y in 0..input.height {
                        for x in (0..input.width).rev() {
                            if data[y * width + x + 1] == 0 {
                                data[y * width + x + 1] = data[y * width + x];
                            }
                        }
                    }
                    if *vertical {
                        for y in (0..height - 1).rev() {
                            for x in 0..width {
                                if data[(y + 1) * width + x] == 0 {
                                    data[(y + 1) * width + x] = data[y * width + x];
                                }
                            }
                        }
                    }
                } else {
                    for y in inset..height - inset {
                        for x in inset..width - inset {
                            if data[y * width + x] == 1 {
                                for yy in y - inset..=y + inset {
                                    for xx in x - inset..=x + inset {
                                        if data[yy * width + xx] == 0 {
                                            data[yy * width + xx] = *value;
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                Ok(Raster {
                    width,
                    height,
                    data,
                })
            }
            Font::Face { .. } => Err("FreeType raster is an alpha glyph".into()),
        }
    }
}

// Glyph blending rounds through f32 at each blend step; keep the multiply/add
// and truncation order unchanged so pixels and advances stay stable.
fn blend(out: &mut [u8], at: usize, color: &[f64], alpha: u8) {
    if alpha == 0 {
        return;
    }
    let f = |n: f64| n as f32 as f64;
    let coverage = f(alpha as f64 / 255.);
    let previous = f(1. - coverage);
    for channel in 0..3 {
        let value = if out[at + 3] == 0 {
            color[channel]
        } else {
            f(f(out[at + channel] as f64 * previous) + f(color[channel] * coverage)).trunc()
        };
        out[at + channel] = clamped(value);
    }
    out[at + 3] = out[at + 3].max(clamped(f(color[3] * coverage).trunc()));
}

fn clamped(n: f64) -> u8 {
    if n.is_nan() || n <= 0. {
        0
    } else if n >= 255. {
        255
    } else {
        n.round_ties_even() as u8
    }
}

pub(super) fn put_word(out: &mut Vec<u8>, v: usize) {
    out.extend((v as u32).to_le_bytes());
}

fn raster_bytes(r: Raster) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + r.data.len());
    put_word(&mut out, r.width);
    put_word(&mut out, r.height);
    out.extend(r.data);
    out
}

pub(super) fn font_command(c: &mut Compute, op: u32, v: &[f64]) -> Result<Vec<f64>, String> {
    match op {
        36 => {
            if !matches!(v.len(), 2 | 5) {
                return Err("Invalid FreeType face registration".into());
            }
            let stroke = integer(v[1], 16)?;
            let style = if v.len() == 5 {
                let signed = |value: f64| -> Result<i32, String> {
                    let magnitude = integer(value.abs(), 16)? as i32;
                    Ok(if value < 0. { -magnitude } else { magnitude })
                };
                if stroke != 0 {
                    return Err("A style filter requires an unexpanded face".into());
                }
                Some(StyleFilter {
                    outline: integer(v[2], 16)? as i32,
                    shadow: [signed(v[3])?, signed(v[4])?],
                })
            } else {
                None
            };
            let height = integer(v[0], 4096)? + style.map_or(0, |style| style.padding(1));
            integer(height as f64, 4096)?;
            let id = c.id()?;
            c.fonts.insert(
                id,
                Font::Face {
                    height,
                    stroke,
                    style,
                    glyphs: BTreeMap::new(),
                    advances: BTreeMap::new(),
                    advance_leases: Vec::new(),
                    order: VecDeque::new(),
                },
            );
            Ok(if style.is_some() {
                vec![id as f64, height as f64]
            } else {
                vec![id as f64]
            })
        }
        37 => {
            if v.len() != 5 {
                return Err("Invalid font filter".into());
            }
            let base = integer(v[0], u32::MAX as usize)? as u32;
            c.height(base)?;
            let id = c.id()?;
            c.fonts.insert(
                id,
                Font::Filter {
                    base,
                    bold: v[1] != 0.,
                    vertical: v[2] != 0.,
                    thickness: integer(v[3], 7)?,
                    value: integer(v[4], 15)? as u8,
                },
            );
            Ok(vec![id as f64, c.height(id)? as f64])
        }
        38 => {
            if v.len() < 2 {
                return Err("Invalid font metrics".into());
            }
            let id = integer(v[0], u32::MAX as usize)? as u32;
            let mut out = vec![c.height(id)? as f64];
            for code in &v[1..] {
                out.push(c.advance(id, integer(*code, 0x10ffff)? as u32)? as f64)
            }
            Ok(out)
        }
        39 => {
            if v.len() != 1 {
                return Err("Invalid font release".into());
            }
            let id = integer(v[0], u32::MAX as usize)? as u32;
            c.fonts.remove(&id).ok_or("Stale UI font")?;
            c.rasters.retain(|key, _| key.0 != id);
            c.raster_order.retain(|key| key.0 != id);
            c.raster_bytes = c.rasters.values().map(|r| r.data.len()).sum();
            Ok(vec![])
        }
        50 => {
            if v.len() < 2 {
                return Err("Invalid text layout".into());
            }
            let id = integer(v[0], u32::MAX as usize)? as u32;
            let count = integer(v[1], 32768)?;
            if v.len() != count + 2 {
                return Err("Invalid text length".into());
            }
            let units = key(&v[2..])?;
            let mut out = Vec::new();
            let mut offset = 0.;
            let mut index = 0;
            while index < units.len() {
                let unit = units[index];
                if unit == 0 {
                    break;
                }
                let code = if (0xd800..=0xdbff).contains(&unit)
                    && index + 1 < units.len()
                    && (0xdc00..=0xdfff).contains(&units[index + 1])
                {
                    index += 1;
                    0x10000 + ((unit as u32 - 0xd800) << 10) + units[index] as u32 - 0xdc00
                } else {
                    unit as u32
                };
                let advance = c.advance(id, code)? as f64;
                out.extend([code as f64, offset, advance]);
                offset += advance;
                index += 1;
            }
            Ok(out)
        }
        _ => unreachable!(),
    }
}

pub(super) fn font_bytes(
    c: &mut Compute,
    op: u32,
    id: u32,
    v: &[f64],
    input: &[u8],
) -> Result<Vec<u8>, String> {
    match op {
        0 => {
            // Original BMH then BMX, with BMH byte count supplied in values.
            if v.len() != 1 {
                return Err("Invalid bitmap font registration".into());
            }
            let split = integer(v[0], input.len())?;
            let header = &input[..split];
            let data = &input[split..];
            let mut at = 0;
            let read = |at: &mut usize, n: usize| -> Result<usize, String> {
                if *at + n > header.len() {
                    return Err("BitmapFont header bounds".into());
                }
                let mut value = 0;
                for i in 0..n {
                    value |= (header[*at + i] as usize) << (i * 8);
                }
                *at += n;
                Ok(value)
            };
            let ranges = read(&mut at, 2)?;
            let height = read(&mut at, 4)?;
            let default = read(&mut at, 4)?.min(16);
            let depth = read(&mut at, 4)?;
            if ![1, 2, 4].contains(&depth) {
                return Err("Unsupported BitmapFont depth".into());
            }
            shape(default, height)?;
            let mut entries = BTreeMap::new();
            for _ in 0..ranges {
                let lo = read(&mut at, 2)?.min(65534);
                let hi = read(&mut at, 2)?.min(65534);
                for code in lo..=hi {
                    let width = read(&mut at, 1)?;
                    let offset = read(&mut at, 4)?;
                    entries.insert(code as u32, (width, offset));
                }
            }
            let len = read(&mut at, 4)?;
            if len > data.len() {
                return Err("BitmapFont BMX bounds".into());
            }
            let id = c.id()?;
            c.fonts.insert(
                id,
                Font::Bitmap {
                    height,
                    default,
                    depth,
                    data: data[..len].to_vec(),
                    entries,
                },
            );
            let mut out = vec![];
            put_word(&mut out, id as usize);
            put_word(&mut out, height);
            Ok(out)
        }
        1 => {
            if v.len() != 1 {
                return Err("Invalid bitmap glyph query".into());
            }
            let code = integer(v[0], 0x10ffff)? as u32;
            let cache_key = (id, code);
            const MAX_BYTES: usize = 8 * 1024 * 1024;
            let raster = if let Some(r) = c.rasters.get(&cache_key) {
                c.height(id)?;
                touch(&mut c.raster_order, cache_key);
                r.clone()
            } else {
                let r = c.raster(id, code)?;
                if r.data.len() <= MAX_BYTES {
                    while c.raster_order.len() >= 512 || c.raster_bytes + r.data.len() > MAX_BYTES {
                        let index = victim(&c.raster_order, code, |key| key.1);
                        let old = c.raster_order.remove(index).unwrap();
                        c.raster_bytes -= c.rasters.remove(&old).unwrap().data.len();
                    }
                    c.raster_bytes += r.data.len();
                    c.raster_order.push_back(cache_key);
                    c.rasters.insert(cache_key, r.clone());
                }
                r
            };
            Ok(raster_bytes(raster))
        }
        2 => {
            if v.len() != 13 {
                return Err("Invalid glyph colors".into());
            }
            let code = integer(v[0], 0x10ffff)? as u32;
            let height = c.height(id)?;
            let width = c.advance(id, code)?;
            if code == 0 {
                return Ok(raster_bytes(Raster {
                    width: 0,
                    height,
                    data: vec![],
                }));
            }
            let mut data = vec![0; shape(width, height)? * 4];
            let background = &v[9..13];
            for pixel in data.chunks_exact_mut(4) {
                for i in 0..4 {
                    pixel[i] = clamped(background[i]);
                }
            }
            match c.fonts.get_mut(&id).ok_or("Stale UI font")? {
                Font::Face {
                    stroke,
                    style,
                    order,
                    glyphs,
                    ..
                } => {
                    let g = glyphs.get(&code).ok_or("Missing FreeType glyph")?;
                    touch(order, code);
                    let mut apply = |r: &Raster, color: &[f64], [offset_x, offset_y]: [i32; 2]| {
                        for y in 0..r.height {
                            for x in 0..r.width {
                                let xx = g.left + offset_x + x as i32;
                                let yy = g.top + offset_y + y as i32;
                                if xx >= 0 && xx < width as i32 && yy >= 0 && yy < height as i32 {
                                    blend(
                                        &mut data,
                                        (yy as usize * width + xx as usize) * 4,
                                        color,
                                        r.data[y * r.width + x],
                                    );
                                }
                            }
                        }
                    };
                    if let Some(outline) = &g.outline {
                        apply(outline, &v[5..9], [0, 0]);
                    }
                    apply(
                        &g.fill,
                        &v[1..5],
                        style.map_or(
                            [if g.outline.is_some() {
                                *stroke as i32
                            } else {
                                0
                            }; 2],
                            StyleFilter::origin,
                        ),
                    );
                }
                _ => {
                    let raster = c.raster(id, code)?;
                    data.resize(shape(raster.width, raster.height)? * 4, 0);
                    for (index, pixel) in raster.data.iter().enumerate() {
                        let color = match pixel {
                            0 => Some(&v[9..13]),
                            1 => Some(&v[1..5]),
                            2 => Some(&v[5..9]),
                            _ => None,
                        };
                        for channel in 0..4 {
                            data[index * 4 + channel] =
                                color.map_or(0, |color| clamped(color[channel]));
                        }
                    }
                    return Ok(raster_bytes(Raster {
                        width: raster.width,
                        height: raster.height,
                        data,
                    }));
                }
            }
            Ok(raster_bytes(Raster {
                width,
                height,
                data,
            }))
        }
        3 => {
            if v.len() != 9 {
                return Err("Invalid FreeType alpha registration".into());
            }
            let code = integer(v[0], 0x10ffff)? as u32;
            let advance = integer(v[1], 4096)?;
            let left = v[2] as i32;
            let top = v[3] as i32;
            let fw = integer(v[4], 4096)?;
            let fh = integer(v[5], 4096)?;
            let ow = integer(v[6], 4096)?;
            let oh = integer(v[7], 4096)?;
            let fill_len = shape(fw, fh)?;
            let outline_len = shape(ow, oh)?;
            if input.len() != fill_len + outline_len {
                return Err("FreeType alpha buffer bounds".into());
            }
            let font = c.fonts.get_mut(&id).ok_or("Stale UI font")?;
            let Font::Face {
                glyphs,
                advances,
                advance_leases,
                order,
                style,
                ..
            } = font
            else {
                return Err("Not a FreeType face".into());
            };
            let mut fill = Raster {
                width: fw,
                height: fh,
                data: input[..fill_len].to_vec(),
            };
            let (advance, outline) = if let Some(style) = style {
                if v[8] != 0. || outline_len != 0 {
                    return Err("A style filter requires an unexpanded glyph".into());
                }
                let advance = advance + if advance != 0 { style.padding(0) } else { 0 };
                let outline = if fill_len == 0 || style.padding(0) == 0 && style.padding(1) == 0 {
                    None
                } else {
                    Some(style.raster(&fill)?)
                };
                // StyleFilterFont stores base and filtered coverage in
                // separate four-bit channels.
                fill.data
                    .iter_mut()
                    .for_each(|alpha| *alpha = (*alpha >> 4) * 17);
                (advance, outline)
            } else {
                (
                    advance,
                    (v[8] != 0.).then(|| Raster {
                        width: ow,
                        height: oh,
                        data: input[fill_len..].to_vec(),
                    }),
                )
            };
            let mut evicted = u32::MAX;
            if !glyphs.contains_key(&code) {
                if order.len() >= 512 {
                    let oldest = order.remove(victim(order, code, |k| *k)).unwrap();
                    glyphs.remove(&oldest);
                    if !advance_leases.iter().any(|lease| lease.contains(&oldest)) {
                        advances.remove(&oldest);
                    }
                    evicted = oldest;
                }
            }
            touch(order, code);
            advances.insert(code, advance);
            glyphs.insert(
                code,
                Glyph {
                    left,
                    top,
                    fill,
                    outline,
                },
            );
            Ok(evicted.to_le_bytes().to_vec())
        }
        _ => unreachable!(),
    }
}

// Bitmap/filter metric fields are immutable after registration. Handles are
// monotonic, but every lookup must still check the complete live base chain:
// releasing a base leaves dependent filters present. Face advances are mutable
// and evictable. A bounded miss returns to the original compiler/error path.
pub fn font_metadata_immutable(world: &World, mut id: u32) -> bool {
    let Some(c) = world.get_resource::<Compute>() else {
        return false;
    };
    for _ in 0..128 {
        match c.fonts.get(&id) {
            Some(Font::Bitmap { .. }) => return true,
            Some(Font::Filter { base, .. }) => id = *base,
            _ => return false,
        }
    }
    false
}

#[derive(serde::Serialize)]
pub(crate) struct MeasuredFont {
    pub(crate) height: usize,
    pub(crate) advances: BTreeMap<char, usize>,
}

pub(crate) fn measure_font(world: &World, id: u32, value: &str) -> Result<MeasuredFont, String> {
    let c = world
        .get_resource::<Compute>()
        .ok_or("Missing UI font owner")?;
    let mut advances = BTreeMap::new();
    for code in value.chars() {
        let advance = c
            .advance(id, code as u32)
            .map_err(|_| "Missing UI font advance")?;
        advances.entry(code).or_insert(advance);
    }
    let height = c.height(id).map_err(|_| "Missing UI font height")?;
    Ok(MeasuredFont { height, advances })
}

pub fn font_metadata(world: &World, id: u32, value: &str) -> Result<Value, String> {
    measure_font(world, id, value).map(|font| json!(font))
}

#[test]
fn cycling_513_glyphs_only_churns_one_set() {
    let mut c = Compute::default();
    c.fonts.insert(
        1,
        Font::Bitmap {
            height: 4,
            default: 3,
            depth: 1,
            data: vec![],
            entries: BTreeMap::new(),
        },
    );
    for pass in 0..4 {
        let mut misses = 0;
        for code in 0..513 {
            misses += usize::from(!c.rasters.contains_key(&(1, code)));
            font_bytes(&mut c, 1, 1, &[code as f64], &[]).unwrap();
        }
        assert!(pass == 0 || misses <= 9, "{misses}");
        assert_eq!(c.raster_bytes, 512 * 12);
    }
    font_command(&mut c, 39, &[1.]).unwrap();
    assert_eq!(c.raster_bytes, 0);
}
