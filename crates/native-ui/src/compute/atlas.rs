// Bounded, non-moving atlas allocation. Released regions can serve different
// sizes; splitting/merging free rectangles never changes live tile coordinates.
use std::collections::BTreeSet;
#[derive(Default)]
pub(super) struct PackPage {
    x: usize,
    y: usize,
    row: usize,
    pub(super) users: usize,
    free: Vec<[usize; 4]>,
    live: BTreeSet<[usize; 4]>,
}

/// None leaves all live atlas allocations intact; the host uses a dedicated image.
pub(super) fn allocate(pages: &mut Vec<PackPage>, w: usize, h: usize) -> Option<[usize; 3]> {
    let free = pages
        .iter()
        .enumerate()
        .flat_map(|(index, page)| {
            page.free.iter().enumerate().filter_map(move |(at, tile)| {
                (tile[2] >= w && tile[3] >= h).then_some((tile[2] * tile[3], index, at))
            })
        })
        .min();
    if let Some((_, index, at)) = free {
        let page = &mut pages[index];
        let [x, y, fw, fh] = page.free.remove(at);
        // Each reusable rectangle owns its two-pixel gutter as well as content.
        let mut push = |x, y, width, height| {
            if width >= 3 && height >= 3 {
                page.free.push([x, y, width - 2, height - 2]);
            }
        };
        if fw - w > fh - h {
            push(x + w + 2, y, fw - w, fh + 2);
            push(x, y + h + 2, w + 2, fh - h);
        } else {
            push(x + w + 2, y, fw - w, h + 2);
            push(x, y + h + 2, fw + 2, fh - h);
        }
        page.live.insert([x, y, w, h]);
        page.users = page.live.len();
        return Some([index + 1, x, y]);
    }
    let padded_w = w + 2;
    let padded_h = h + 2;
    let index = pages
        .iter()
        .position(|page| {
            if page.x + padded_w > 1024 {
                page.y + page.row + padded_h <= 1024
            } else {
                page.y + padded_h <= 1024
            }
        })
        .unwrap_or(pages.len());
    if index == pages.len() {
        if pages.len() >= 8 {
            return None;
        }
        pages.push(PackPage::default());
    }
    let page = &mut pages[index];
    if page.x + padded_w > 1024 {
        page.x = 0;
        page.y += page.row;
        page.row = 0;
    }
    let tile = [index + 1, page.x + 1, page.y + 1];
    page.x += padded_w;
    page.row = page.row.max(padded_h);
    page.live.insert([page.x - padded_w + 1, page.y + 1, w, h]);
    page.users = page.live.len();
    Some(tile)
}

impl PackPage {
    pub(super) fn release(&mut self, tile: [usize; 4]) -> Result<(), &'static str> {
        if !self.live.remove(&tile) {
            return Err("Unowned UI atlas tile");
        }
        self.users = self.live.len();
        if self.users == 0 {
            self.x = 0;
            self.y = 0;
            self.row = 0;
            self.free.clear();
            return Ok(());
        }
        let mut region = tile;
        let mut at = 0;
        // Scan the freed region’s neighbors rather than all pairs on every
        // glyph release; merging never moves any live allocation.
        while at < self.free.len() {
            if let Some(joined) = join(region, self.free[at]) {
                self.free.swap_remove(at);
                region = joined;
                at = 0;
            } else {
                at += 1;
            }
        }
        self.free.push(region);
        Ok(())
    }
}

fn join(mut a: [usize; 4], mut b: [usize; 4]) -> Option<[usize; 4]> {
    if a[0] > b[0] {
        std::mem::swap(&mut a, &mut b);
    }
    if a[1] == b[1] && a[3] == b[3] && a[0] + a[2] + 2 == b[0] {
        return Some([a[0], a[1], a[2] + b[2] + 2, a[3]]);
    }
    if a[1] > b[1] {
        std::mem::swap(&mut a, &mut b);
    }
    if a[0] == b[0] && a[2] == b[2] && a[1] + a[3] + 2 == b[1] {
        return Some([a[0], a[1], a[2], a[3] + b[3] + 2]);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    fn free(pages: &mut [PackPage], tile: [usize; 3], w: usize, h: usize) {
        pages[tile[0] - 1]
            .release([tile[1], tile[2], w, h])
            .unwrap();
    }
    #[test]
    fn full_atlas_does_not_mutate_live_tiles() {
        let mut pages = Vec::new();
        for page in 1..=8 {
            assert_eq!(allocate(&mut pages, 512, 512), Some([page, 1, 1]));
        }
        let before: Vec<_> = pages
            .iter()
            .map(|p| (p.x, p.y, p.row, p.users, p.live.clone()))
            .collect();
        for _ in 0..32 {
            assert_eq!(allocate(&mut pages, 512, 512), None);
        }
        assert_eq!(pages.len(), 8);
        assert_eq!(
            before,
            pages
                .iter()
                .map(|p| (p.x, p.y, p.row, p.users, p.live.clone()))
                .collect::<Vec<_>>()
        );
        assert_eq!(allocate(&mut pages, 16, 16), Some([1, 515, 1]));
    }
    #[test]
    fn mixed_sizes_reuse_and_merge_a_region_while_skin_stays_live() {
        let mut pages = Vec::new();
        let big = allocate(&mut pages, 510, 510).unwrap();
        let skin = allocate(&mut pages, 510, 510).unwrap();
        free(&mut pages, big, 510, 510);
        for _ in 0..100 {
            let small: Vec<_> = (0..4)
                .map(|_| allocate(&mut pages, 254, 254).unwrap())
                .collect();
            assert!(small.iter().all(|t| t[0] == 1));
            for tile in small {
                free(&mut pages, tile, 254, 254);
            }
            let restored = allocate(&mut pages, 510, 510).unwrap();
            assert_eq!(restored, big);
            free(&mut pages, restored, 510, 510);
        }
        assert_eq!(pages.len(), 1);
        assert!(pages[0].live.contains(&[skin[1], skin[2], 510, 510]));
    }
    #[test]
    fn bad_free_cannot_corrupt_a_live_page() {
        let mut pages = Vec::new();
        let tile = allocate(&mut pages, 128, 128).unwrap();
        let other = allocate(&mut pages, 128, 128).unwrap();
        assert!(pages[0].release([tile[1], tile[2], 127, 128]).is_err());
        assert_eq!(pages[0].users, 2);
        free(&mut pages, tile, 128, 128);
        assert!(pages[0].release([tile[1], tile[2], 128, 128]).is_err());
        assert_eq!(pages[0].users, 1);
        free(&mut pages, other, 128, 128);
        assert_eq!(allocate(&mut pages, 1022, 1022), Some([1, 1, 1]));
    }
    #[test]
    fn variable_size_churn_never_overlaps_live_content_or_gutters() {
        let mut pages = Vec::new();
        let mut live = Vec::new();
        let mut seed = 73u32;
        for _ in 0..4000 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            if !live.is_empty() && seed % 3 == 0 {
                let index = seed as usize % live.len();
                let (tile, w, h) = live.swap_remove(index);
                free(&mut pages, tile, w, h);
            } else {
                let w = (seed as usize % 250) + 1;
                let h = ((seed >> 8) as usize % 100) + 1;
                if let Some(tile) = allocate(&mut pages, w, h) {
                    assert!(tile[1] > 0 && tile[2] > 0 && tile[1] + w < 1024 && tile[2] + h < 1024);
                    for &(other, ow, oh) in &live {
                        if tile[0] == other[0] {
                            assert!(
                                tile[1] + w + 2 <= other[1]
                                    || other[1] + ow + 2 <= tile[1]
                                    || tile[2] + h + 2 <= other[2]
                                    || other[2] + oh + 2 <= tile[2]
                            );
                        }
                    }
                    live.push((tile, w, h));
                }
            }
            assert!(pages.len() <= 8);
        }
        for (tile, w, h) in live {
            free(&mut pages, tile, w, h);
        }
        assert!(pages.iter().all(|p| p.users == 0 && p.free.is_empty()));
    }
}
