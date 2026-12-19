//! Original TL, BL, TR, BR vertex order; no shader or depth algorithm changes.
// Optimization note (hud-vertex-scratch): owned expansion enters the validated Port
// upload path with independent draw snapshots. Reusable scratch / direct arena
// writes are NOT_MEASURED; verify multiple updates, rollback, growth and restore.
pub fn expand(
    corners: &[f32],
    depth: f32,
    position: usize,
    uv: usize,
) -> Result<Vec<f32>, &'static str> {
    if corners.len() % 12 != 0
        || corners.len() > 4096 * 12
        || !depth.is_finite()
        || corners.iter().any(|v| !v.is_finite())
        || !matches!((position, uv), (0, 3) | (2, 0) | (0, usize::MAX))
    {
        return Err("Invalid HUD geometry");
    }
    let stride = if uv == usize::MAX { 3 } else { 5 };
    let mut out = vec![0.; corners.len() / 12 * 4 * stride];
    for (i, q) in corners.chunks_exact(12).enumerate() {
        for v in 0..4 {
            let at = (i * 4 + v) * stride;
            out[at + position..at + position + 3].copy_from_slice(&[q[v * 2], q[v * 2 + 1], depth]);
            if stride == 5 {
                out[at + uv..at + uv + 2].copy_from_slice(&[
                    q[if v < 2 { 8 } else { 10 }],
                    q[if v % 2 == 0 { 9 } else { 11 }],
                ]);
            }
        }
    }
    Ok(out)
}
