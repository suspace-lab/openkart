//! Destination meshes use track Z-up coordinates. The treasure course has
//! eight visually identical rings and no target index in its LevelContent.
use std::collections::BTreeMap;

#[derive(Clone, Copy)]
struct Ring {
    center: [f64; 3],
    radius: f64,
}
impl Ring {
    fn contains(self, p: [f64; 3]) -> bool {
        let [x, y, z] = self.center;
        (p[0] - x).hypot(p[2] - z) <= self.radius && (p[1] - y).abs() <= self.radius
    }
}
#[derive(Default)]
pub(super) struct Zone {
    rings: Vec<Ring>,
    target: usize,
    since: Option<f64>,
}
#[derive(Default, Clone, Debug, serde::Serialize)]
pub struct Status {
    pub candidates: usize,
    pub wrong_ring: bool,
    pub held_ms: u32,
}
impl Zone {
    pub fn bind(&mut self, graph: &openkart_resources::AssetGraph) -> Result<(), String> {
        let mut rings = BTreeMap::new();
        for n in graph
            .object_ids()
            .into_iter()
            .filter_map(|id| graph.track_node_view(id))
        {
            let name = n.name().split('@').next().unwrap_or_default();
            let Some(suffix) = name.strip_prefix("redzone") else {
                continue;
            };
            let key = match suffix {
                "" => 0,
                "001" | "002" | "003" | "004" | "005" | "006" | "007" | "008" => {
                    suffix.as_bytes()[2] - b'0'
                }
                _ => continue,
            };
            let t = n.transform();
            let [a, b] = n.bounds();
            let [x, y, z] = t.translation;
            let center = [x, z, -y];
            let radius =
                ((b[0] - a[0]) * t.scale[0].abs()).min((b[1] - a[1]) * t.scale[1].abs()) / 2.;
            if !(radius > 0. && radius.is_finite() && center.iter().all(|x| x.is_finite()))
                || rings.insert(key, Ring { center, radius }).is_some()
            {
                return Err("invalid destination ring".into());
            }
        }
        if !(rings.keys().copied().eq([0]) || rings.keys().copied().eq(1..=8)) {
            return Err("missing or incomplete destination rings".into());
        }
        self.rings = rings.into_values().collect();
        self.reset();
        Ok(())
    }
    pub fn reset(&mut self) {
        self.since = None;
        // Local approximation of the hidden choice. Never accept all eight.
        self.target = if self.rings.len() > 1 {
            rand::random_range(0..self.rings.len())
        } else {
            0
        };
    }
    pub fn update(&mut self, p: [f64; 3], ms: f64) -> Status {
        let inside = self.rings[self.target].contains(p);
        let mut s = Status {
            candidates: self.rings.len(),
            ..Default::default()
        };
        if inside {
            s.held_ms = (ms - *self.since.get_or_insert(ms)) as u32;
        } else {
            self.since = None;
            s.wrong_ring = self.rings.iter().any(|r| r.contains(p));
        }
        s
    }
}
#[test]
fn only_one_ring_counts_and_time_must_be_continuous() {
    for target in 0..8 {
        let mut z = Zone {
            rings: (0..8)
                .map(|i| Ring {
                    center: [10. * i as f64, 0., 0.],
                    radius: 3.,
                })
                .collect(),
            target,
            since: None,
        };
        let p = z.rings[target].center;
        for i in 0..8 {
            let q = z.rings[i].center;
            assert_eq!(z.update(q, 0.).wrong_ring, i != target);
        }
        z.update(p, 0.);
        assert_eq!(z.update(p, 2999.).held_ms, 2999);
        assert_eq!(z.update([p[0], 4., 0.], 3000.).held_ms, 0);
        assert_eq!(z.update(p, 3100.).held_ms, 0);
        assert_eq!(z.update(p, 6100.).held_ms, 3000);
        z.reset();
        assert!(z.since.is_none());
    }
}

#[cfg(test)]
impl Zone {
    pub(super) fn test_centers(&self) -> ([f64; 3], Option<[f64; 3]>) {
        (
            self.rings[self.target].center,
            self.rings
                .iter()
                .enumerate()
                .find(|(i, _)| *i != self.target)
                .map(|(_, r)| r.center),
        )
    }
}
