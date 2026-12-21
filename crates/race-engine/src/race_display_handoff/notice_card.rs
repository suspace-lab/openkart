use super::{RaceDisplayAction, RaceDisplayPlan};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NoticeRectangle {
    pub rect: [f64; 4],
    pub color: [f64; 4],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NoticeLine {
    pub text: &'static str,
    pub center: [f64; 2],
    pub font_px: f32,
    pub color: [f64; 4],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RaceNoticeCard {
    pub rectangles: [NoticeRectangle; 2],
    pub title: NoticeLine,
    pub hint: Option<NoticeLine>,
}

impl RaceDisplayPlan {
    /// Plan the windowed notice at the measured drawable size. The host still
    /// chooses a usable font and centers its rasterized glyphs at these anchors.
    pub fn notice_card(self, [width, height]: [u32; 2]) -> Option<RaceNoticeCard> {
        if width == 0
            || height == 0
            || matches!(
                self.action,
                RaceDisplayAction::Exit | RaceDisplayAction::ReturnToPrevious
            )
        {
            return None;
        }
        let title = self.notice_text?;
        let [w, h] = [f64::from(width), f64::from(height)];
        let scale = (w / 800.).min(h / 450.);
        let center = [w / 2., h / 2.];
        let [card_w, card_h] = [540. * scale, 136. * scale];
        let [left, top] = [center[0] - card_w / 2., center[1] - card_h / 2.];
        let line = |text, size: f64, offset: f64, color| NoticeLine {
            text,
            center: [center[0], center[1] + offset * scale],
            font_px: (size * scale).max(1.) as f32,
            color,
        };
        Some(RaceNoticeCard {
            rectangles: [
                NoticeRectangle {
                    rect: [left, top, card_w, card_h],
                    color: [0.075, 0.111, 0.166, 1.],
                },
                NoticeRectangle {
                    rect: [left, top, card_w, 3. * scale],
                    color: [0.32, 0.65, 0.92, 1.],
                },
            ],
            title: line(
                title,
                30.,
                if self.prompt_text.is_some() { -17. } else { 0. },
                [1., 1., 1., 1.],
            ),
            hint: self
                .prompt_text
                .map(|text| line(text, 20., 24., [0.74, 0.85, 0.97, 1.])),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::race_display_handoff::{
        NormalRaceDisplay, RaceDisplayEvent::*, RaceDisplayPromptIntent,
    };

    #[test]
    fn notice_card_scales_and_places_the_title_and_optional_hint() {
        let mut display = NormalRaceDisplay::new(false);
        display.event(BeginEntry {
            previous_owns_simulation: false,
        });
        let loading = display.plan().notice_card([800, 600]).unwrap();
        assert_eq!(loading.rectangles[0].rect, [130., 232., 540., 136.]);
        assert_eq!(
            loading.rectangles[1],
            NoticeRectangle {
                rect: [130., 232., 540., 3.],
                color: [0.32, 0.65, 0.92, 1.],
            }
        );
        assert_eq!(loading.title.text, "Loading race");
        assert_eq!(loading.title.center, [400., 300.]);
        assert!(loading.hint.is_none());

        let retry = display.event(ResourceFailed {
            attempt: 1,
            retryable: true,
        });
        let wide = retry.plan.notice_card([1600, 450]).unwrap();
        assert_eq!(wide.rectangles[0].rect, [530., 157., 540., 136.]);
        assert_eq!(wide.title.center, [800., 208.]);
        let hint = wide.hint.unwrap();
        assert_eq!(hint.center, [800., 249.]);
        assert_eq!(hint.font_px, 20.);
        assert_eq!(hint.text, "Enter to retry   Esc to leave");
        assert!(retry.plan.notice_card([1600, 0]).is_none());
        assert_eq!(retry.plan.notice_card([1, 1]).unwrap().title.font_px, 1.);

        display.event(DeviceFailed);
        let error = display.plan().notice_card([1600, 1200]).unwrap();
        assert_eq!(error.title.font_px, 60.);
        assert_eq!(error.title.text, "Race graphics failed");
        let done = display.event(PromptInput {
            intent: RaceDisplayPromptIntent::Dismiss,
        });
        assert_eq!(done.plan.notice_text, Some("Race graphics failed"));
        assert!(done.plan.notice_card([1600, 1200]).is_none());
    }
}
