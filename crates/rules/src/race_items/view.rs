//! Snapshot projection for a local viewer or a skipped network frame.
use super::*;
use crate::item_presentation::Mat4;
use serde::Deserialize;
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Visible {
    pub cast: u64,
    pub item: Item,
    pub phase: String,
    pub owner: usize,
    pub target: usize,
    pub at: u32,
    pub until: u32,
    pub flight: Option<Mat4>,
    pub ground: Option<Mat4>,
    pub from: Point,
}
impl PhaseEvent {
    pub(super) fn recent(&self, now: u32) -> bool {
        // Keep longer-lived transitions across skipped snapshots. Transient
        // sound cues still have the original half-second horizon.
        let retained = match self.phase.as_str() {
            "cloudScreen" => {
                return now.saturating_sub(self.time) <= self.cloud_ms.unwrap_or(cloud::SCREEN_MS)
            }
            "set" => self.anchor.is_some(),
            "hit" | "small" => true,
            "use" => matches!(self.item, Some(Item::Ufo | Item::Magnet)),
            _ => false,
        };
        now.saturating_sub(self.time) <= if retained { 6000 } else { 500 }
    }
}
/// Self-contained live stages and a short phase history survive skipped network
/// frames. The pack, geometry and physics controllers stay local.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ItemView {
    pub now: u32,
    pub active: Vec<Visible>,
    pub cues: Vec<PhaseEvent>,
    pub taken: Vec<u32>,
    pub allies: [u8; 8],
    pub aims: [Aim; 8],
    #[serde(default, skip_serializing_if = "no_talismans")]
    pub talismans: [Option<Talisman>; 8],
    pub capacity: [u8; 8],
    pub scan_mask: u8,
    pub balloons: [u8; 8],
    pub scanned: Vec<Vec<f64>>,
    pub slots: Vec<([f64; 3], [bool; 3])>,
}
fn no_talismans(t: &[Option<Talisman>; 8]) -> bool {
    t.iter().all(Option::is_none)
}
impl ItemView {
    pub fn aim(&self, slot: usize) -> Option<Option<usize>> {
        match self.aims.get(slot)? {
            Aim::Idle => None,
            Aim::Seeking => Some(None),
            Aim::Locked(target) => Some(Some(*target)),
        }
    }
    pub fn hidden(&self, focus: usize, other: usize) -> bool {
        other != focus
            && other < 8
            && focus < 8
            && self.allies[focus] & (1 << other) == 0
            && self.active.iter().any(|c| {
                c.item == Item::TigerGhost
                    && c.target == other
                    && c.phase == "hit"
                    && c.until > self.now
            })
    }
    pub fn scanned(&self, focus: usize) -> Option<Vec<Vec<f64>>> {
        (focus < 8 && self.scan_mask & (1 << focus) != 0).then(|| {
            self.scanned
                .iter()
                .enumerate()
                .map(|(i, slots)| {
                    if self.allies[focus] & (1 << i) == 0 {
                        slots.clone()
                    } else {
                        vec![]
                    }
                })
                .collect()
        })
    }
    pub fn validate(&self, count: usize, step: u32, boxes: usize) -> bool {
        self.talismans
            .iter()
            .flatten()
            .all(|t| t.settled <= t.matched && t.matched <= 5 && t.keys.iter().all(|k| *k < 4))
            && self
                .aims
                .iter()
                .all(|a| !matches!(a,Aim::Locked(j) if *j>=count))
            && self.balloons.iter().all(|b| *b <= 2)
            && self.capacity.iter().all(|n| *n <= 3)
            && self.now == step.saturating_sub(1).saturating_mul(TICK_MS)
            && self.slots.len() == count
            && count <= 8
            && self.slots.iter().all(|s| {
                s.0.iter()
                    .all(|x| x.is_finite() && x.fract() == 0. && (-1.0..=255.0).contains(x))
            })
            && (self.scanned.is_empty()
                || self.scanned.len() == count
                    && self
                        .scanned
                        .iter()
                        .all(|s| s.len() <= 3 && s.iter().all(|n| n.is_finite())))
            && self.taken.len() == boxes
            && boxes <= 4096
            && self.cues.len() <= 1024
            && self.active.len() <= 1024
            && self.cues.iter().all(|c| {
                c.owner < count
                    && c.target < count
                    && c.time <= self.now
                    && (c.item.is_some()
                        || (c.phase == "eaten"
                            && c.owner == c.target
                            && c.cast.is_none()
                            && c.anchor.is_none()))
                    && c.cloud_ms.is_none_or(|ms| {
                        c.phase == "cloudScreen"
                            && c.item == Some(Item::Cloud2)
                            && ms <= cloud::SCREEN_MS
                    })
                    && c.phase.len() <= 32
                    && c.anchor.is_none_or(|p| p.into_iter().all(f64::is_finite))
            })
            && self.active.iter().all(|c| {
                c.owner < count
                    && c.target < count
                    && c.at <= c.until
                    && c.phase.len() <= 32
                    && c.from
                        .iter()
                        .chain(c.flight.iter().flatten())
                        .chain(c.ground.iter().flatten())
                        .all(|v| v.is_finite())
            })
    }
}
impl Cast {
    fn mine_pose(&self, now: u32) -> Option<Mat4> {
        use crate::item_presentation::projectile::cubic_item_path;
        let launch = self.mine_launch.as_deref()?;
        if self.hit || now >= self.impact {
            return None;
        }
        let t = (now - self.start) as f32 / (self.impact - self.start) as f32;
        let [x, y, z] = self.from;
        let end = [x, -z, y];
        let point = match *launch {
            MineLaunch::Center(up) => {
                let height = t.min(1. - t) * 3.8 * 1.7;
                std::array::from_fn(|i| f64::from(end[i] as f32 + up[i] as f32 * height))
            }
            MineLaunch::Side([a, b, c]) => {
                cubic_item_path([a, b, c, end], t.into(), (1. - t).into())
            }
        };
        let mut m = identity_mat4();
        m[12..15].copy_from_slice(&point);
        Some(m)
    }
}

impl ItemState {
    pub fn presentation(&self) -> ItemView {
        let scan_mask = self
            .cars
            .iter()
            .enumerate()
            .fold(0, |m, (i, c)| m | (u8::from(c.scan_until > self.step) << i));
        let balloons = std::array::from_fn(|i| match self.cars.get(i) {
            Some(c) if c.pop_until > self.step => 1,
            Some(c) if c.balloon_ready > self.step => 2,
            _ => 0,
        });
        ItemView {
            now: self.now,
            balloons,
            capacity: self.capacity,
            allies: self.allies,
            talismans: std::array::from_fn(|i| self.cars.get(i).and_then(|c| c.talisman)),
            aims: std::array::from_fn(|i| self.cars.get(i).map_or(Aim::Idle, |c| c.aim)),
            scan_mask,
            scanned: if scan_mask == 0 {
                vec![]
            } else {
                self.cars
                    .iter()
                    .map(|c| c.names().map(slot_icon).collect())
                    .collect()
            },
            active: self
                .casts
                .iter()
                .filter_map(|c| {
                    if c.end <= self.now || c.start > self.now {
                        return None;
                    }
                    Some(Visible {
                        cast: c.id,
                        item: Item::parse(&c.name)?,
                        phase: if c.hit { c.phase } else { "use" }.into(),
                        owner: c.owner,
                        target: c.target,
                        at: if c.hit { c.impact } else { c.start },
                        until: if c.hit { c.end } else { c.impact },
                        flight: c.flight.as_ref().map(|f| f.matrix),
                        ground: c
                            .cloud
                            .as_ref()
                            .map(|v| v.pose(c.from))
                            .or_else(|| c.mine_pose(self.now))
                            .or(c.impact_anchor),
                        from: c.from,
                    })
                })
                .collect(),
            cues: self.history.events.clone(),
            taken: self
                .ready
                .iter()
                .map(|&t| {
                    if t > self.step {
                        self.now
                            .saturating_add(((t - self.step) as u32).saturating_mul(TICK_MS))
                    } else {
                        0
                    }
                })
                .collect(),
            slots: self.cars.iter().map(|c| c.hud(self.step)).collect(),
        }
    }
}

#[test]
fn phase_history_is_bounded_and_older_events_decode_without_anchor() {
    let mut state = ItemState::new(2, 0, 1);
    for _ in 0..1025 {
        state.signal(Item::Banana, "hit", 1, 0);
    }
    let mut v = state.presentation();
    assert_eq!(v.cues.len(), 1024);
    assert_eq!(v.cues[0].serial, 2);
    assert!(v.validate(2, 1, 0));
    let old = serde_json::to_value(&v.cues[0]).unwrap();
    assert!(old.get("anchor").is_none());
    let mut event: PhaseEvent = serde_json::from_value(old).unwrap();
    assert!(event.anchor.is_none() && event.recent(501) && !event.recent(6001));
    event.phase = "warn".into();
    assert!(!event.recent(501));
    v.cues[0].anchor = Some([f64::NAN; 3]);
    assert!(!v.validate(2, 1, 0));
}
