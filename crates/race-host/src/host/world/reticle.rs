//! Item aiming overlay. Lock authority belongs to the race, including remote
//! races where the camera driver's slot need not be zero.
use super::*;
use openkart_rules::item_presentation::project_reticle;

#[derive(Default)]
pub(super) struct Reticle {
    images: [Option<u32>; 3],
    aiming: bool,
    threatened: bool,
    target: Option<(usize, [f64; 3])>,
    score: Option<f32>,
    now: u32,
}

pub(super) struct Sprite {
    image: u32,
    center: [f64; 2],
    size: f64,
    angle: f64,
    screen: [f64; 2],
}

fn rocket_lock(view: &openkart_rules::race_items::ItemView, focus: usize) -> bool {
    view.aims.iter().enumerate().any(|(owner, _)| {
        owner != focus
            && view.aiming_rockets & (1 << owner) != 0
            && view.aim(owner) == Some(Some(focus))
    })
}

// Aiming uses the front of the firing kart and the rear of the
// victim. Their headings need not agree even on a straight.
fn aim_anchor(p: [f64; 3], forward: [f64; 3], up: [f64; 3], along: f64) -> [f64; 3] {
    std::array::from_fn(|i| p[i] + along * forward[i] + 1.5 * up[i])
}

impl Reticle {
    pub(super) fn load(&mut self, renderer: &mut BevyRenderer, client: &mut Client<'_>) {
        for (image, suffix) in self.images.iter_mut().zip(['a', 'b', 'c']) {
            let path = format!("item/common/crosshair{suffix}.png");
            let mut load = || {
                let file = client
                    .find_exact(&path)?
                    .ok_or_else(|| format!("missing {path}"))?;
                let ([width, height], pixels) = decode_image(&path, &file.bytes)?;
                renderer
                    .port_image(width, height, &[1001, 1001, 1006, 1006], &pixels, false)
                    .map_err(msg)
            };
            match load() {
                Ok(id) => *image = Some(id),
                Err(e) => eprintln!("item reticle {path}: {e}"),
            }
        }
    }
    pub(super) fn dispose(&mut self, renderer: &mut BevyRenderer) {
        for image in self.images.iter_mut().filter_map(Option::take) {
            let _ = renderer.port_remove(2, image);
        }
    }
    pub(super) fn reset(&mut self) {
        *self = Self {
            images: self.images,
            ..Default::default()
        };
    }
    pub(super) fn update(&mut self, items: &crate::item_media::ItemMedia, now: u32) {
        self.threatened = rocket_lock(&items.view, items.focus);
        let aim = items.view.aim(items.focus);
        let (index, score) = match items.view.aims.get(items.focus) {
            Some(openkart_rules::race_items::Aim::Tracking(i, bits)) => {
                (Some(*i), Some(f32::from_bits(*bits)))
            }
            _ => (aim.flatten(), None),
        };
        self.score = score;
        self.target = index
            .filter(|&i| i != items.focus && !items.view.hidden(items.focus, i))
            .and_then(|i| {
                let m = items.poses.get(i)?;
                let column = |j: usize| [m[j], m[j + 2], -m[j + 1]];
                Some((
                    i,
                    aim_anchor(
                        *items.positions.get(i)?,
                        column(4).map(|v| -v),
                        column(8),
                        -2.,
                    ),
                ))
            });
        self.aiming = aim.is_some();
        self.now = now;
    }
    pub(super) fn active(&self) -> bool {
        (self.aiming || self.threatened) && self.images.iter().any(Option::is_some)
    }

    pub(super) fn project(
        &self,
        obs: &FrameObservation,
        camera: ([f64; 16], [f64; 16]),
        size: [u32; 2],
        scale_factor: f64,
    ) -> [Option<Sprite>; 2] {
        let front = aim_anchor(obs.position, obs.forward, obs.up, 2.);
        let rear = aim_anchor(obs.position, obs.forward, obs.up, -2.);
        let incoming = self
            .threatened
            .then(|| self.alert(rear, camera, size))
            .flatten();
        let own = self
            .aiming
            .then(|| self.sprite(front, self.target.map(|(_, p)| p), camera, size))
            .flatten();
        [incoming, own].map(|sprite| {
            sprite.map(|mut s| {
                // Projection already returns framebuffer coordinates. Only the
                // texture extent is expressed in logical window pixels.
                s.size *= scale_factor;
                s
            })
        })
    }
    fn alert(
        &self,
        origin: [f64; 3],
        (inverse, projection): ([f64; 16], [f64; 16]),
        size: [u32; 2],
    ) -> Option<Sprite> {
        let screen = size.map(f64::from);
        let [w, h] = screen;
        let q = project_reticle(origin, 2, &inverse, &projection, w, h);
        if !q.visible || !q.position.iter().all(|v| v.is_finite()) {
            return None;
        }
        Some(Sprite {
            image: self.images[2]?,
            center: [w * 0.5 + q.position[0], h * 0.5 - q.position[1]],
            size: 192. + f64::from(self.now % 200) * 64. / 200.,
            screen,
            angle: f64::from((self.now / 20) % 360).to_radians(),
        })
    }
    fn sprite(
        &self,
        origin: [f64; 3],
        target: Option<[f64; 3]>,
        (inverse, projection): ([f64; 16], [f64; 16]),
        size: [u32; 2],
    ) -> Option<Sprite> {
        let screen = size.map(f64::from);
        let [width, height] = screen;
        let point = |p, index| {
            let q = project_reticle(p, index, &inverse, &projection, width, height);
            (q.visible && q.position.iter().all(|v| v.is_finite()))
                .then_some([width * 0.5 + q.position[0], height * 0.5 - q.position[1]])
        };
        let start = point(origin, 0)?;
        let (index, center, size) = match target {
            None => (0, start, 256.),
            Some(p) if self.score.is_some() => {
                let end = point(p, 1)?;
                let blend = f64::from((self.score? - 0.1) / 0.9);
                (
                    1,
                    std::array::from_fn(|i| end[i] + (start[i] - end[i]) * blend),
                    128. + 128. * blend.sqrt(),
                )
            }
            Some(p) => (
                2,
                point(p, 2)?,
                64. + f64::from(self.now % 200) * 64. / 200.,
            ),
        };
        Some(Sprite {
            image: self.images[index].or_else(|| self.images.iter().copied().flatten().next())?,
            center,
            size,
            screen,
            angle: f64::from((self.now / 20) % 360).to_radians(),
        })
    }
}

impl Sprite {
    pub(super) fn append(&self, target: u32, commands: &mut Vec<u32>, bytes: &mut Vec<u8>) {
        let [x, y] = self.center;
        let (sin, cos) = self.angle.sin_cos();
        let r = self.size / 2.;
        let Some(quad) = openkart_native_ui::quads::encode(
            [-r, -r, self.size, self.size],
            [cos, sin, -sin, cos, x, y],
            [0., 0., 1., 1.],
            [1.; 4],
            [0., 0., self.screen[0], self.screen[1]],
        ) else {
            return;
        };
        let mut row = [0; 40];
        row[..5].copy_from_slice(&[12, target, self.image, 1, bytes.len() as u32]);
        commands.extend_from_slice(&row);
        bytes.extend_from_slice(&quad);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn firing_and_receiving_karts_have_distinct_anchors() {
        let up = [0., 1., 0.];
        assert_eq!(aim_anchor([0.; 3], [0., 0., -1.], up, 2.), [0., 1.5, -2.]);
        assert_eq!(
            aim_anchor([1., 0., -8.], [1., 0., 0.], up, -2.),
            [-1., 1.5, -8.]
        );
    }

    #[test]
    fn high_dpi_scales_the_sprite_without_moving_its_projection() {
        let mut r = Reticle {
            images: [Some(1), Some(2), Some(3)],
            aiming: true,
            now: 100,
            ..Default::default()
        };
        let m = std::array::from_fn(|i| if i % 5 == 0 { 1. } else { 0. });
        let mut obs = FrameObservation::default();
        obs.forward = [0.; 3];
        obs.up = [0.; 3];
        let draw = |r: &Reticle| {
            r.project(&obs, (m, m), [1600, 1200], 2.)[1]
                .as_ref()
                .map(|s| (s.center, s.size))
        };
        assert_eq!(draw(&r), Some(([800., 600.], 512.)));
        r.target = Some((1, [0.5, 0.25, 0.]));
        assert_eq!(draw(&r), Some(([1200., 450.], 192.)));
    }

    #[test]
    fn only_held_ordinary_rockets_alert_the_local_victim() {
        use openkart_rules::race_items::{Aim, ItemView};
        let mut view = ItemView::default();
        view.slots = vec![([7., -1., -1.], [false; 3]); 3];
        view.aims[0] = Aim::Locked(2);
        view.aiming_rockets = 1;
        view.slots[0].0[0] = 5.;
        assert!(rocket_lock(&view, 2));
        assert!(!rocket_lock(&view, 1));
        view.aiming_rockets = 0;
        for item in [5., 7., 32.] {
            view.slots[0].0[0] = item;
            assert!(!rocket_lock(&view, 2));
        }
        view.slots[0].0[0] = 7.;
        view.aims[0] = Aim::Idle;
        assert!(!rocket_lock(&view, 2));
        let r = Reticle {
            images: [None, None, Some(13)],
            now: 100,
            ..Default::default()
        };
        let m = std::array::from_fn(|i| if i % 5 == 0 { 1. } else { 0. });
        let alert = r.alert([0.; 3], (m, m), [800, 600]).unwrap();
        assert_eq!(
            (alert.image, alert.size, alert.center),
            (13, 224., [400., 300.])
        );
        assert_eq!(alert.angle, 5f64.to_radians());
    }
    #[test]
    fn aiming_tracks_projected_target_and_rejects_clipped_depth() {
        let mut reticle = Reticle {
            images: [Some(7), Some(8), Some(9)],
            ..Default::default()
        };
        let identity = std::array::from_fn(|i| if i % 5 == 0 { 1. } else { 0. });
        let project = |r: &Reticle, p| r.sprite([0.; 3], p, (identity, identity), [800, 600]);
        let aim = project(&reticle, None).unwrap();
        assert_eq!((aim.image, aim.center, aim.size), (7, [400., 300.], 256.));
        let target = Some([0.5, 0.25, 0.]);
        reticle.score = Some(0.55);
        let moving = project(&reticle, target).unwrap();
        assert_eq!(moving.image, 8);
        assert!(
            (moving.center[0] - 500.).abs() < 0.001 && (moving.center[1] - 262.5).abs() < 0.001
        );
        reticle.score = None;
        reticle.now = 100;
        let locked = project(&reticle, target).unwrap();
        assert_eq!(
            (locked.image, locked.center, locked.size),
            (9, [600., 225.], 96.)
        );
        assert!(project(&reticle, Some([0., 0., 2.])).is_none());
        let mut commands = vec![];
        let mut bytes = vec![0; 256];
        locked.append(42, &mut commands, &mut bytes);
        assert_eq!(&commands[..5], &[12, 42, 9, 1, 256]);
        assert!(bytes.len() > 256);
    }
}
