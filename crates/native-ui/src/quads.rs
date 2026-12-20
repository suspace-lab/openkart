//! NativeUI quad descriptor encoding, validation, and vertex expansion.
use crate::color::parse_css_color;
use serde_json::{json, Value};

pub const STRIDE: usize = 128;
pub const CAPACITY: usize = 64;

pub fn json_f64_array<const N: usize>(value: &Value) -> Option<[f64; N]> {
    let arr = value.as_array()?;
    if arr.len() < N {
        return None;
    }
    let mut out = [0.0; N];
    for (slot, item) in out.iter_mut().zip(arr.iter()) {
        *slot = item.as_f64()?;
    }
    Some(out)
}

/// Encodes a single NativeUI 128-byte quad descriptor.
pub fn encode(
    rect: [f64; 4],
    matrix: [f64; 6],
    uv: [f64; 4],
    color: [f64; 4],
    clip: [f64; 4],
) -> Option<[u8; STRIDE]> {
    if rect[2] == 0.0 || rect[3] == 0.0 || clip[2] <= 0.0 || clip[3] <= 0.0 || color[3] <= 0.0 {
        return None;
    }
    let mut bytes = [0u8; STRIDE];
    for (slot, v) in bytes[..80]
        .chunks_exact_mut(8)
        .zip(rect.into_iter().chain(matrix))
    {
        slot.copy_from_slice(&v.to_le_bytes());
    }
    for (slot, v) in bytes[80..].chunks_exact_mut(4).zip([
        uv[0],
        uv[1],
        uv[2],
        uv[3],
        color[0],
        color[1],
        color[2],
        color[3],
        clip[0].floor(),
        clip[1].floor(),
        (clip[0] + clip[2]).ceil(),
        (clip[1] + clip[3]).ceil(),
    ]) {
        slot.copy_from_slice(&(v as f32).to_le_bytes());
    }
    Some(bytes)
}

/// Encodes an `"image"` raster request row against an uploaded texture's size.
pub fn encode_image_request(row: &Value, iw: f64, ih: f64) -> Option<[u8; STRIDE]> {
    encode_image(
        json_f64_array(&row["args"])?,
        json_f64_array(&row["matrix"])?,
        json_f64_array(&row["clip"])?,
        row["alpha"].as_f64().unwrap_or(1.),
        iw,
        ih,
    )
}

pub(crate) fn encode_image(
    [mut sx, mut sy, mut sw, mut sh, mut dx, mut dy, mut dw, mut dh]: [f64; 8],
    matrix: [f64; 6],
    clip: [f64; 4],
    alpha: f64,
    iw: f64,
    ih: f64,
) -> Option<[u8; STRIDE]> {
    if iw <= 0. || ih <= 0. {
        return None;
    }
    if sw < 0.0 {
        sx += sw;
        sw = -sw;
    }
    if sh < 0.0 {
        sy += sh;
        sh = -sh;
    }
    if dw < 0.0 {
        dx += dw;
        dw = -dw;
    }
    if dh < 0.0 {
        dy += dh;
        dh = -dh;
    }
    let cx0 = sx.clamp(0.0, iw);
    let cy0 = sy.clamp(0.0, ih);
    let cx1 = (sx + sw).clamp(0.0, iw);
    let cy1 = (sy + sh).clamp(0.0, ih);
    if cx1 <= cx0 || cy1 <= cy0 || sw == 0.0 || sh == 0.0 {
        return None;
    }
    let rx = dx + (cx0 - sx) * dw / sw;
    let ry = dy + (cy0 - sy) * dh / sh;
    let rw = (cx1 - cx0) * dw / sw;
    let rh = (cy1 - cy0) * dh / sh;
    encode(
        [rx, ry, rw, rh],
        matrix,
        [cx0 / iw, cy0 / ih, cx1 / iw, cy1 / ih],
        [1.0, 1.0, 1.0, alpha],
        clip,
    )
}

/// Encodes a `"fill"` raster request row using the shared CSS color parser.
pub fn encode_fill_request(row: &Value) -> Result<Option<[u8; STRIDE]>, String> {
    let style = row["source"].as_str().unwrap_or_default();
    let color = parse_css_color(style)?;
    let Some(rect) = json_f64_array::<4>(&row["args"]) else {
        return Err("invalid UI fill request args".into());
    };
    let Some(matrix) = json_f64_array::<6>(&row["matrix"]) else {
        return Err("invalid UI fill request matrix".into());
    };
    let Some(clip) = json_f64_array::<4>(&row["clip"]) else {
        return Err("invalid UI fill request clip".into());
    };
    let alpha = row["alpha"].as_f64().unwrap_or(1.0);
    Ok(encode(
        rect,
        matrix,
        [0.0, 0.0, 1.0, 1.0],
        [color[0], color[1], color[2], color[3] * alpha],
        clip,
    ))
}

/// Builds a retained `"solid"` source asset response using the shared CSS color parser.
pub fn encode_solid_response(key: &str, white_image: u32, style: &str) -> Result<Value, String> {
    let color = parse_css_color(style)?;
    Ok(encode_source_response(key, white_image, [1, 1], color))
}

/// Builds a retained `"source"` asset response for a bound GPU image.
pub fn encode_source_response(key: &str, image: u32, size: [u32; 2], color: [f64; 4]) -> Value {
    json!({
        "key": key,
        "image": image,
        "allocation": 1,
        "width": f64::from(size[0]),
        "height": f64::from(size[1]),
        "imageWidth": f64::from(size[0]),
        "imageHeight": f64::from(size[1]),
        "x": 0.0,
        "y": 0.0,
        "premultiplied": 0,
        "topDown": true,
        "color": color,
    })
}

pub fn expand(bytes: &[u8]) -> Result<Vec<f32>, String> {
    if bytes.is_empty() || bytes.len() % STRIDE != 0 || bytes.len() / STRIDE > CAPACITY {
        return Err("UI quad descriptor count".into());
    }
    let mut vertices = Vec::with_capacity(bytes.len() / STRIDE * 48);
    for row in bytes.chunks_exact(STRIDE) {
        let d: [f64; 10] =
            std::array::from_fn(|i| f64::from_le_bytes(row[i * 8..i * 8 + 8].try_into().unwrap()));
        let f: [f32; 12] = std::array::from_fn(|i| {
            f32::from_le_bytes(row[80 + i * 4..84 + i * 4].try_into().unwrap())
        });
        if d.iter().any(|n| !n.is_finite()) || f.iter().any(|n| !n.is_finite()) {
            return Err("Nonfinite UI quad descriptor".into());
        }
        let [x, y, w, h, a, b, c, e, tx, ty] = d;
        for (i, (px, py)) in [(x, y), (x + w, y), (x + w, y + h), (x, y + h)]
            .into_iter()
            .enumerate()
        {
            vertices.extend([
                (a * px + c * py + tx) as f32,
                (b * px + e * py + ty) as f32,
                f[if i == 0 || i == 3 { 0 } else { 2 }],
                f[if i < 2 { 1 } else { 3 }],
            ]);
            vertices.extend_from_slice(&f[4..12]);
        }
    }
    if vertices.iter().any(|v| !v.is_finite()) {
        return Err("UI transformed vertex overflow".into());
    }
    Ok(vertices)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn solid_and_fill_encoders_preserve_css_rgba_alpha_and_named_colors() {
        let solid = encode_solid_response("@solid:rgba(255,0,0,1)", 7, "rgba(255, 0, 0, 1)")
            .unwrap();
        let color = json_f64_array::<4>(&solid["color"]).unwrap();
        assert!((color[0] - 1.0).abs() < 1e-6);
        assert!((color[1] - 0.0).abs() < 1e-6);
        assert!((color[2] - 0.0).abs() < 1e-6);
        assert!((color[3] - 1.0).abs() < 1e-6);

        let white = encode_solid_response("@solid:white", 7, "white").unwrap();
        assert_eq!(
            json_f64_array::<4>(&white["color"]).unwrap(),
            [1.0, 1.0, 1.0, 1.0]
        );

        let fill_row = json!({
            "kind": "fill",
            "source": "rgba(255, 0, 0, 0.5)",
            "args": [10.0, 20.0, 30.0, 40.0],
            "matrix": [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
            "clip": [0.0, 0.0, 800.0, 600.0],
            "alpha": 1.0,
        });
        let quad = encode_fill_request(&fill_row).unwrap().unwrap();
        let verts = expand(&quad).unwrap();
        assert_eq!(verts.len(), 48);
        // Vertex color occupies floats 4..8 of the first 12-float vertex.
        assert!((verts[4] - 1.0).abs() < 1e-6);
        assert!((verts[5] - 0.0).abs() < 1e-6);
        assert!((verts[6] - 0.0).abs() < 1e-6);
        assert!((verts[7] - 0.5).abs() < 1e-6);

        let transparent_row = json!({
            "kind": "fill",
            "source": "transparent",
            "args": [10.0, 20.0, 30.0, 40.0],
            "matrix": [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
            "clip": [0.0, 0.0, 800.0, 600.0],
            "alpha": 1.0,
        });
        assert!(encode_fill_request(&transparent_row).unwrap().is_none());

        let bad_row = json!({
            "kind": "fill",
            "source": "bogus-color",
            "args": [0.0, 0.0, 10.0, 10.0],
            "matrix": [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
            "clip": [0.0, 0.0, 800.0, 600.0],
            "alpha": 1.0,
        });
        assert!(encode_fill_request(&bad_row).is_err());
    }
}
