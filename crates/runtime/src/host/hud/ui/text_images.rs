//! Whole text bitmaps belong to one HUD (one immutable font bank and device).
//! Source descriptors and published snapshots are the leases. No GPU handle
//! from this pool is stored in a host raster reply or shared with another tree.
use super::*;
use openkart_native_ui::color::parse_css_color_rgba8;

const HISTORY_IMAGES: usize = 256;
const HISTORY_BYTES: usize = 16 * 1024 * 1024;

struct Texture {
    id: u32,
    size: [u32; 2],
    used: u64,
    created: u64,
}

#[derive(Default)]
pub(in crate::host::hud) struct TextImages {
    entries: BTreeMap<String, Texture>,
    clock: u64,
    bytes: usize,
}

impl TextImages {
    pub(super) fn resolve(
        &mut self,
        key: &str,
        extra: &Value,
        fonts: &FontBank,
        upload: impl FnOnce([u32; 2], &[u8]) -> Result<u32, String>,
    ) -> Result<Option<(u32, [u32; 2])>, String> {
        self.clock += 1;
        if let Some(texture) = self.entries.get_mut(key) {
            texture.used = self.clock;
            return Ok(Some((texture.id, texture.size)));
        }
        let outline = extra["outline"]
            .as_str()
            .filter(|v| !v.trim().is_empty())
            .unwrap_or("transparent");
        let Some((size, rgba)) = fonts.rasterize_text(
            extra["font"].as_str().unwrap_or("default"),
            extra["text"].as_str().unwrap_or_default(),
            parse_css_color_rgba8(extra["fill"].as_str().unwrap_or("white"))?,
            parse_css_color_rgba8(outline)?,
        )?
        else {
            return Ok(None);
        };
        let id = upload(size, &rgba)?;
        self.bytes += rgba.len();
        self.entries.insert(
            key.to_owned(),
            Texture {
                id,
                size,
                used: self.clock,
                created: self.clock,
            },
        );
        Ok(Some((id, size)))
    }

    pub(super) fn checkpoint(&self) -> u64 {
        self.clock
    }

    pub(super) fn over_budget(&self) -> bool {
        self.entries.len() > HISTORY_IMAGES || self.bytes > HISTORY_BYTES
    }

    pub(super) fn rollback(
        &mut self,
        checkpoint: u64,
        mut remove: impl FnMut(u32) -> Result<(), String>,
    ) -> Result<(), String> {
        let mut fresh: Vec<_> = self
            .entries
            .iter()
            .filter(|(_, v)| v.created > checkpoint)
            .map(|(key, v)| (v.created, key.clone()))
            .collect();
        fresh.sort_unstable();
        for (_, key) in fresh.into_iter().rev() {
            self.remove(&key, &mut remove)?;
        }
        Ok(())
    }

    fn remove(
        &mut self,
        key: &str,
        remove: &mut impl FnMut(u32) -> Result<(), String>,
    ) -> Result<(), String> {
        remove(self.entries[key].id)?;
        let [w, h] = self.entries.remove(key).unwrap().size;
        self.bytes -= w as usize * h as usize * 4;
        Ok(())
    }

    pub(super) fn trim(
        &mut self,
        leased: &BTreeSet<u32>,
        free: usize,
        requests: usize,
        mut remove: impl FnMut(u32) -> Result<(), String>,
    ) -> Result<(), String> {
        let mut reserve = requests.saturating_sub(free);
        if reserve == 0 && !self.over_budget() {
            return Ok(());
        }
        let mut cold: Vec<_> = self
            .entries
            .iter()
            .filter(|(_, v)| !leased.contains(&v.id))
            .map(|(key, v)| (v.used, key.clone()))
            .collect();
        cold.sort_unstable();
        for (_, key) in cold {
            if reserve == 0 && !self.over_budget() {
                break;
            }
            self.remove(&key, &mut remove)?;
            reserve = reserve.saturating_sub(1);
        }
        Ok(())
    }

    pub(in crate::host::hud) fn dispose(self, renderer: &mut BevyRenderer) {
        for texture in self.entries.into_values() {
            let _ = renderer.port_remove(2, texture.id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_run_respects_capacity_pins_and_failed_upload_retry() {
        let mut fonts = FontBank::new();
        fonts.insert_bitmap("hud", super::super::tests::synthetic_bitmap_font());
        let mut images = TextImages::default();
        let mut live = BTreeSet::new();
        let mut pinned = BTreeSet::from([1]);
        for id in 1..=4096 {
            let extra =
                json!({"font":"hud","fill":"white","outline":"black","text":id.to_string()});
            let key = extra.to_string();
            let checkpoint = images.checkpoint();
            if id == 3 {
                assert!(images
                    .resolve(&key, &extra, &fonts, |_, _| Err("upload".into()))
                    .is_err());
                assert_eq!(images.entries.len(), 2);
                images
                    .resolve(&key, &extra, &fonts, |_, _| Ok(10000))
                    .unwrap();
                images
                    .rollback(checkpoint, |v| {
                        assert_eq!(v, 10000);
                        Ok(())
                    })
                    .unwrap();
            }
            let (image, _) = images
                .resolve(&key, &extra, &fonts, |_, _| {
                    assert!(live.insert(id));
                    Ok(id)
                })
                .unwrap()
                .unwrap();
            assert_eq!(image, id);
            pinned.insert(id);
            images
                .trim(&pinned, 2048 - live.len(), 0, |old| {
                    assert!(!pinned.contains(&old));
                    assert!(live.remove(&old));
                    Ok(())
                })
                .unwrap();
            if id != 1 {
                pinned.remove(&id);
            }
            assert!(live.contains(&1));
            assert!(live.len() <= HISTORY_IMAGES);
            assert_eq!(images.entries.len(), live.len());
        }
        images
            .trim(&pinned, 0, 20, |id| {
                assert!(live.remove(&id));
                Ok(())
            })
            .unwrap();
        assert_eq!(live.len(), HISTORY_IMAGES - 20);
        assert!(live.contains(&1));
    }
}
