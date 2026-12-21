//! Shared pack texture decoding, authored sampler/mip/sRGB descriptor packing,
//! authored `orgColorId` paint composition, and `commonPlate` stamping over
//! `openkart_resources`.
use crate::{assets::Client, ActorPaint};
use openkart_resources::{image_codecs, textures};
use std::path::Path;

pub(crate) fn scene_texture_candidates(
    name: &str,
    directories: &[String],
    allow_explicit_path: bool,
) -> Vec<String> {
    let key = name.replace('\\', "/");
    let stem = key.rsplit('/').next().unwrap_or_default();
    let mut candidates = Vec::new();
    if allow_explicit_path && key.contains('/') {
        candidates.push(key.clone());
    }
    for directory in directories {
        if Path::new(stem).extension().is_some() {
            candidates.push(format!("{directory}/{stem}"));
        } else {
            for extension in ["dds", "png", "tga"] {
                candidates.push(format!("{directory}/{stem}.{extension}"));
            }
        }
    }
    candidates
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct TextureBinding {
    pub(super) node: u32,
    pub(super) name: Option<String>,
    address_u: Option<u32>,
    address_v: Option<u32>,
    min_filter: Option<u32>,
    mag_filter: Option<u32>,
    mip_filter: Option<u32>,
    max_anisotropy: Option<u32>,
}

impl TextureBinding {
    pub(super) fn sampler(&self) -> TextureSampler {
        TextureSampler::from_authored(
            self.address_u,
            self.address_v,
            self.min_filter,
            self.mag_filter,
            self.mip_filter,
            self.max_anisotropy,
            false,
        )
    }
}

/// Authored sampler and color-space contract for `BevyRenderer::map_texture`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct TextureSampler {
    pub wrap_s: u32,
    pub wrap_t: u32,
    pub min_filter: u32,
    pub mag_filter: u32,
    pub anisotropy: u32,
    pub generate_mipmaps: bool,
    pub srgb: bool,
}

impl TextureSampler {
    pub(crate) fn clamp_linear() -> Self {
        Self {
            wrap_s: 1001,
            wrap_t: 1001,
            min_filter: 1006,
            mag_filter: 1006,
            anisotropy: 1,
            generate_mipmaps: false,
            srgb: false,
        }
    }

    pub(crate) fn repeat_linear() -> Self {
        Self {
            wrap_s: 1000,
            wrap_t: 1000,
            min_filter: 1006,
            mag_filter: 1006,
            anisotropy: 1,
            generate_mipmaps: false,
            srgb: false,
        }
    }

    /// Translate authored D3D texture sampler metadata from `scene_requirements`
    /// into the renderer's native sampler words.
    pub(crate) fn from_authored(
        address_u: Option<u32>,
        address_v: Option<u32>,
        min_filter: Option<u32>,
        mag_filter: Option<u32>,
        mip_filter: Option<u32>,
        max_anisotropy: Option<u32>,
        srgb: bool,
    ) -> Self {
        let wrap = |mode: Option<u32>| match mode.unwrap_or(1) {
            2 => 1002, // MirroredRepeat
            3 => 1001, // ClampToEdge
            _ => 1000, // Repeat (D3D default = 1)
        };
        let min_mode = min_filter.unwrap_or(2);
        let mag_mode = mag_filter.unwrap_or(2);
        let mip_mode = mip_filter.unwrap_or(0);
        let min_linear = min_mode != 1;
        let min_word = match mip_mode {
            0 => {
                if min_linear {
                    1006
                } else {
                    1003
                }
            }
            1 => {
                if min_linear {
                    1007
                } else {
                    1004
                }
            }
            _ => {
                if min_linear {
                    1008
                } else {
                    1005
                }
            }
        };
        let mag_word = match mag_mode {
            0 | 1 => 1003,
            _ => 1006,
        };
        let anisotropy = if min_mode == 3 || mag_mode == 3 {
            max_anisotropy.unwrap_or(1).clamp(1, 16)
        } else {
            1
        };
        Self {
            wrap_s: wrap(address_u),
            wrap_t: wrap(address_v),
            min_filter: min_word,
            mag_filter: mag_word,
            anisotropy,
            generate_mipmaps: mip_mode != 0,
            srgb,
        }
    }
}

/// Decoded pack texture preserving compressed BC blocks and authored mip chains.
#[derive(Clone, Debug)]
pub(crate) struct DecodedTexture {
    pub kind: u32,
    pub width: u32,
    pub height: u32,
    pub levels: Vec<([u32; 2], Vec<u8>)>,
}

/// Pack a decoded texture and authored sampler into `(layout, bytes)` for
/// `BevyRenderer::map_texture`.
pub(crate) fn pack_texture(
    texture: &DecodedTexture,
    sampler: TextureSampler,
) -> (Vec<u32>, Vec<u8>) {
    let generate_mipmaps =
        sampler.generate_mipmaps && texture.kind == 0 && texture.levels.len() == 1;
    let flags = u32::from(generate_mipmaps) | (u32::from(sampler.srgb) << 1);
    let mut layout = Vec::with_capacity(10 + texture.levels.len() * 3);
    layout.extend_from_slice(&[
        texture.kind,
        texture.width,
        texture.height,
        texture.levels.len() as u32,
        sampler.wrap_s,
        sampler.wrap_t,
        sampler.min_filter,
        sampler.mag_filter,
        sampler.anisotropy,
        flags,
    ]);
    let total_bytes: usize = texture.levels.iter().map(|(_, data)| data.len()).sum();
    let mut bytes = Vec::with_capacity(total_bytes);
    for ([w, h], level_bytes) in &texture.levels {
        layout.extend_from_slice(&[*w, *h, level_bytes.len() as u32]);
        bytes.extend_from_slice(level_bytes);
    }
    (layout, bytes)
}

/// Pack an RGBA8 texture with the supplied sampler into `(layout, bytes)`.
pub(crate) fn pack_rgba_texture(size: [u32; 2], rgba: &[u8], sampler: TextureSampler) -> Vec<u32> {
    let generate_mipmaps = sampler.generate_mipmaps;
    let flags = u32::from(generate_mipmaps) | (u32::from(sampler.srgb) << 1);
    let [width, height] = size;
    vec![
        0,
        width,
        height,
        1,
        sampler.wrap_s,
        sampler.wrap_t,
        sampler.min_filter,
        sampler.mag_filter,
        sampler.anisotropy,
        flags,
        width,
        height,
        rgba.len() as u32,
    ]
}

/// Decode a pack texture while preserving DDS BC1/BC2/BC3 blocks and mip chains.
pub(crate) fn decode_texture(path: &str, bytes: &[u8]) -> Result<DecodedTexture, String> {
    let suffix = path
        .rsplit('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    match suffix.as_str() {
        "dds" => {
            let data = textures::dds(bytes)?;
            let word = |offset| u32::from_le_bytes(data[offset..offset + 4].try_into().unwrap());
            let kind = word(0);
            let width = word(4);
            let height = word(8);
            let mip_count = word(12) as usize;
            let total_levels = word(20) as usize;
            if kind > 3 || width == 0 || height == 0 || mip_count == 0 {
                return Err("Unsupported DDS format".into());
            }
            let max_mips = (width.max(height).ilog2() as usize + 1).min(13);
            let count = mip_count.min(total_levels).min(max_mips);
            let mut cursor = 24 + total_levels * 12;
            let mut levels = Vec::with_capacity(count);
            for level in 0..count {
                let header_at = 24 + level * 12;
                let mw = word(header_at);
                let mh = word(header_at + 4);
                let len = word(header_at + 8) as usize;
                let expected_w = (width >> level).max(1);
                let expected_h = (height >> level).max(1);
                if mw != expected_w || mh != expected_h || cursor + len > data.len() {
                    if level == 0 {
                        return Err("DDS base mip dimensions invalid".into());
                    }
                    break;
                }
                levels.push(([mw, mh], data[cursor..cursor + len].to_vec()));
                cursor += len;
            }
            Ok(DecodedTexture {
                kind,
                width,
                height,
                levels,
            })
        }
        "tga" | "png" => {
            let ([width, height], rgba) = decode_image(path, bytes)?;
            Ok(DecodedTexture {
                kind: 0,
                width,
                height,
                levels: vec![([width, height], rgba)],
            })
        }
        _ => Err(format!("Unsupported texture format: {path}")),
    }
}

pub(crate) fn decode_image(path: &str, bytes: &[u8]) -> Result<([u32; 2], Vec<u8>), String> {
    let suffix = path
        .rsplit('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let packet = match suffix.as_str() {
        "dds" => {
            let data = textures::dds(bytes)?;
            let word = |offset| u32::from_le_bytes(data[offset..offset + 4].try_into().unwrap());
            let (kind, width, height) = (word(0), word(4), word(8));
            let start = 24 + word(20) as usize * 12;
            let mip = &data[start..start + word(32) as usize];
            let rgba = match kind {
                0 => mip.to_vec(),
                1..=3 => image_codecs::decode_dxt(
                    mip,
                    width as usize,
                    height as usize,
                    ["", "DXT1", "DXT3", "DXT5"][kind as usize],
                )?,
                _ => return Err("Unsupported DDS format".into()),
            };
            return Ok(([width, height], rgba));
        }
        "tga" => textures::tga(bytes)?,
        "png" => {
            let (width, height, rgba) = image_codecs::decode_png(bytes)?;
            return Ok(([width, height], rgba));
        }
        _ => return Err(format!("Unsupported texture format: {path}")),
    };
    let width = u32::from_le_bytes(packet[..4].try_into().unwrap());
    let height = u32::from_le_bytes(packet[4..8].try_into().unwrap());
    Ok(([width, height], packet[8..].to_vec()))
}

pub(crate) fn load_common_plate(client: &mut Client<'_>) -> Option<([u32; 2], Vec<u8>)> {
    let candidates = [
        "kart_/common/commonPlate@zz.png",
        "kart/common/commonPlate@zz.png",
        "kart_/common/commonPlate@cn.png",
        "kart/common/commonPlate@cn.png",
    ]
    .map(str::to_owned);
    let (path, bytes) = client.find_first(&candidates).ok().flatten()?;
    let (size, pixels) = decode_image(&path, &bytes).ok()?;
    (size == [45, 20] && pixels.len() == 45 * 20 * 4).then_some((size, pixels))
}

pub(crate) fn load_fixed_plate(
    client: &mut Client<'_>,
    model: &str,
) -> Result<Option<([u32; 2], Vec<u8>)>, String> {
    let paths = ["stuff2_", "stuff2"].map(|root| format!("{root}/plate/texture/{model}.png"));
    client
        .find_first(&paths)?
        .map(|(path, bytes)| decode_image(&path, &bytes))
        .transpose()
}

pub(crate) fn stamp_plate(
    rgba: &mut [u8],
    size: [u32; 2],
    primary: u32,
    plate: Option<&([u32; 2], Vec<u8>)>,
) {
    if !rgba
        .chunks_exact(4)
        .any(|pixel| pixel == [0, 0, 255, 255] || pixel == [0, 255, 255, 255])
    {
        return;
    }
    let [width, height] = size.map(|value| value as usize);
    let stride = width * 4;
    let primary_rgba = [
        ((primary >> 16) & 255) as u8,
        ((primary >> 8) & 255) as u8,
        (primary & 255) as u8,
        255,
    ];
    let mut y = 0;
    while y < height {
        let mut x = 0;
        while x < width {
            let at = y * stride + x * 4;
            if rgba[at..at + 4] == [0, 0, 255, 255] {
                if let Some(([plate_width, plate_height], pixels)) = plate {
                    let plate_width = *plate_width as usize;
                    let plate_height = *plate_height as usize;
                    for row in 0..plate_height.min(height - y) {
                        let copy_width = plate_width.min(width - x);
                        let destination = (y + row) * stride + x * 4;
                        let source = row * plate_width * 4;
                        rgba[destination..destination + copy_width * 4]
                            .copy_from_slice(&pixels[source..source + copy_width * 4]);
                    }
                    x += plate_width;
                    continue;
                }
                for row in 0..20usize.min(height - y) {
                    let copy_width = 45usize.min(width - x);
                    let destination = (y + row) * stride + x * 4;
                    for pixel in rgba[destination..destination + copy_width * 4].chunks_exact_mut(4)
                    {
                        pixel.copy_from_slice(&[0, 0, 0, 255]);
                    }
                }
                x += 45;
                continue;
            }
            if rgba[at..at + 4] == [0, 255, 255, 255] {
                rgba[at..at + 4].copy_from_slice(&primary_rgba);
            }
            x += 1;
        }
        y += 1;
    }
}

pub(crate) fn compose_layered_actor(
    client: &mut Client<'_>,
    mask_path: &str,
    detail_candidates: &[String],
    alternate_path: Option<&str>,
    paint: Option<ActorPaint>,
    plate: Option<&([u32; 2], Vec<u8>)>,
    secondary: Option<[u32; 2]>,
) -> Result<([u32; 2], Vec<u8>, String), String> {
    const FALLBACK_PRIMARY: u32 = 0xffffba00;
    const FALLBACK_HIGHLIGHT: u32 = 0xffffff00;
    let (primary, highlight) = paint
        .map(|p| (p.primary, p.highlight))
        .unwrap_or((FALLBACK_PRIMARY, FALLBACK_HIGHLIGHT));

    let Some((path, bytes)) = client.find_first(detail_candidates)? else {
        let mask_bytes = client
            .find(mask_path)?
            .ok_or_else(|| format!("Missing actor texture {mask_path}"))?;
        let (size, rgba) = decode_image(mask_path, &mask_bytes)?;
        return Ok((size, rgba, mask_path.to_owned()));
    };
    let (size, detail) = decode_image(&path, &bytes)?;
    let mut rgba = if let Some(mask_bytes) = client.find(mask_path)? {
        let (mask_size, mask_rgba) = decode_image(mask_path, &mask_bytes)?;
        if mask_size != size {
            return Err(format!("{mask_path} and {path} have different dimensions"));
        }
        let alternate = alternate_path
            .map(|p| client.find(p).map(|b| b.map(|bytes| (p, bytes))))
            .transpose()?
            .flatten();
        if let Some((alt_path, alt_bytes)) = alternate {
            let (alt_size, alt) = decode_image(alt_path, &alt_bytes)?;
            if alt_size == size {
                let [second, second_high] = secondary.unwrap_or([primary, highlight]);
                textures::compose_kart(
                    &mask_rgba,
                    &detail,
                    &alt,
                    primary,
                    highlight,
                    second,
                    second_high,
                )?
            } else if secondary == Some([0, 0]) {
                // Some legacy karts ship an incompatible optional overlay
                // without a secondary palette. The primary layers still fit.
                textures::compose_character(&mask_rgba, &detail, primary, highlight)?
            } else {
                return Err(format!(
                    "{alt_path} has different dimensions from the kart body"
                ));
            }
        } else {
            textures::compose_character(&mask_rgba, &detail, primary, highlight)?
        }
    } else {
        detail
    };
    stamp_plate(&mut rgba, size, primary, plate);
    Ok((size, rgba, path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn authored_sampler_preserves_address_filter_anisotropy_mip_and_srgb() {
        // Mirror U (2), Clamp V (3), Point min (1), Point mag (1), Linear mip (2), sRGB on.
        let nearest_clamp = TextureSampler::from_authored(
            Some(2),
            Some(3),
            Some(1),
            Some(1),
            Some(2),
            Some(8),
            true,
        );
        assert_eq!(nearest_clamp.wrap_s, 1002);
        assert_eq!(nearest_clamp.wrap_t, 1001);
        assert_eq!(nearest_clamp.min_filter, 1005); // NearestMipmapLinear
        assert_eq!(nearest_clamp.mag_filter, 1003); // Nearest
        assert_eq!(nearest_clamp.anisotropy, 1); // not anisotropic filter mode
        assert!(nearest_clamp.generate_mipmaps);
        assert!(nearest_clamp.srgb);

        let rgba = DecodedTexture {
            kind: 0,
            width: 2,
            height: 2,
            levels: vec![([2, 2], vec![255u8; 16])],
        };
        let (layout, bytes) = pack_texture(&rgba, nearest_clamp);
        assert_eq!(
            layout,
            vec![0, 2, 2, 1, 1002, 1001, 1005, 1003, 1, 3, 2, 2, 16]
        );
        assert_eq!(bytes.len(), 16);

        // Anisotropic min (3), Linear mag (2), Point mip (1), maxAnisotropy=4, linear color.
        let aniso = TextureSampler::from_authored(
            Some(1),
            Some(1),
            Some(3),
            Some(2),
            Some(1),
            Some(4),
            false,
        );
        assert_eq!(aniso.wrap_s, 1000);
        assert_eq!(aniso.wrap_t, 1000);
        assert_eq!(aniso.min_filter, 1007); // LinearMipmapNearest
        assert_eq!(aniso.mag_filter, 1006); // Linear
        assert_eq!(aniso.anisotropy, 4);
        assert!(aniso.generate_mipmaps);
        assert!(!aniso.srgb);

        // Pre-baked BC1 texture with 2 mip levels must NOT set generate_mipmaps flag.
        let bc1 = DecodedTexture {
            kind: 1,
            width: 4,
            height: 4,
            levels: vec![([4, 4], vec![0u8; 8]), ([2, 2], vec![0u8; 8])],
        };
        let (bc_layout, bc_bytes) = pack_texture(&bc1, aniso);
        assert_eq!(
            bc_layout,
            vec![1, 4, 4, 2, 1000, 1000, 1007, 1006, 4, 0, 4, 4, 8, 2, 2, 8]
        );
        assert_eq!(bc_bytes.len(), 16);
    }

    #[test]
    fn dds_decoder_preserves_compressed_kind_and_mip_chain() {
        // Construct a minimal valid 4x4 DXT1 DDS with 3 mip levels (4x4, 2x2, 1x1).
        let mut dds = vec![0u8; 128 + 8 * 3];
        dds[0..4].copy_from_slice(&0x20534444u32.to_le_bytes()); // "DDS "
        dds[4..8].copy_from_slice(&124u32.to_le_bytes()); // dwSize
        dds[8..12].copy_from_slice(&(0x1 | 0x2 | 0x4 | 0x1000 | 0x20000u32).to_le_bytes());
        dds[12..16].copy_from_slice(&4u32.to_le_bytes()); // height
        dds[16..20].copy_from_slice(&4u32.to_le_bytes()); // width
        dds[28..32].copy_from_slice(&3u32.to_le_bytes()); // mipmapCount
        dds[84..88].copy_from_slice(&0x31545844u32.to_le_bytes()); // "DXT1"
        dds[128..136].fill(0xAA);
        dds[136..144].fill(0xBB);
        dds[144..152].fill(0xCC);

        let decoded = decode_texture("track/road.dds", &dds).unwrap();
        assert_eq!(decoded.kind, 1);
        assert_eq!(decoded.width, 4);
        assert_eq!(decoded.height, 4);
        assert_eq!(decoded.levels.len(), 3);
        assert_eq!(decoded.levels[0].0, [4, 4]);
        assert_eq!(decoded.levels[1].0, [2, 2]);
        assert_eq!(decoded.levels[2].0, [1, 1]);
        assert_eq!(decoded.levels[0].1, vec![0xAA; 8]);
        assert_eq!(decoded.levels[1].1, vec![0xBB; 8]);
        assert_eq!(decoded.levels[2].1, vec![0xCC; 8]);
    }
}
