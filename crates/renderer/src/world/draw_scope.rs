//! Admission and pass identity for retained primary/borrowed-world draws.
use std::collections::BTreeSet;
pub(crate) fn admits_projection(
    active: Option<u32>,
    parent: Option<u32>,
    sealed: bool,
    same_session: bool,
) -> bool {
    active.is_some() && parent == active && sealed && same_session
}
#[derive(Default)]
pub(crate) struct PassScope {
    base: Option<(u32, u32, u32)>,
    outline_target: Option<(u32, u32)>,
    blur: bool,
}
impl PassScope {
    pub(crate) fn draw(
        &mut self,
        admitted: &BTreeSet<u32>,
        view: u32,
        target: u32,
        phase: u32,
    ) -> Result<(), &'static str> {
        if phase > 4 || !admitted.contains(&view) {
            return Err("M4 resident world scope");
        }
        if phase == 2 {
            if self.outline_target != Some((view, target)) {
                return Err("M4 resident world scope");
            }
            self.outline_target = None;
            if let Some((_, _, phase)) = &mut self.base {
                *phase = 0;
            }
        } else {
            if self.base.is_some() {
                return Err("M4 resident world scope");
            }
            self.base = Some((view, target, phase));
            self.outline_target = (phase == 4).then_some((view, target));
            self.blur = false;
        }
        Ok(())
    }
    pub(crate) fn resolve_depth(&mut self, source: u32, target: u32, flip: bool) {
        self.clear_depth(target);
        if let Some((view, base, 1)) = self.base {
            if base == source && flip {
                self.outline_target = Some((view, target));
            }
        }
    }
    pub(crate) fn clear_depth(&mut self, target: u32) {
        if self
            .outline_target
            .is_some_and(|(_, image)| image == target)
        {
            self.outline_target = None;
        }
    }
    /// Carry only an unfinished split world through an ordered overlay submission.
    pub(crate) fn continuation(self) -> Self {
        Self {
            base: None,
            outline_target: self.outline_target,
            blur: self.blur,
        }
    }
    pub(crate) fn blur(&mut self, view: u32) -> Result<(), &'static str> {
        let owner = self
            .base
            .map(|(id, _, _)| id)
            .or_else(|| self.outline_target.map(|(id, _)| id));
        if self.blur || owner != Some(view) {
            return Err("Native blur world/target scope");
        }
        self.blur = true;
        Ok(())
    }
    pub(crate) fn has_world(&self) -> bool {
        self.base.is_some()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn projection_admission_preserves_primary_and_requires_live_parent_session_and_seal() {
        assert!(admits_projection(Some(1), Some(1), true, true));
        assert!(!admits_projection(None, None, true, true));
        assert!(!admits_projection(Some(1), Some(2), true, true));
        assert!(!admits_projection(Some(1), Some(1), false, true));
        assert!(!admits_projection(Some(1), Some(1), true, false));
    }
    #[test]
    fn split_outline_requires_depth_resolved_from_its_base() {
        let allowed = BTreeSet::from([1, 2]);
        let mut scope = PassScope::default();
        scope.draw(&allowed, 1, 8, 1).unwrap();
        scope.resolve_depth(7, 9, true);
        assert!(scope.draw(&allowed, 1, 9, 2).is_err());
        scope.resolve_depth(8, 9, false);
        assert!(scope.draw(&allowed, 1, 9, 2).is_err());
        scope.resolve_depth(8, 9, true);
        assert!(scope.draw(&allowed, 2, 9, 2).is_err());
        scope.resolve_depth(7, 9, false);
        assert!(scope.draw(&allowed, 1, 9, 2).is_err());
        scope.resolve_depth(8, 9, true);
        scope.draw(&allowed, 1, 9, 2).unwrap();
        assert!(scope.draw(&allowed, 1, 9, 2).is_err());
    }
    #[test]
    fn ordered_submissions_can_finish_a_split_outline_once() {
        let allowed = BTreeSet::from([1, 2]);
        let mut scope = PassScope::default();
        scope.draw(&allowed, 1, 8, 1).unwrap();
        scope.resolve_depth(8, 9, true);
        let scope = scope.continuation().continuation();
        let mut stale = PassScope { ..scope };
        stale.clear_depth(9);
        assert!(stale.draw(&allowed, 1, 9, 2).is_err());
        let mut scope = scope;
        assert!(!scope.has_world());
        assert!(scope.draw(&allowed, 2, 9, 2).is_err());
        assert!(scope.draw(&allowed, 1, 8, 2).is_err());
        scope.blur(1).unwrap();
        let mut scope = scope.continuation();
        assert!(scope.blur(1).is_err());
        scope.draw(&allowed, 1, 9, 2).unwrap();
        assert!(scope.continuation().draw(&allowed, 1, 9, 2).is_err());
    }
    #[test]
    fn world_passes_bind_outline_and_blur_to_the_admitted_base_view() {
        let allowed = BTreeSet::from([1, 2]);
        let mut scope = PassScope::default();
        assert!(scope.draw(&allowed, 3, 8, 0).is_err());
        assert!(scope.draw(&allowed, 2, 8, 2).is_err());
        scope.draw(&allowed, 2, 8, 4).unwrap();
        assert!(scope.draw(&allowed, 1, 8, 2).is_err());
        assert!(scope.draw(&allowed, 2, 9, 2).is_err());
        assert!(scope.draw(&allowed, 1, 8, 0).is_err());
        scope.draw(&allowed, 2, 8, 2).unwrap();
        assert!(scope.draw(&allowed, 2, 8, 2).is_err());
        assert!(scope.blur(1).is_err());
        scope.blur(2).unwrap();
        assert!(scope.blur(2).is_err());
        assert!(scope.has_world());
    }
}
