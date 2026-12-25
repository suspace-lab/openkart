//! Original DrivingInput edges and callback seams; no device polling in Rust.
#[cfg(test)]
mod touch_assist_tests {
    use super::*;
    use core::Kernel;
    use openkart_simulation::{app_runtime as core, race_driver::Driver};
    #[test]
    fn resident_touch_assist_preserves_safety_and_consumes_one_physical_window() {
        let mut world = bevy::prelude::World::new();
        core::in_world(&mut world, || {
            core::prepare();
            core::batch(&[51], &[1., 2., 0., 0., 0., 0.]).unwrap();
        });
        {
            let mut access = bevy::ecs::system::SystemState::<core::KernelParams>::new(&mut world);
            let mut kernel = access.get_mut(&mut world);
            let mut driver = Driver::new_with(&mut kernel, &[0.; 38], 0, None).unwrap();
            let mut driver = driver.with_kernel(&mut kernel);
            let mut input = Input::default();
            input.command(1, &[2., 1.]).unwrap();
            assert!(input.command(11, &[1.]).unwrap().is_empty());
            let ready = |driver: &mut openkart_simulation::race_driver::DriverKernel<
                '_,
                core::KernelParams<'_, '_>,
            >,
                         state: f64| {
                driver
                    .kernel()
                    .physics(|phase| {
                        phase.values_mut()[32 + 34] = 100.;
                        phase.values_mut()[32 + 35] = state;
                        Ok(())
                    })
                    .unwrap();
            };
            let remaining = |driver: &mut openkart_simulation::race_driver::DriverKernel<
                '_,
                core::KernelParams<'_, '_>,
            >| {
                driver
                    .kernel()
                    .physics(|phase| Ok(phase.values()[32 + 34]))
                    .unwrap()
            };
            ready(&mut driver, 0.);
            input.auto_boost(&mut driver, false).unwrap();
            assert_eq!(remaining(&mut driver), 100.); // Paused/countdown.
            ready(&mut driver, 1.);
            input.auto_boost(&mut driver, true).unwrap();
            assert_eq!(remaining(&mut driver), 100.); // Unsafe physics state.
            ready(&mut driver, 0.);
            input.command(1, &[3., 1.]).unwrap();
            input.auto_boost(&mut driver, true).unwrap();
            assert_eq!(remaining(&mut driver), 100.); // Brake wins.
            input.command(1, &[3., 0.]).unwrap();
            input.command(6, &[1.]).unwrap();
            input.auto_boost(&mut driver, true).unwrap();
            assert_eq!(remaining(&mut driver), 100.); // Forward batch gate.
            input.command(6, &[0.]).unwrap();
            input.auto_boost(&mut driver, true).unwrap();
            assert_eq!(remaining(&mut driver), 0.);
            assert_eq!(input.command(0, &[]).unwrap()[16..18], [1., 0.]);
            input.auto_boost(&mut driver, true).unwrap();
            assert_eq!(remaining(&mut driver), 0.);
            ready(&mut driver, 0.);
            input.command(11, &[0.]).unwrap();
            input.auto_boost(&mut driver, true).unwrap();
            assert_eq!(remaining(&mut driver), 100.); // Device cancellation.
        }
        core::reset_world(&mut world);
    }
}
#[derive(Clone)]
pub struct Input {
    state: [f64; 15],
    item_reversal: [bool; 2],
    /// p1141 and p1141-later restore the opposite held direction on key-up.
    /// Unset stays on the release this owner already published.
    restore_opposite: bool,
    touch_auto_boost: bool,
    touch_boost_consumed: bool,
}
impl Default for Input {
    fn default() -> Self {
        Self {
            state: [0.; 15],
            item_reversal: [false; 2],
            restore_opposite: false,
            touch_auto_boost: false,
            touch_boost_consumed: false,
        }
    }
}
impl Input {
    /// Device intent only. Window/safety and input gates are read after manual
    /// commands, before physics, from the same resident Driver.
    pub(crate) fn auto_boost<K: openkart_simulation::app_runtime::Kernel>(
        &mut self,
        driver: &mut openkart_simulation::race_driver::DriverKernel<'_, K>,
        racing: bool,
    ) -> Result<(), &'static str> {
        if !self.touch_auto_boost && !self.touch_boost_consumed {
            return Ok(());
        }
        let (ready, safe) = driver.kernel().physics(|phase| {
            let feedback = openkart_simulation::app_runtime::physics::DrivingFeedback::from_kart(
                phase.values(),
                phase.flags(),
            );
            Ok((feedback.small_boost_ready, feedback.small_boost_auto_safe))
        })?;
        if !ready {
            self.touch_boost_consumed = false;
        }
        if !self.touch_auto_boost
            || !racing
            || !ready
            || !safe
            || self.touch_boost_consumed
            || self.yes(11)
        {
            return Ok(());
        }
        let input = self.command(0, &[])?;
        if input[16] <= 0. || input[17] != 0. {
            return Ok(());
        }
        self.touch_boost_consumed = true;
        // The original touch helper emits Forward up+down atomically. Keep the
        // same commands and no intermediate/coasting physics frame.
        for down in [0., 1.] {
            let response = self.command(1, &[2., down])?;
            if !response[24..].is_empty() {
                driver.touch_forward_command(down != 0., &response[16..24])?;
            }
        }
        Ok(())
    }
    pub(crate) fn map_press(&self, action: f64, down: f64) -> bool {
        down != 0.
            && match action as u32 {
                0 | 1 => !self.yes(action as usize),
                2 => !self.forward_reverse_swapped() && !self.yes(5),
                3 => self.forward_reverse_swapped() && !self.yes(6),
                _ => false,
            }
    }
    pub(crate) fn snapshot(&self) -> [f64; 24] {
        let mut out = [0.; 24];
        out[1..16].copy_from_slice(&self.state);
        out[16..].copy_from_slice(&self.controls());
        out
    }

    pub(crate) fn set_item_reversal(&mut self, reversed: [bool; 2]) {
        self.item_reversal = reversed;
    }

    pub(crate) fn controls(&self) -> [f64; 8] {
        let reversed = self.yes(9) || self.item_reversal[0];
        [
            if self.forward_reverse_swapped() {
                self.state[6]
            } else {
                self.state[5]
            },
            if self.forward_reverse_swapped() {
                self.state[5]
            } else {
                self.state[6]
            },
            self.state[7] * if reversed { -1. } else { 1. },
            self.state[7],
            f64::from(reversed),
            self.state[2],
            self.state[3],
            self.state[10],
        ]
    }

    fn yes(&self, i: usize) -> bool {
        self.state[i] != 0.
    }
    pub(crate) fn forward_reverse_swapped(&self) -> bool {
        self.yes(8) || self.item_reversal[1]
    }
    fn mask(&mut self, on: u32, off: u32, down: bool) {
        let word = openkart_simulation::app_runtime::number_word(self.state[10]);
        self.state[10] = if down {
            word & !off | on
        } else {
            word & !on | off
        } as i32 as f64;
    }
    fn steer(&mut self, value: f64) {
        self.state[7] = value;
        self.mask(16, 32, value > 0.);
        self.mask(64, 128, value < 0.);
    }
    fn chord(&mut self, down: bool, commands: &mut smallvec::SmallVec<[[f64; 3]; 1]>) {
        if down {
            if !self.yes(2) || self.state[7] == 0. {
                return;
            }
            // Every chord press reaches the kart's drift cooldown check.
            self.state[4] = 1.;
            self.state[3] = 1.;
            commands.push([0., if self.state[7] > 0. { 1. } else { -1. }, 0.]);
        } else {
            self.state[3] = self.state[2];
            commands.push([1., self.state[2], 0.]);
        }
    }
    pub fn command(&mut self, op: u32, args: &[f64]) -> Result<Vec<f64>, &'static str> {
        self.command_inline(op, args)
            .map(smallvec::SmallVec::into_vec)
    }

    // The wire header is 24 words. A fused driving edge adds at most one triple.
    pub(crate) fn command_inline(
        &mut self,
        op: u32,
        args: &[f64],
    ) -> Result<smallvec::SmallVec<[f64; 32]>, &'static str> {
        let n = match op {
            0 | 3 => 0,
            1 | 2 | 12 | 13 => 2,
            4 | 5 | 6 | 8 | 9 | 10 | 11 => 1,
            7 => 15,
            _ => return Err("Unknown native input operation"),
        };
        if args.len() != n || args.iter().any(|v| !v.is_finite()) {
            return Err("Invalid native input arguments");
        }
        if [1, 2, 12, 13].contains(&op)
            && (args[0] < 0.
                || args[0] > u32::MAX as f64
                || args[0].fract() != 0.
                || ![0., 1.].contains(&args[1]))
        {
            return Err("Invalid native driving edge");
        }
        if [4, 5, 6, 9, 10, 11].contains(&op) && ![0., 1.].contains(&args[0]) {
            return Err("Invalid native input flag");
        }
        if op == 7
            && (args.iter().enumerate().any(|(i, v)| {
                if i == 7 {
                    ![-1., 0., 1.].contains(v)
                } else if i == 10 || i == 13 {
                    *v < 0. || *v > u32::MAX as f64 || v.fract() != 0.
                } else {
                    ![0., 1.].contains(v)
                }
            }))
        {
            return Err("Invalid native input snapshot");
        }
        let mut commands = smallvec::SmallVec::new();
        let mut stop = 0.;
        match op {
            0 => {}
            1 | 2 | 12 | 13 => {
                let gated = op == 1 || op == 12;
                let fused_chord = op == 12 || op == 13;
                let action = args[0] as u32;
                let down = args[1] != 0.;
                if gated && action == 2 {
                    self.state[12] = args[1];
                }
                if gated && action == 2 && self.yes(11) {
                    self.state[12] = 1.;
                    if down {
                        self.state[11] = 0.;
                    }
                    stop = 1.;
                } else {
                    match action {
                        0 => {
                            if down {
                                self.steer(1.);
                                self.state[0] = 1.;
                            } else {
                                self.state[0] = 0.;
                                if self.restore_opposite {
                                    self.steer(if self.yes(1) { -1. } else { 0. });
                                } else if self.state[7] > 0. {
                                    self.steer(0.);
                                }
                            }
                        }
                        1 => {
                            if down {
                                self.steer(-1.);
                                self.state[1] = 1.;
                            } else {
                                self.state[1] = 0.;
                                if self.restore_opposite {
                                    self.steer(if self.yes(0) { 1. } else { 0. });
                                } else if self.state[7] < 0. {
                                    self.steer(0.);
                                }
                            }
                        }
                        2 => {
                            self.state[5] = args[1];
                            self.mask(1, 2, down);
                            commands.push([if down { 2. } else { 3. }, 0., 0.]);
                        }
                        3 => {
                            self.state[6] = args[1];
                            self.mask(4, 8, down);
                            commands.push([if down { 4. } else { 5. }, 0., 0.]);
                        }
                        4 => {
                            self.state[2] = args[1];
                            if down {
                                self.state[13] =
                                    ((self.state[13] as u32).wrapping_add(1) & 65535) as f64;
                                self.state[14] = 0.;
                            } else {
                                self.state[14] = 1.;
                                self.state[4] = 0.;
                            }
                        }
                        5 | 6 | 8 | 11 => {
                            if down {
                                commands.push([
                                    match action {
                                        5 => 6.,
                                        6 => 7.,
                                        8 => 9.,
                                        _ => 8.,
                                    },
                                    0.,
                                    0.,
                                ]);
                            }
                        }
                        _ => commands.push([10., action as f64, args[1]]),
                    }
                    if fused_chord && [0, 1, 4].contains(&action) {
                        self.chord(down, &mut commands);
                    }
                }
            }
            3 => {
                self.state[..7].fill(0.);
                self.mask(1, 2, false);
                self.mask(4, 8, false);
                self.steer(0.);
            }
            4 => self.state[8] = args[0],
            5 => self.state[9] = args[0],
            6 => self.state[11] = args[0],
            7 => self.state.copy_from_slice(args),
            8 => self.steer(args[0]),
            9 => self.chord(args[0] != 0., &mut commands),
            10 => self.restore_opposite = args[0] != 0.,
            11 => {
                self.touch_auto_boost = args[0] != 0.;
                return Ok(smallvec::SmallVec::new());
            }
            _ => unreachable!(),
        }
        let mut out = smallvec::SmallVec::new();
        out.push(stop);
        out.extend(self.state);
        out.extend(self.controls());
        out.extend(commands.into_iter().flatten());
        Ok(out)
    }
}
#[cfg(test)]
mod steering_release {
    use super::Input;

    fn raw_steer(out: &[f64]) -> f64 {
        out[8]
    }

    #[test]
    fn fused_chord_keeps_the_command_triple_inline() {
        let mut input = Input::default();
        for (edge, triple) in [
            ([0., 1.], &[][..]),
            ([4., 1.], &[0., 1., 0.]),
            ([1., 1.], &[0., -1., 0.]),
            ([4., 0.], &[1., 0., 0.]),
        ] {
            let response = input.command_inline(12, &edge).unwrap();
            assert!(!response.spilled());
            assert_eq!(&response[24..], triple);
        }
    }

    #[test]
    fn resident_input_reads_match_the_wire_snapshot() {
        let mut input = Input::default();
        for (op, args) in [
            (12, &[2., 1.][..]),
            (12, &[0., 1.]),
            (5, &[1.]),
            (4, &[1.]),
            (12, &[4., 1.]),
            (3, &[]),
        ] {
            input.command(op, args).unwrap();
            let wire = input.command(0, &[]).unwrap();
            assert_eq!(input.snapshot().as_slice(), wire);
            assert_eq!(input.controls(), wire[16..]);
        }
    }

    #[test]
    fn item_reversal_changes_held_controls_without_injecting_key_edges() {
        let mut input = Input::default();
        for key in [0., 2.] {
            input.command(12, &[key, 1.]).unwrap();
        }
        let raw = input.snapshot();
        assert_eq!(&input.controls()[..5], &[1., 0., 1., 1., 0.]);
        input.set_item_reversal([true, true]);
        assert_eq!(&input.controls()[..5], &[0., 1., -1., 1., 1.]);
        assert_eq!(raw[1..16], input.snapshot()[1..16]);
        assert!(!input.map_press(0., 1.));
        assert!(!input.map_press(2., 1.));
        assert!(input.map_press(3., 1.));
        let mut replay = input.clone();
        input.set_item_reversal([false, true]);
        assert_eq!(&input.controls()[..5], &[0., 1., 1., 1., 0.]);
        input.set_item_reversal([false; 2]);
        assert_eq!(raw, input.snapshot());
        replay.command(12, &[0., 0.]).unwrap();
        replay.command(12, &[2., 0.]).unwrap();
        replay.set_item_reversal([false; 2]);
        assert_eq!(&replay.controls()[..5], &[0.; 5]);
    }

    #[test]
    fn map_press_counts_represses_but_ignores_holds_and_releases() {
        let mut input = Input::default();
        for action in [0., 1., 2.] {
            assert!(input.map_press(action, 1.));
            input.command(12, &[action, 1.]).unwrap();
            assert!(!input.map_press(action, 1.));
            assert!(!input.map_press(action, 0.));
            input.command(12, &[action, 0.]).unwrap();
            assert!(input.map_press(action, 1.));
        }
    }

    #[test]
    fn later_profile_restores_the_held_direction() {
        let mut input = Input::default();
        input.command(10, &[1.]).unwrap();
        input.command(12, &[0., 1.]).unwrap();
        input.command(12, &[1., 1.]).unwrap();
        let released = input.command(12, &[1., 0.]).unwrap();
        assert_eq!(raw_steer(&released), 1.);
    }

    #[test]
    fn default_profile_clears_only_the_matching_direction() {
        let mut input = Input::default();
        input.command(12, &[0., 1.]).unwrap();
        input.command(12, &[1., 1.]).unwrap();
        let released = input.command(12, &[1., 0.]).unwrap();
        assert_eq!(raw_steer(&released), 0.);
    }

    #[test]
    fn later_profile_keeps_the_published_release_when_no_opposite_key_is_held() {
        let mut input = Input::default();
        input.command(10, &[1.]).unwrap();
        input.command(12, &[0., 1.]).unwrap();
        input.command(12, &[1., 1.]).unwrap();
        let released = input.command(12, &[1., 0.]).unwrap();
        assert_eq!(raw_steer(&released), 1.);
    }

    #[test]
    fn held_shift_retries_drift_on_each_direction_press() {
        let mut split = Input::default();
        let mut fused = Input::default();
        split.command(10, &[0.]).unwrap();
        fused.command(10, &[0.]).unwrap();
        for (action, down, expected) in [
            (0., 1., &[][..]),
            (4., 1., &[0., 1., 0.][..]),
            (1., 1., &[0., -1., 0.][..]),
            (0., 0., &[1., 1., 0.][..]),
            (1., 0., &[1., 1., 0.][..]),
            (0., 1., &[0., 1., 0.][..]),
            (1., 1., &[0., -1., 0.][..]),
            (4., 0., &[1., 0., 0.][..]),
            (0., 1., &[][..]),
        ] {
            split.command(1, &[action, down]).unwrap();
            let result = split.command(9, &[down]).unwrap();
            let single = fused.command(12, &[action, down]).unwrap();
            assert_eq!(single, result);
            assert_eq!(&single[24..], expected);
        }
    }

    #[test]
    fn fused_edges_preserve_forward_gate_inversion_and_ungated_dispatch() {
        let mut split = Input::default();
        let mut fused = Input::default();
        for input in [&mut split, &mut fused] {
            input.command(4, &[1.]).unwrap();
            input.command(5, &[1.]).unwrap();
            input.command(6, &[1.]).unwrap();
        }
        assert_eq!(
            fused.command(12, &[2., 0.]).unwrap(),
            split.command(1, &[2., 0.]).unwrap()
        );
        assert_eq!(
            fused.command(12, &[2., 1.]).unwrap(),
            split.command(1, &[2., 1.]).unwrap()
        );
        assert_eq!(
            fused.command(13, &[2., 1.]).unwrap(),
            split.command(2, &[2., 1.]).unwrap()
        );
        split.command(2, &[0., 1.]).unwrap();
        assert_eq!(
            fused.command(13, &[0., 1.]).unwrap(),
            split.command(9, &[1.]).unwrap()
        );
    }
}

// Optimization note (m5-input-edges): single-edge chord fusion (op 12/13) and native
// non-item advance loops are active; item-mode host dispatch retains per-edge
// callback boundaries so a host sink can mutate inversion, gating or control
// state before the next edge until item command interception moves to Rust.
