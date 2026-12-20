//! UI interaction, text/raster computation and bounded cache policy.
//! Platform objects, IME and pinned FreeType calls remain host capabilities.
mod atlas;
mod fonts_and_glyphs;
mod navigation;
mod navigation_batch;
mod plans_and_overlay;
mod text_colors;
mod text_rows;

use atlas as atlas_packing;
use atlas_packing::PackPage;
use bevy_ecs::prelude::*;
use fonts_and_glyphs::{Font, Raster};
use navigation::Navigation;
use std::collections::{BTreeMap, VecDeque};

pub use fonts_and_glyphs::{font_metadata, font_metadata_immutable};
pub(crate) use fonts_and_glyphs::{measure_font, MeasuredFont};

fn integer(v: f64, max: usize) -> Result<usize, String> {
    if !v.is_finite() || v < 0. || v.fract() != 0. || v > max as f64 {
        Err("Invalid UI compute integer".into())
    } else {
        Ok(v as usize)
    }
}

fn shape(w: usize, h: usize) -> Result<usize, String> {
    let n = w
        .checked_mul(h)
        .ok_or_else(|| "UI raster overflow".to_string())?;
    if n > 16 * 1024 * 1024 {
        Err("UI raster budget".into())
    } else {
        Ok(n)
    }
}

#[derive(Default)]
struct Atlas {
    x: usize,
    y: usize,
    row: usize,
    cells: BTreeMap<Vec<u16>, [usize; 4]>,
    lines: VecDeque<(Vec<u16>, usize)>,
    pixels: usize,
}

#[derive(Default)]
struct RasterCache {
    next: u32,
    entries: BTreeMap<Vec<u16>, (u32, usize)>,
    order: VecDeque<Vec<u16>>,
    pixels: usize,
    clip: [f64; 4],
    stack: Vec<[f64; 4]>,
    path: Vec<[f64; 4]>,
}

#[derive(Default, Resource)]
struct Compute {
    text_colors: BTreeMap<Vec<u16>, Vec<f64>>,
    rasters: BTreeMap<(u32, u32), Raster>,
    raster_order: VecDeque<(u32, u32)>,
    raster_bytes: usize,
    next: u32,
    navigation: BTreeMap<u32, Navigation>,
    fonts: BTreeMap<u32, Font>,
    atlases: BTreeMap<u32, Atlas>,
    raster_caches: BTreeMap<u32, RasterCache>,
    packing: BTreeMap<u32, Vec<PackPage>>,
}

impl Compute {
    fn id(&mut self) -> Result<u32, String> {
        self.next = self
            .next
            .checked_add(1)
            .ok_or_else(|| "UI compute handle overflow".to_string())?;
        Ok(self.next)
    }
}

fn key(v: &[f64]) -> Result<Vec<u16>, String> {
    v.iter()
        .map(|n| integer(*n, 65535).map(|n| n as u16))
        .collect()
}

fn same_number(a: f64, b: f64) -> bool {
    (a == b && (a != 0. || a.is_sign_negative() == b.is_sign_negative()))
        || (a.is_nan() && b.is_nan())
}

pub fn command(world: &mut World, op: u32, v: &[f64]) -> Result<Vec<f64>, String> {
    if v.len() > 1024 * 1024 {
        return Err("UI compute packet budget".into());
    }
    world.init_resource::<Compute>();
    let mut c = world.resource_mut::<Compute>();
    match op {
        30 => {
            let id = c.id()?;
            c.navigation.insert(id, Navigation::default());
            Ok(vec![id as f64])
        }
        31 => {
            if v.len() < 2 {
                return Err("Invalid navigation command".into());
            }
            let id = integer(v[0], u32::MAX as usize)? as u32;
            c.navigation
                .get_mut(&id)
                .ok_or("Stale navigation")?
                .event(&v[1..])
        }
        32 => {
            if v.len() != 1 {
                return Err("Invalid navigation release".into());
            }
            c.navigation
                .remove(&(integer(v[0], u32::MAX as usize)? as u32))
                .ok_or("Stale navigation")?;
            Ok(vec![])
        }
        33 => {
            if v.len() != 3 {
                return Err("Invalid page turn".into());
            }
            let count = v[2].max(1.);
            Ok(vec![((v[0] + v[1]) % count + count) % count])
        }
        36..=39 | 50 => fonts_and_glyphs::font_command(&mut c, op, v),
        34 | 35 | 41 | 48 | 49 | 51 | 55 => plans_and_overlay::command(&mut c, op, v),
        43 => {
            let id = c.id()?;
            c.atlases.insert(id, Atlas::default());
            Ok(vec![id as f64])
        }
        44..=47 => atlas_command(&mut c, op, v),
        52 => {
            let id = c.id()?;
            c.raster_caches.insert(id, RasterCache::default());
            Ok(vec![id as f64])
        }
        53 | 54 => raster_cache_command(&mut c, op, v),
        56 => {
            if v.len() != 10 {
                return Err("Invalid transformed rectangle".into());
            }
            let points = [
                (v[0], v[1]),
                (v[0] + v[2], v[1]),
                (v[0] + v[2], v[1] + v[3]),
                (v[0], v[1] + v[3]),
            ]
            .map(|(x, y)| (v[4] * x + v[6] * y + v[8], v[5] * x + v[7] * y + v[9]));
            Ok(points.into_iter().flat_map(|p| [p.0, p.1]).collect())
        }
        57 => {
            if v.len() != 8 {
                return Err("Invalid clip intersection".into());
            }
            let x = crate::tree::max(v[0], v[4]);
            let y = crate::tree::max(v[1], v[5]);
            Ok(vec![
                x,
                y,
                crate::tree::max(0., crate::tree::min(v[0] + v[2], v[4] + v[6]) - x),
                crate::tree::max(0., crate::tree::min(v[1] + v[3], v[5] + v[7]) - y),
            ])
        }
        58 => {
            let id = c.id()?;
            c.packing.insert(id, vec![]);
            Ok(vec![id as f64])
        }
        59 => {
            if v.len() != 3 {
                return Err("Invalid atlas allocation".into());
            }
            let id = integer(v[0], u32::MAX as usize)? as u32;
            let w = integer(v[1], 1022)?;
            let h = integer(v[2], 1022)?;
            let pages = c.packing.get_mut(&id).ok_or("Stale UI packing owner")?;
            // Page zero requests a standalone host image. Atlas capacity is an
            // optimization limit, not a limit on valid visible UI resources.
            Ok(atlas_packing::allocate(pages, w, h)
                .unwrap_or([0; 3])
                .map(|value| value as f64)
                .to_vec())
        }
        60 => {
            if v.len() != 6 {
                return Err("Invalid atlas free".into());
            }
            let id = integer(v[0], u32::MAX as usize)? as u32;
            let index = integer(v[1], 8)?;
            let tile = [
                integer(v[2], 1024)?,
                integer(v[3], 1024)?,
                integer(v[4], 1022)?,
                integer(v[5], 1022)?,
            ];
            let page = c
                .packing
                .get_mut(&id)
                .and_then(|pages| pages.get_mut(index.wrapping_sub(1)))
                .ok_or("Stale UI atlas page")?;
            page.release(tile).map_err(str::to_owned)?;
            Ok(vec![])
        }
        61 => {
            if v.len() != 1 {
                return Err("Invalid packing release".into());
            }
            c.packing
                .remove(&(integer(v[0], u32::MAX as usize)? as u32))
                .ok_or("Stale UI packing owner")?;
            Ok(vec![])
        }
        _ => Err("Unknown UI compute command".into()),
    }
}

fn atlas_command(c: &mut Compute, op: u32, v: &[f64]) -> Result<Vec<f64>, String> {
    if v.is_empty() {
        return Err("Missing atlas handle".into());
    }
    let a = c
        .atlases
        .get_mut(&(integer(v[0], u32::MAX as usize)? as u32))
        .ok_or("Stale glyph atlas")?;
    match op {
        44 => {
            if v.len() < 4 {
                return Err("Invalid atlas cell".into());
            }
            let w = integer(v[1], 4096)?;
            let h = integer(v[2], 4096)?;
            let k = key(&v[3..])?;
            if let Some(cell) = a.cells.get(&k) {
                return Ok(vec![
                    0.,
                    cell[0] as f64,
                    cell[1] as f64,
                    cell[2] as f64,
                    cell[3] as f64,
                ]);
            }
            let mut reset = false;
            let standalone = w + 2 > 512 || h + 2 > 512;
            if a.cells.len() >= 256 {
                a.cells.clear();
                a.x = 0;
                a.y = 0;
                a.row = 0;
                reset = true;
            }
            if !standalone {
                if a.x + w + 2 > 512 {
                    a.x = 0;
                    a.y += a.row;
                    a.row = 0;
                }
                if a.y + h + 2 > 512 {
                    a.cells.clear();
                    a.x = 0;
                    a.y = 0;
                    a.row = 0;
                    reset = true;
                }
            }
            let cell = if standalone {
                [0, 0, w, h]
            } else {
                [a.x + 1, a.y + 1, w, h]
            };
            a.cells.insert(k, cell);
            if !standalone {
                a.x += w + 2;
                a.row = a.row.max(h + 2);
            }
            Ok(vec![
                if reset { 2. } else { 1. },
                cell[0] as f64,
                cell[1] as f64,
                w as f64,
                h as f64,
                (standalone) as u8 as f64,
            ])
        }
        45 => {
            if v.len() < 3 {
                return Err("Invalid line cache event".into());
            }
            let pixels = integer(v[1], 512 * 512)?;
            let k = key(&v[2..])?;
            if let Some(at) = a.lines.iter().position(|(key, _)| *key == k) {
                let entry = a.lines.remove(at).unwrap();
                a.lines.push_back(entry);
                return Ok(vec![1., 0.]);
            }
            let mut evicted = 0;
            while a.lines.len() >= 50 || a.pixels + pixels > 512 * 512 {
                let Some((_, n)) = a.lines.pop_front() else {
                    break;
                };
                a.pixels -= n;
                evicted += 1;
            }
            a.lines.push_back((k, pixels));
            a.pixels += pixels;
            Ok(vec![0., evicted as f64])
        }
        46 => {
            a.cells.clear();
            a.x = 0;
            a.y = 0;
            a.row = 0;
            Ok(vec![])
        }
        47 => {
            c.atlases.remove(&(v[0] as u32));
            Ok(vec![])
        }
        _ => unreachable!(),
    }
}

fn raster_cache_command(c: &mut Compute, op: u32, v: &[f64]) -> Result<Vec<f64>, String> {
    match op {
        53 => {
            if v.len() < 4 {
                return Err("Invalid raster cache query".into());
            }
            let id = integer(v[0], u32::MAX as usize)? as u32;
            let w = integer(v[1], 16384)?;
            let h = integer(v[2], 16384)?;
            let pixels = shape(w, h)?;
            const MAX_PIXELS: usize = 8 * 1024 * 1024;
            if pixels > MAX_PIXELS {
                return Err("UI raster cache pixel budget".into());
            }
            let mut key = key(&v[3..])?;
            key.extend([w as u16, h as u16]);
            let cache = c.raster_caches.get_mut(&id).ok_or("Stale raster cache")?;
            if let Some((token, _)) = cache.entries.get(&key) {
                let token = *token;
                cache.order.retain(|k| *k != key);
                cache.order.push_back(key);
                return Ok(vec![token as f64, 1.]);
            }
            let token = cache
                .next
                .checked_add(1)
                .ok_or("Raster cache token overflow")?;
            let mut evicted = vec![];
            while cache.entries.len() >= 512 || cache.pixels + pixels > MAX_PIXELS {
                let Some(old) = cache.order.pop_front() else {
                    break;
                };
                let (token, count) = cache.entries.remove(&old).unwrap();
                cache.pixels -= count;
                evicted.push(token as f64);
            }
            cache.next = token;
            cache.entries.insert(key.clone(), (token, pixels));
            cache.order.push_back(key);
            cache.pixels += pixels;
            let mut out = vec![token as f64, 0.];
            out.extend(evicted);
            Ok(out)
        }
        54 => {
            if v.len() != 1 && v.len() != 2 {
                return Err("Invalid raster cache release".into());
            }
            let id = integer(v[0], u32::MAX as usize)? as u32;
            if v.len() == 1 {
                c.raster_caches.remove(&id).ok_or("Stale raster cache")?;
            } else {
                let token = integer(v[1], u32::MAX as usize)? as u32;
                let cache = c.raster_caches.get_mut(&id).ok_or("Stale raster cache")?;
                let key = cache
                    .entries
                    .iter()
                    .find(|(_, e)| e.0 == token)
                    .map(|(k, _)| k.clone());
                if let Some(key) = key {
                    cache.order.retain(|k| *k != key);
                    let (_, pixels) = cache.entries.remove(&key).unwrap();
                    cache.pixels -= pixels;
                }
            }
            Ok(vec![])
        }
        _ => unreachable!(),
    }
}

pub fn bytes(
    world: &mut World,
    op: u32,
    id: u32,
    v: &[f64],
    input: &[u8],
) -> Result<Vec<u8>, String> {
    if op == 22 {
        return navigation_batch::run(world, id, v, input);
    }
    world.init_resource::<Compute>();
    let mut c = world.resource_mut::<Compute>();
    match op {
        0..=3 => fonts_and_glyphs::font_bytes(&mut c, op, id, v, input),
        4..=10 | 12..=17 | 19 => plans_and_overlay::overlay_bytes(&mut c, op, id, v, input),
        18 => text_rows::run(&mut c, v, input),
        21 => text_colors::run(&mut c, v, input),
        _ => Err("Unknown UI byte computation".into()),
    }
}

/// [navigation,font,bitmap,filter,face,faceGlyph,rasterGlyph,glyphAtlas,
/// atlasCell,line,linePixels,rasterCache,rasterEntry,rasterPixels,
/// packingOwner,packingPage,packingTile]. Empty Resources do not count as owners.
pub fn stats(world: &World) -> Vec<f64> {
    let Some(c) = world.get_resource::<Compute>() else {
        return vec![0.; 17];
    };
    let mut out = vec![0.; 17];
    out[0] = c.navigation.len() as f64;
    out[1] = c.fonts.len() as f64;
    for font in c.fonts.values() {
        match font {
            Font::Bitmap { .. } => out[2] += 1.,
            Font::Filter { .. } => out[3] += 1.,
            Font::Face { glyphs, .. } => {
                out[4] += 1.;
                out[5] += glyphs.len() as f64;
            }
        }
    }
    out[6] = c.rasters.len() as f64;
    out[7] = c.atlases.len() as f64;
    for atlas in c.atlases.values() {
        out[8] += atlas.cells.len() as f64;
        out[9] += atlas.lines.len() as f64;
        out[10] += atlas.pixels as f64;
    }
    out[11] = c.raster_caches.len() as f64;
    for cache in c.raster_caches.values() {
        out[12] += cache.entries.len() as f64;
        out[13] += cache.pixels as f64;
    }
    out[14] = c.packing.len() as f64;
    for pages in c.packing.values() {
        out[15] += pages.len() as f64;
        for page in pages {
            out[16] += page.users as f64;
        }
    }
    out
}

#[test]
fn token_preflight_preserves_old_entries_and_dimensions() {
    let mut c = Compute::default();
    c.raster_caches.insert(1, RasterCache::default());
    let query = |c: &mut Compute, w, h| raster_cache_command(c, 53, &[1., w, h, 8.]);
    assert_eq!(query(&mut c, 4096., 2048.).unwrap(), [1., 0.]);
    assert!(query(&mut c, 4096., 3072.).is_err());
    assert_eq!(query(&mut c, 4096., 2048.).unwrap(), [1., 1.]);
    assert_eq!(query(&mut c, 2048., 4096.).unwrap(), [2., 0., 1.]);
    c.raster_caches.get_mut(&1).unwrap().next = u32::MAX;
    assert!(query(&mut c, 1., 1.).is_err());
    assert_eq!(query(&mut c, 2048., 4096.).unwrap(), [2., 1.]);
    assert_eq!(c.raster_caches[&1].pixels, 8 * 1024 * 1024);
}
