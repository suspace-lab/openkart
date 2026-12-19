//! Per-view resident draw storage admission, independent of map/car identity.
// Includes the expanded CPU rows/matrices and three 256-byte GPU parameter banks.
pub const DRAW_BYTES_LIMIT: usize = 64 * 1024 * 1024;
pub const DRAW_BYTES: usize = std::mem::size_of::<crate::world_scene::Draw>()
    + std::mem::size_of::<[f64; 64]>()
    + 3 * std::mem::size_of::<[f64; 16]>()
    + std::mem::size_of::<[f64; 4]>()
    + 8 * std::mem::size_of::<usize>()
    + 3 * 256
    + 128 * 4;
pub fn draw_growth(current: usize, additional: usize) -> Result<usize, &'static str> {
    let count = current
        .checked_add(additional)
        .ok_or("Scene draw count overflow")?;
    let bytes = count
        .checked_mul(DRAW_BYTES)
        .ok_or("Scene draw byte overflow")?;
    if bytes > DRAW_BYTES_LIMIT {
        return Err("Scene draw resident memory budget");
    }
    Ok(bytes)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn heavy_scenes_are_admitted_by_storage_not_the_old_descriptor_count() {
        assert!(draw_growth(4096, 1).is_ok());
        assert!(draw_growth(8192, 1).is_ok());
        let max = DRAW_BYTES_LIMIT / DRAW_BYTES;
        assert!(draw_growth(max, 0).is_ok());
        assert!(draw_growth(max, 1).is_err());
    }
    #[test]
    fn oversized_and_overflowing_admission_fails_without_allocation() {
        assert!(draw_growth(usize::MAX, 1).is_err());
        assert!(draw_growth(0, usize::MAX).is_err());
    }
}
