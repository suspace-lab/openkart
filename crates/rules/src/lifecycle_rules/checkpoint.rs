#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CheckpointKind {
    TimeAttack,
    MaxSpeed,
}

#[derive(Clone, Copy, PartialEq, serde::Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum CheckpointPopup {
    Time { value: f64, at: f64 },
    Speed { value: f64, at: f64 },
}

pub struct Checkpoint {
    kind: CheckpointKind,
    values: Vec<u32>,
    laps: u32,
    passed: usize,
    lap: f64,
    next: usize,
    failed: bool,
    complete: bool,
    bonus_ms: u32,
    per_lap: Option<usize>,
    popup: Option<CheckpointPopup>,
}

#[derive(Clone, Copy)]
pub struct CheckpointSurface<'a> {
    pub tag: &'a str,
    pub lap: f64,
    pub speed: Option<f64>,
    pub elapsed: Option<f64>,
}

fn checkpoint_surface_count<'a>(
    tags: impl IntoIterator<Item = &'a str>,
) -> Result<usize, &'static str> {
    let surfaces = tags
        .into_iter()
        .filter(|s| {
            s.strip_prefix("checkPoint").is_some_and(|suffix| {
                !suffix.is_empty() && suffix.bytes().all(|c| c.is_ascii_digit())
            })
        })
        .collect::<std::collections::BTreeSet<_>>();
    let count = surfaces.len();
    if count == 0
        || count > 128
        || surfaces.iter().any(|s| {
            s.strip_prefix("checkPoint")
                .is_none_or(|suffix| suffix.starts_with('0'))
                || checkpoint_index(s).is_none_or(|index| index > count)
        })
    {
        return Err("Checkpoint course/target mismatch");
    }
    Ok(count)
}

fn checkpoint_index(surface: &str) -> Option<usize> {
    let suffix = surface.strip_prefix("checkPoint")?;
    if suffix.is_empty() || !suffix.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    suffix.parse().ok()
}
impl Checkpoint {
    pub fn new(kind: CheckpointKind, laps: u32, values: Vec<u32>) -> Result<Self, String> {
        if values.is_empty() || values.len() > 128 {
            return Err("Invalid checkpoint values".into());
        }
        // Some story routes award no extra time at the final gate.
        if values.iter().enumerate().any(|(i, &value)| {
            value == 0 && (kind != CheckpointKind::TimeAttack || i + 1 != values.len())
        }) {
            return Err("Invalid checkpoint target".into());
        }
        if laps == 0 {
            return Err("Invalid checkpoint configuration".into());
        }
        Ok(Self {
            kind,
            values,
            laps,
            passed: 0,
            lap: 1.,
            next: 1,
            failed: false,
            complete: false,
            bonus_ms: 0,
            per_lap: None,
            popup: None,
        })
    }

    pub fn bind<'a>(&mut self, tags: impl IntoIterator<Item = &'a str>) -> Result<(), String> {
        self.per_lap = Some(checkpoint_surface_count(tags)?);
        Ok(())
    }

    pub fn is_bound(&self) -> bool {
        self.per_lap.is_some()
    }

    pub fn reset(&mut self) {
        self.passed = 0;
        self.lap = 1.;
        self.next = 1;
        self.failed = false;
        self.complete = false;
        self.bonus_ms = 0;
        self.popup = None;
        self.per_lap = None;
    }

    pub fn passed(&self) -> u32 {
        self.passed as u32
    }

    pub fn bonus_ms(&self) -> u32 {
        self.bonus_ms
    }

    pub fn failed(&self) -> bool {
        self.failed
    }

    pub fn complete(&self) -> bool {
        self.complete
    }

    pub fn visible_popup(&self, now: f64) -> Option<CheckpointPopup> {
        self.popup.filter(|p| match *p {
            CheckpointPopup::Time { value, at } => value != 0. && now - at <= 2000.,
            CheckpointPopup::Speed { at, .. } => now - at <= 2000.,
        })
    }

    pub fn next_speed(&self) -> Option<f64> {
        if self.kind == CheckpointKind::MaxSpeed {
            self.values.get(self.passed).copied().map(f64::from)
        } else {
            None
        }
    }
    pub fn all_passed(&self) -> bool {
        // CN time trials may contain an unused bonus after the final lap
        // (gold_S01), or more road markers than bonuses (fengshen_S05).
        // Speed targets are mandatory and retain their original count.
        let required = match (&self.kind, self.per_lap) {
            (CheckpointKind::TimeAttack, Some(per_lap)) => self
                .values
                .len()
                .min(per_lap.saturating_mul(self.laps as usize)),
            _ => self.values.len(),
        };
        self.passed == required && !self.failed
    }
    pub fn surface(&mut self, input: CheckpointSurface<'_>) -> Result<bool, String> {
        let mut parts = input.tag.split(':');
        let base = parts.next().unwrap_or_default();
        let Some(index) = checkpoint_index(base) else {
            return Ok(false);
        };
        let exiting = match (parts.next(), parts.next(), parts.next()) {
            (None, None, None) => false,
            (Some(transition @ ("in" | "out")), Some("next" | "prev"), None) => transition == "out",
            _ => return Ok(false),
        };
        if index == 0 || index > self.per_lap.unwrap_or(128) {
            return Ok(false);
        }
        let lap = input.lap;
        if exiting
            || self.failed
            || self.complete
            || lap.fract() != 0.
            || lap < self.lap
            || lap > f64::from(self.laps)
            || lap > 9007199254740991.
        {
            return Ok(true);
        }
        if self.per_lap.is_none() {
            return Err("Checkpoint course not bound".into());
        }
        if lap == self.lap + 1. {
            self.lap = lap;
            self.next = 1;
        }
        if lap != self.lap || index != self.next || self.passed >= self.values.len() {
            return Ok(true);
        }
        let speed = input.speed.ok_or("Checkpoint needs real speed")?;
        let elapsed = input.elapsed.ok_or("Checkpoint needs real time")?;
        if !speed.is_finite()
            || elapsed.fract() != 0.
            || elapsed < 0.
            || elapsed > 9007199254740991.
        {
            return Err("Checkpoint needs real speed/time".into());
        }
        let value = self.values[self.passed];
        let measured = speed.trunc();
        self.passed += 1;
        self.next += 1;
        if self.kind == CheckpointKind::MaxSpeed && measured < f64::from(value) {
            self.failed = true;
            self.popup = None;
            return Ok(true);
        }
        self.popup = Some(match self.kind {
            CheckpointKind::TimeAttack => {
                self.bonus_ms = self.bonus_ms.saturating_add(value);
                CheckpointPopup::Time {
                    value: f64::from(value / 1000),
                    at: elapsed,
                }
            }
            CheckpointKind::MaxSpeed => {
                self.complete = self.passed == self.values.len();
                CheckpointPopup::Speed {
                    value: measured,
                    at: match self.visible_popup(elapsed) {
                        Some(CheckpointPopup::Speed { at, .. }) => at,
                        _ => elapsed,
                    },
                }
            }
        });
        Ok(true)
    }
}

#[test]
fn zero_bonus_allowed_only_on_final_story_time_gate() {
    use CheckpointKind::*;
    assert!(Checkpoint::new(TimeAttack, 1, vec![20, 0]).is_ok());
    assert!(Checkpoint::new(MaxSpeed, 1, vec![20, 0]).is_err());
    assert!(Checkpoint::new(TimeAttack, 1, vec![0, 20]).is_err());
    assert!(Checkpoint::new(TimeAttack, 0, vec![1]).is_err());
    assert!(Checkpoint::new(TimeAttack, 1, vec![]).is_err());
    assert!(Checkpoint::new(TimeAttack, 1, vec![1; 129]).is_err());
}

#[test]
fn binding_requires_contiguous_numbered_gates_and_retry_clears_progress() {
    let mut cp = Checkpoint::new(CheckpointKind::TimeAttack, 1, vec![1000]).unwrap();
    for tags in [
        vec!["road"],
        vec!["checkPoint01"],
        vec!["checkPoint2"],
        vec!["checkPoint1", "checkPoint3"],
    ] {
        assert!(cp.bind(tags).is_err());
        assert!(!cp.is_bound());
    }
    let hit = CheckpointSurface {
        tag: "checkPoint1",
        lap: 1.,
        speed: Some(80.),
        elapsed: Some(10.),
    };
    assert!(cp.surface(hit).is_err());
    cp.bind(["road", "checkPoint1", "checkPoint1"]).unwrap();
    cp.surface(hit).unwrap();
    assert!(cp.all_passed() && cp.visible_popup(10.).is_some());
    cp.reset();
    assert!(!cp.is_bound() && !cp.all_passed() && cp.visible_popup(10.).is_none());
    assert_eq!((cp.passed(), cp.bonus_ms()), (0, 0));
    cp.bind(["checkPoint1"]).unwrap();
    cp.surface(hit).unwrap();
    assert_eq!((cp.passed(), cp.bonus_ms()), (1, 1000));
}

#[test]
fn story_time_gates_count_real_crossings_without_inventing_bonuses() -> Result<(), String> {
    // P3563 gold_S01, extra1 step 11 has one more bonus than physical gates.
    let mut course = Checkpoint::new(
        CheckpointKind::TimeAttack,
        2,
        vec![
            15000, 20000, 5000, 10000, 25000, 14000, 19000, 4000, 9000, 12000, 13000,
        ],
    )?;
    let tags: Vec<_> = (1..=5).map(|i| format!("checkPoint{i}")).collect();
    course.bind(tags.iter().map(String::as_str))?;
    for lap in [1., 2.] {
        for tag in &tags {
            assert!(!course.all_passed());
            for _ in 0..2 {
                course.surface(CheckpointSurface {
                    tag,
                    lap,
                    speed: Some(150.),
                    elapsed: Some(1000.),
                })?;
            }
        }
    }
    assert!(course.all_passed());
    assert_eq!(course.passed(), 10);
    assert_eq!(course.bonus_ms(), 133000);
    assert!(!course.complete());
    Ok(())
}

#[test]
fn final_speed_gate_must_be_fast_enough() -> Result<(), String> {
    for (speed, pass) in [(159.99, false), (160., true)] {
        let mut c = Checkpoint::new(CheckpointKind::MaxSpeed, 1, vec![160])?;
        c.bind(["checkPoint1"])?;
        c.surface(CheckpointSurface {
            tag: "checkPoint1",
            lap: 1.,
            speed: Some(speed),
            elapsed: Some(1000.),
        })?;
        assert_eq!(c.visible_popup(3000.).is_some(), pass);
        assert!(c.visible_popup(3001.).is_none());
        assert_eq!(c.all_passed(), pass);
        assert_eq!(c.complete(), pass);
        assert_eq!(c.failed(), !pass);
    }
    Ok(())
}

#[test]
fn story_checkpoints_keep_speed_anchor_but_restart_time() -> Result<(), String> {
    use CheckpointKind::*;
    for (kind, values, end) in [
        (TimeAttack, vec![1000, 2000], 2500.),
        (MaxSpeed, vec![100, 110], 2100.),
    ] {
        let mut cp = Checkpoint::new(kind, 1, values)?;
        cp.bind(["checkPoint1", "checkPoint2"])?;
        for (tag, at) in [("checkPoint1", 100.), ("checkPoint2", 500.)] {
            cp.surface(CheckpointSurface {
                tag,
                lap: 1.,
                speed: Some(110.99),
                elapsed: Some(at),
            })?;
        }
        assert!(cp.visible_popup(end).is_some());
        assert!(cp.visible_popup(end + 1.).is_none());
    }
    Ok(())
}

#[test]
fn ordered_contacts_award_each_time_gate_once_across_laps() {
    let mut checkpoint =
        Checkpoint::new(CheckpointKind::TimeAttack, 2, vec![2000, 3000, 5000]).unwrap();
    checkpoint.bind(["checkPoint1", "checkPoint2"]).unwrap();
    for (tag, lap, sample, accepted, bonus) in [
        ("checkPoint0", 1., None, false, 0),
        ("checkPoint1:in:next:extra", 1., None, false, 0),
        ("checkPoint1:in:next", -1., None, true, 0),
        ("checkPoint1:out:next", 1., None, true, 0),
        ("checkPoint2:in:next", 1., None, true, 0),
        ("checkPoint1:in:prev", 1., Some((301.75, 120)), true, 2000),
        ("checkPoint1:in:next", 1., None, true, 2000),
        ("checkPoint2", 1., Some((303.75, 135)), true, 5000),
        ("checkPoint1:in:next", 2., Some((308.25, 220)), true, 10000),
        ("checkPoint2:in:next", 2., None, true, 10000),
    ] {
        let speed = sample.map(|(speed, _)| speed);
        let elapsed = sample.map(|(_, time)| f64::from(time));

        let actual = checkpoint
            .surface(CheckpointSurface {
                tag,
                lap,
                speed,
                elapsed,
            })
            .unwrap();
        assert_eq!(actual, accepted, "{tag} at lap {lap}");
        assert_eq!(checkpoint.bonus_ms(), bonus, "{tag} at lap {lap}");
    }
}
