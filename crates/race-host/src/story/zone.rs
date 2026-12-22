//! Destination meshes use track Z-up coordinates. The treasure course has
//! eight visually identical rings and no target index in its LevelContent.
use rand::{rngs::SmallRng, Rng, SeedableRng};
use std::collections::BTreeMap;

#[derive(Clone, Copy)]
struct Ring {
    center: [f64; 3],
}
impl Ring {
    fn contains(self, p: [f64; 3]) -> bool {
        let [x, y, z] = self.center;
        (p[0] - x).hypot(p[1] - y).hypot(p[2] - z) <= 13.
    }
}
#[derive(Default)]
pub(super) struct Zone {
    rings: Vec<Ring>,
    target: usize,
    rng: Option<SmallRng>,
    anchor: u32,
    counting: bool,
}
#[derive(Default, Clone, Debug, serde::Serialize)]
pub struct Status {
    pub candidates: usize,
    pub wrong_ring: bool,
    pub held_ms: u32,
    #[serde(skip)]
    pub(super) counting: bool,
    #[serde(skip)]
    pub(super) cleared: bool,
}
impl Status {
    #[cfg(any(feature = "desktop", test))]
    pub(crate) fn action_elapsed(&self) -> Option<u32> {
        self.held_ms.checked_sub(1500).filter(|_| self.counting)
    }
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
            let [x, y, z] = t.translation;
            let center = [x, z, -y];
            if !center.iter().all(|x| x.is_finite()) || rings.insert(key, Ring { center }).is_some()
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
    pub(super) fn set_seed(&mut self, seed: u64) {
        self.rng = Some(SmallRng::seed_from_u64(seed));
    }
    pub fn reset(&mut self) {
        self.anchor = 0;
        self.counting = false;
        // Local approximation of the hidden choice. Never accept all eight.
        self.target = if self.rings.len() > 1 {
            let range = 0..self.rings.len();
            match &mut self.rng {
                Some(rng) => rng.random_range(range),
                None => rand::random_range(range),
            }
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
            s.held_ms = (ms as u32).saturating_sub(self.anchor);
            if self.counting {
                s.cleared = s.held_ms > 4500;
            } else if s.held_ms > 1000 {
                self.counting = true;
            }
            s.counting = self.counting;
        } else {
            // P3563 measures from the last outside sample, not first entry.
            self.anchor = ms as u32;
            self.counting = false;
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
                    center: [30. * i as f64, 0., 0.],
                })
                .collect(),
            target,
            ..Default::default()
        };
        let p = z.rings[target].center;
        for i in 0..8 {
            let q = z.rings[i].center;
            assert_eq!(z.update(q, 0.).wrong_ring, i != target);
        }
        let edge = [p[0], 5., 12.];
        let outside = [p[0], 5.01, 12.];
        z.update(outside, 100.);
        assert!(!z.update(edge, 1100.).counting);
        assert!(z.update(edge, 1101.).counting);
        assert_eq!(z.update(edge, 1599.).action_elapsed(), None);
        assert_eq!(z.update(edge, 1600.).action_elapsed(), Some(0));
        assert!(!z.update(edge, 4600.).cleared);
        assert!(z.update(edge, 4601.).cleared);
        assert_eq!(z.update(outside, 4700.).action_elapsed(), None);
        z.update(outside, 4900.);
        assert_eq!(z.update(p, 5000.).held_ms, 100);
        assert!(!z.update(p, 5900.).counting);
        assert!(z.update(p, 5901.).counting);
        z.reset();
        assert!(!z.counting);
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

#[test]
fn seeded_resets_replay_valid_targets() {
    for count in [1, 8] {
        let mut zone = Zone {
            rings: vec![Ring { center: [0.; 3] }; count],
            ..Default::default()
        };
        let mut sequence = |seed| {
            zone.set_seed(seed);
            std::array::from_fn::<_, 128, _>(|_| {
                zone.reset();
                assert!(zone.target < count);
                zone.target
            })
        };
        let first = sequence(42);
        assert_eq!(first, sequence(42));
        if count == 8 {
            assert_ne!(first, sequence(43));
            assert!((0..8).all(|i| first.contains(&i)));
        } else {
            assert_eq!(first, [0; 128]);
        }
    }
}
