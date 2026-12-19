use super::{error, input, Answer};
use bevy::prelude::*;
use openkart_simulation::{app_runtime::{with_kernel, Kernel}, race_driver::RoutePresentation};
use serde::Serialize;
use serde_json::json;
#[derive(Clone, Copy, Serialize)]
struct Surface {
    rain: bool,
    snow: bool,
    lensflare: bool,
    flash: u32,
}
impl Surface {
    fn accept(&mut self, tag: &str) {
        let mut state = self.presentation();
        state.accept_tag(tag);
        self.rain = state.rain.unwrap_or(self.rain);
        self.snow = state.snow.unwrap_or(self.snow);
        self.lensflare = state.lens;
        self.flash = state.flash;
    }

    fn presentation(self) -> RoutePresentation {
        RoutePresentation {
            rain: Some(self.rain),
            snow: Some(self.snow),
            lens: self.lensflare,
            flash: self.flash,
            // Observed route sampling does not trigger live course audio.
            rain_stops: 0,
        }
    }
}

#[derive(Serialize)]
pub(super) struct RouteSnapshot {
    pub(super) route: [f64; 9],
    surface: Surface,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RouteRecord {
    time_ms: f64,
    lap: f64,
    distance: f64,
    surface: Surface,
}

pub(super) trait PlaybackAccess {
    fn source_stamps(&self, id: u32) -> Result<Vec<f64>, String>;
    fn route_stamps(&self, id: u32, from: f64, to: f64) -> Result<Vec<[f64; 9]>, String>;
    fn sample_position(&mut self, id: u32, time: f64) -> Result<[f64; 3], String>;
}
pub(super) struct Routes {
    pub(super) actor: u32,
    session: u32,
    surfaces: Vec<String>,
    surface: Surface,
    initial_rain: bool,
    initial_snow: bool,
    records: Vec<RouteRecord>,
    previous: Option<[f64; 3]>,
    live: bool,
    live_start: Option<[f64; 3]>,
    elapsed: f64,
    playback: Option<u32>,
}
impl Routes {
    pub(super) fn binding(&self) -> (u32, u32) {
        (self.session, self.actor)
    }
    pub(super) fn position(&self) -> Option<[f64; 3]> {
        self.previous
    }
    pub(super) fn new(
        world: &mut World,
        actor: u32,
        a: &[f64],
        text: &str,
    ) -> Result<Self, String> {
        if a.len() != 2 {
            return Err(error("Invalid native replay route binding"));
        }
        let session = a[0] as u32;
        crate::simulation::validate(world, session)
            .map_err(|_| error("Foreign native replay route world"))?;
        let value = input(text)?;
        let surfaces = value["surfaces"]
            .as_array()
            .ok_or_else(|| error("Native replay route surface table required"))?
            .iter()
            .map(|s| {
                s.as_str()
                    .map(str::to_owned)
                    .ok_or_else(|| error("Invalid replay route surface"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let rain = a[1] != 0.;
        let snow = value["snowOnStart"] == true;
        with_kernel(world, |kernel| {
            kernel.route(|route| route.replay_validate(actor, &surfaces))
        })
        .map_err(error)?;
        Ok(Self {
            actor,
            session,
            surfaces,
            surface: Surface {
                rain,
                snow,
                lensflare: false,
                flash: 0,
            },
            initial_rain: rain,
            initial_snow: snow,
            records: Vec::new(),
            previous: None,
            live: false,
            live_start: None,
            elapsed: f64::NEG_INFINITY,
            playback: None,
        })
    }
    fn seed<K: Kernel>(
        &mut self,
        kernel: &mut K,
        position: [f64; 3],
    ) -> Result<RouteSnapshot, String> {
        self.surface = Surface {
            rain: self.initial_rain,
            snow: self.initial_snow,
            lensflare: false,
            flash: 0,
        };
        let section = kernel
            .route(|phase| phase.replay_seed(self.actor, position, &self.surfaces))
            .map_err(error)?;
        self.previous = Some(position);
        if !self.surfaces[section].is_empty() {
            self.surface
                .accept(&format!("{}:in:next", self.surfaces[section]));
        }
        self.state(kernel)
    }
    fn state<K: Kernel>(&self, kernel: &mut K) -> Result<RouteSnapshot, String> {
        let route = kernel
            .route(|phase| phase.replay_state(self.actor))
            .map_err(error)?;
        Ok(RouteSnapshot {
            route,
            surface: self.surface,
        })
    }
    fn advance<K: Kernel>(
        &mut self,
        kernel: &mut K,
        position: [f64; 3],
    ) -> Result<RouteSnapshot, String> {
        let previous = self
            .previous
            .ok_or_else(|| error("Native replay route must be seeded"))?;
        if position != previous {
            let tags = kernel
                .route(|phase| {
                    if self.live {
                        phase.replay_advance_plain(self.actor, previous, position, &self.surfaces)
                    } else {
                        phase.replay_advance(self.actor, previous, position, &self.surfaces)
                    }
                })
                .map_err(error)?;
            for tag in tags {
                self.surface.accept(&tag);
            }
        }
        self.previous = Some(position);
        self.state(kernel)
    }
    fn sample_record(&self, time: f64) -> Result<&RouteRecord, String> {
        if self.records.is_empty() {
            return Err(error("Replay is missing a track trajectory"));
        }
        let (mut left, mut right) = (0, self.records.len());
        while left < right {
            let middle = (left + right) >> 1;
            let at = self.records[middle].time_ms;
            if !at.is_finite() {
                return Err(error("Invalid replay route sample time"));
            }
            if at <= time {
                left = middle + 1;
            } else {
                right = middle;
            }
        }
        Ok(&self.records[left.saturating_sub(1)])
    }

    pub(super) fn environment_at(&self, time: f64) -> Option<RoutePresentation> {
        let surface = if !self.records.is_empty() {
            self.sample_record(time).ok()?.surface
        } else {
            self.previous?;
            self.surface
        };
        Some(surface.presentation())
    }

    fn advance_live<K: Kernel>(
        &mut self,
        kernel: &mut K,
        playback: &mut impl PlaybackAccess,
        playback_id: u32,
        elapsed: f64,
        position: [f64; 3],
    ) -> Result<RouteSnapshot, String> {
        if !self.live {
            return Err(error("Invalid ghost route frame"));
        }
        if elapsed < self.elapsed {
            self.seed(
                kernel,
                self.live_start
                    .ok_or_else(|| error("Ghost route owner must be seeded at race start."))?,
            )?;
            self.elapsed = f64::NEG_INFINITY;
        }
        if elapsed == self.elapsed {
            return self.state(kernel);
        }
        for stamp in playback.route_stamps(playback_id, self.elapsed, elapsed)? {
            self.advance(
                kernel,
                [stamp[1], stamp[3], crate::actor_math::f(-stamp[2])],
            )?;
        }
        self.advance(kernel, position)?;
        self.elapsed = elapsed;
        self.state(kernel)
    }

    pub(super) fn advance_playback<K: Kernel>(
        &mut self,
        kernel: &mut K,
        playback: &mut impl PlaybackAccess,
        active_session: Option<u32>,
        time: Option<f64>,
    ) -> Result<RouteSnapshot, String> {
        if active_session != Some(self.session) {
            return Err(error("Released native replay route world"));
        }
        let playback_id = self
            .playback
            .ok_or_else(|| error("Native ghost route playback is unbound"))?;
        let time = time.ok_or_else(|| error("Invalid ghost route phase"))?;
        let position = playback.sample_position(playback_id, time)?;
        self.advance_live(
            kernel,
            playback,
            playback_id,
            time,
            [position[0], position[2], crate::actor_math::f(-position[1])],
        )
    }

    pub(super) fn command<K: Kernel>(
        &mut self,
        kernel: &mut K,
        playback: &mut impl PlaybackAccess,
        active_session: Option<u32>,
        op: u32,
        a: &[f64],
        _text: &str,
    ) -> Answer {
        if active_session != Some(self.session) {
            return Err(error("Released native replay route world"));
        }
        match op {
            8 => {
                let handle = a
                    .first()
                    .copied()
                    .ok_or_else(|| error("Missing native replay source"))?
                    as u32;
                let stamps = playback.source_stamps(handle)?;
                self.command(kernel, playback, active_session, 3, &stamps, "")
            }
            0 => {
                if a.len() != 3 {
                    return Err(error("Invalid replay route seed"));
                }
                self.seed(kernel, a.try_into().unwrap())
                    .map(|state| json!(state))
            }
            1 => {
                if a.len() != 3 {
                    return Err(error("Invalid replay route advance"));
                }
                self.advance(kernel, a.try_into().unwrap())
                    .map(|state| json!(state))
            }
            2 => self.state(kernel).map(|state| json!(state)),
            3 => {
                if a.is_empty() || a.len() % 4 != 0 {
                    return Err(error("Replay is missing a track trajectory"));
                }
                self.records.clear();
                for s in a.chunks_exact(4) {
                    let position = [s[1], s[3], crate::actor_math::f(-s[2])];
                    let state = if self.records.is_empty() {
                        self.seed(kernel, position)?
                    } else {
                        self.advance(kernel, position)?
                    };
                    self.records.push(RouteRecord {
                        time_ms: s[0],
                        lap: state.route[1],
                        distance: state.route[4],
                        surface: state.surface,
                    });
                }
                Ok(json!(self.records.len()))
            }
            4 => self
                .sample_record(a.first().copied().unwrap_or(0.))
                .map(|record| json!(record)),
            6 => {
                if a.len() != 3 && a.len() != 4 {
                    return Err(error("Invalid ghost route seed"));
                }
                self.live = true;
                self.playback = a.get(3).copied().map(|v| v as u32);
                self.live_start = Some(a[..3].try_into().unwrap());
                self.elapsed = f64::NEG_INFINITY;
                self.seed(kernel, a[..3].try_into().unwrap())
                    .map(|state| json!(state))
            }
            5 => {
                if a.len() != 5 {
                    return Err(error("Invalid ghost route frame"));
                }
                self.advance_live(
                    kernel,
                    playback,
                    a[0] as u32,
                    a[1],
                    a[2..5].try_into().unwrap(),
                )
                .map(|state| json!(state))
            }
            7 => self
                .advance_playback(kernel, playback, active_session, a.first().copied())
                .map(|state| json!(state)),
            _ => Err(error("Invalid native replay route operation")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn route_records_preserve_duplicate_order_and_surface_wire_shape() {
        let mut surface = Surface {
            rain: true,
            snow: false,
            lensflare: false,
            flash: 0,
        };
        let mut routes = Routes {
            actor: 0,
            session: 0,
            surfaces: vec![],
            surface,
            initial_rain: true,
            initial_snow: false,
            records: vec![],
            previous: None,
            live: false,
            live_start: None,
            elapsed: f64::NEG_INFINITY,
            playback: None,
        };
        for (time_ms, lap, distance, tag) in [
            (10., 1., 20., "flash:in:next"),
            (10., 1., 21., "norain:in:next"),
            (24., 2., 40., "lensflare:in:next"),
        ] {
            surface.accept(tag);
            routes.records.push(RouteRecord {
                time_ms,
                lap,
                distance,
                surface,
            });
        }
        assert_eq!(routes.sample_record(0.).unwrap().distance, 20.);
        assert_eq!(
            json!(routes.sample_record(10.).unwrap()),
            json!({
                "timeMs":10.,"lap":1.,"distance":21.,
                "surface":{"rain":false,"snow":false,"lensflare":false,"flash":1}
            })
        );
        assert_eq!(routes.sample_record(24.).unwrap().lap, 2.);
        let changed = routes.environment_at(10.).unwrap();
        assert_eq!(changed.rain, Some(false));
        assert_eq!(changed.flash, 1);
        assert!(!changed.lens);
        assert!(routes.environment_at(24.).unwrap().lens);
        routes.records[1].time_ms = f64::NAN;
        assert!(routes.sample_record(10.).is_err());
        assert!(routes.environment_at(10.).is_none());
    }
}
