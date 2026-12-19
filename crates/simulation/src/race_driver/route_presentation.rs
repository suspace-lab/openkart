//! Presentation state that survives physics substeps and skipped rendering.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RoutePresentation {
    pub rain: Option<bool>,
    pub rain_stops: u32,
    pub snow: Option<bool>,
    pub lens: bool,
    pub flash: u32,
}

impl RoutePresentation {
    pub(super) fn reset(&mut self, surface: &str) {
        *self = Self::default();
        self.initialize(surface);
    }

    pub(super) fn initialize(&mut self, surface: &str) {
        match surface {
            "norain" | "rail, norain" => self.rain = Some(false),
            "nosnow" => self.snow = Some(false),
            "lensflare" => self.lens = true,
            _ => {}
        }
    }

    pub(super) fn accept(&mut self, event: &super::RouteEvent) {
        self.accept_tag(&event.tag);
    }

    /// Apply the route kernel's observed or live transition tag.
    pub fn accept_tag(&mut self, tag: &str) {
        let Some((surface, entering)) = tag.split_once(":in:").map(|(surface, _)| (surface, true))
            .or_else(|| tag.split_once(":out:").map(|(surface, _)| (surface, false))) else {
            return;
        };
        match surface {
            "norain" | "rail, norain" => {
                self.rain = Some(!entering);
                if entering {
                    self.rain_stops = self.rain_stops.wrapping_add(1);
                }
            }
            "nosnow" => self.snow = Some(!entering),
            "lensflare" => self.lens = entering,
            "flash" => self.flash = self.flash.wrapping_add(1),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::race_driver::RouteEvent;

    #[test]
    fn weather_and_flash_keep_order_across_a_skipped_render() {
        let mut state = RoutePresentation::default();
        state.initialize("nosnow");
        assert_eq!(state.snow, Some(false));
        let event = |entering, tag: &str| RouteEvent {
            tag: tag.into(),
            frame: [0.; 9],
            section: 0,
            entering,
            next: true,
        };
        state.accept(&event(true, "nosnow:in:next"));
        state.accept(&event(true, "norain:in:next"));
        state.accept(&event(true, "flash:in:next"));
        assert_eq!(
            state,
            RoutePresentation {
                rain: Some(false),
                rain_stops: 1,
                snow: Some(false),
                lens: false,
                flash: 1
            }
        );
        state.accept(&event(false, "nosnow:out:prev"));
        state.accept(&event(true, "lensflare:in:next"));
        state.accept(&event(false, "flash:out:next"));
        assert_eq!(
            state,
            RoutePresentation {
                rain: Some(false),
                rain_stops: 1,
                snow: Some(true),
                lens: true,
                flash: 2
            }
        );
    }

    #[test]
    fn restart_reinitializes_route_presentation_from_the_start_surface() {
        let mut state = RoutePresentation::default();
        state.accept_tag("norain:in:next");
        state.accept_tag("nosnow:in:next");
        state.accept_tag("lensflare:in:next");
        state.accept_tag("flash:in:next");
        assert_ne!(state, RoutePresentation::default());

        state.reset("start");
        assert_eq!(state, RoutePresentation::default());
        state.reset("norain");
        assert_eq!(state.rain, Some(false));
        assert_eq!(state.snow, None);
        assert!(!state.lens);
        assert_eq!(state.flash, 0);
    }
}
