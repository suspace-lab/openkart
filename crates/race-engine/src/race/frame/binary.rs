//! Fixed-layout binary f64 hot-frame protocol for steady-state race frames.
//! Eliminates per-frame serde_json::Value trees and JSON stringification on
//! ordinary/multiplayer simulation advances while preserving exact IEEE-754
//! values and delivery/snapshot contracts.
use super::hud_values::TachometerValues;
use crate::engine_frame::Revision;
use crate::race_protocol::FrameResult;
use openkart_simulation::app_runtime as core;
use openkart_simulation::race_driver::DriverFrame;

pub(super) const ENVELOPE_RACE: f64 = 1.;
pub(super) const ENVELOPE_MULTIPLAYER: f64 = 2.;
pub(super) const PROJECTED_SCHEMA: f64 = 1.;
pub(super) const KIND_DELIVERY: f64 = 0.;
pub(super) const KIND_SNAPSHOT: f64 = 1.;
pub(super) const PROJECTED_FIXED_WORDS: usize = 74;

pub(super) const ENVELOPE_FLAG_HAS_ORIGIN: u32 = 1 << 0;
pub(super) const ENVELOPE_FLAG_HAS_SIDEBAND: u32 = 1 << 1;

pub(super) const FLAG_WHEEL_CONTACT: u32 = 1 << 0;
pub(super) const FLAG_ACTION8: u32 = 1 << 1;
pub(super) const FLAG_MR_CONTACT: u32 = 1 << 2;
pub(super) const FLAG_HW_CONTACT: u32 = 1 << 3;
pub(super) const FLAG_MOTORCYCLE_TYPE: u32 = 1 << 4;
pub(super) const FLAG_LANDING_TRIGGER: u32 = 1 << 5;
pub(super) const FLAG_COLLISION_HIT: u32 = 1 << 6;
pub(super) const FLAG_TEAM_BOOSTER: u32 = 1 << 7;
pub(super) const FLAG_HAS_TEAM_FULL_AT: u32 = 1 << 8;
pub(super) const FLAG_INC_GAUGE: u32 = 1 << 9;
pub(super) const FLAG_DRAFT_ON: u32 = 1 << 10;
pub(super) const FLAG_COLLISION_CRASH: u32 = 1 << 11;
pub(super) const FLAG_COLLISION_CHARGING: u32 = 1 << 12;
pub(super) const FLAG_COLLISION_TIMER_ENABLED: u32 = 1 << 13;
pub(super) const FLAG_EXCEED_USABLE: u32 = 1 << 14;
pub(super) const FLAG_EXCEED_FULL: u32 = 1 << 15;
pub(super) const FLAG_CHARGER_ACTIVE: u32 = 1 << 16;
pub(super) const FLAG_HAS_NORMAL_BOOSTER: u32 = 1 << 17;
pub(super) const FLAG_SMALL_BOOST_READY: u32 = 1 << 18;
pub(super) const FLAG_SMALL_BOOST_AUTO_SAFE: u32 = 1 << 19;
pub(super) const FLAG_SLOT_REORDERED: u32 = 1 << 20;
pub(super) const FLAG_INTERACTION: u32 = 1 << 21;
pub(super) const FLAG_GAUGE_FULL: u32 = 1 << 22;
pub(super) const FLAG_SLOT0_DISABLED: u32 = 1 << 23;
pub(super) const FLAG_SLOT1_DISABLED: u32 = 1 << 24;
pub(super) const FLAG_SLOT2_DISABLED: u32 = 1 << 25;
pub(super) const FLAG_WARP_ACTIVE_OR_PENDING: u32 = 1 << 26;
// One sequence word after all existing tails. Word 64 is the event time,
// and HAS_NORMAL_BOOSTER distinguishes a start from a cancellation.
pub(super) const FLAG_HAS_BOOSTER_HUD_EVENT: u32 = 1 << 27;

fn f(x: f64) -> f64 {
    x as f32 as f64
}

pub(super) struct ProjectedInputs<'a> {
    pub delivery: bool,
    pub revision: Revision,
    pub time_ms: f64,
    pub raw_steer: f64,
    pub slot_count: usize,
    pub body_scale: f64,
    pub warp_active_or_pending: bool,
    pub draft_on: bool,
    pub numbers: &'a [f64; 512],
    pub flags: &'a [u8; 36],
    pub observation: &'a DriverFrame,
    pub charger: core::physics::ChargerPresentation,
    pub booster_hud_event: Option<core::physics::BoosterHudEvent>,
    pub event_rows: &'a [(&'a [f64; 6], bool)],
    pub expired_events: &'a [u32],
}

// Size the packet once. A fixed tail allowance made even an event-free race
// reply exceed the small allocation cache on common Linux configurations.
fn encode_projected(
    input: &ProjectedInputs<'_>,
    envelope_words: usize,
    write_envelope: impl FnOnce(&mut Vec<f64>),
) -> Vec<f64> {
    let effects = input
        .event_rows
        .iter()
        .filter_map(|&(row, _)| matches!(row[0] as u32, 11 | 1 | 3 | 4).then_some(row));
    let map_effects = input
        .event_rows
        .iter()
        .filter_map(|&(row, consumed)| match row[0] as u32 {
            2 | 6..=9 => Some(row),
            5 if !consumed => Some(row),
            _ => None,
        });
    let effect_count = effects.clone().count();
    let map_count = map_effects.clone().count();
    let words = envelope_words
        + PROJECTED_FIXED_WORDS
        + input.expired_events.len()
        + (effect_count + map_count) * 6
        + usize::from(input.booster_hud_event.is_some());
    let mut out = Vec::with_capacity(words);
    write_envelope(&mut out);
    debug_assert_eq!(out.len(), envelope_words);

    let a = input.numbers;
    let flags = input.flags;
    let obs = input.observation;
    let p = &obs.packet;
    let route = &obs.route;
    let n = |slot: usize| a[32 + slot];
    let flag = |slot: usize| flags[slot] != 0;

    let visual_mode = if p[19] == f(0.2) {
        3.
    } else if p[18] == f(0.2) {
        2.
    } else if p[20] == f(0.2) {
        1.
    } else {
        0.
    };

    let unlimited = f(a[292].max(1.)) == 1.;
    let gauge_length = f(a[301]);
    let feedback = core::physics::DrivingFeedback::from_kart(a, flags);
    let event = input.booster_hud_event;
    let normal = event.and_then(|event| {
        event
            .duration_ms
            .map(|duration| (f64::from(event.at_ms), f64::from(duration)))
    });
    let tacho = TachometerValues::compute(a, flags, input.draft_on, input.charger, normal);

    let mut mask: u32 = 0;
    let mut bit = |cond: bool, b: u32| {
        if cond {
            mask |= b;
        }
    };
    bit(a[222] != 0., FLAG_WHEEL_CONTACT);
    bit(feedback.secondary_active, FLAG_ACTION8);
    bit(flag(18), FLAG_MR_CONTACT);
    bit(flag(19), FLAG_HW_CONTACT);
    bit(a[281] != 0., FLAG_MOTORCYCLE_TYPE);
    bit(flag(22), FLAG_LANDING_TRIGGER);
    bit(flag(25), FLAG_COLLISION_HIT);
    bit(!unlimited && a[293] != 0., FLAG_TEAM_BOOSTER);
    bit(flag(5), FLAG_HAS_TEAM_FULL_AT);
    bit(tacho.inc_gauge, FLAG_INC_GAUGE);
    bit(tacho.draft_on, FLAG_DRAFT_ON);
    bit(tacho.collision_crash, FLAG_COLLISION_CRASH);
    bit(tacho.collision_charging, FLAG_COLLISION_CHARGING);
    bit(tacho.collision_timer_enabled, FLAG_COLLISION_TIMER_ENABLED);
    bit(tacho.exceed_usable, FLAG_EXCEED_USABLE);
    bit(tacho.exceed_full, FLAG_EXCEED_FULL);
    bit(tacho.charger_active, FLAG_CHARGER_ACTIVE);
    bit(tacho.normal_booster.is_some(), FLAG_HAS_NORMAL_BOOSTER);
    bit(event.is_some(), FLAG_HAS_BOOSTER_HUD_EVENT);
    bit(feedback.small_boost_ready, FLAG_SMALL_BOOST_READY);
    bit(feedback.small_boost_auto_safe, FLAG_SMALL_BOOST_AUTO_SAFE);
    bit(input.delivery && flag(32), FLAG_SLOT_REORDERED);
    bit(obs.interaction, FLAG_INTERACTION);
    bit(input.delivery && obs.gauge_full, FLAG_GAUGE_FULL);
    bit(input.slot_count > 0 && a[245] != 0., FLAG_SLOT0_DISABLED);
    bit(input.slot_count > 1 && a[246] != 0., FLAG_SLOT1_DISABLED);
    bit(input.slot_count > 2 && a[247] != 0., FLAG_SLOT2_DISABLED);
    bit(input.warp_active_or_pending, FLAG_WARP_ACTIVE_OR_PENDING);

    let start = out.len();
    // [0..8] header
    out.extend_from_slice(&[
        PROJECTED_SCHEMA,
        if input.delivery {
            KIND_DELIVERY
        } else {
            KIND_SNAPSHOT
        },
        input.revision.generation as f64,
        input.revision.simulation as f64,
        input.revision.presentation as f64,
        input.time_ms,
        mask as f64,
        input.slot_count as f64,
    ]);
    // [8..13] route
    out.extend_from_slice(&route[0..5]);
    // [13..25] body: position, forward, right, up
    out.extend_from_slice(&a[0..3]);
    out.extend_from_slice(&a[12..15]);
    out.extend_from_slice(&a[9..12]);
    out.extend_from_slice(&a[15..18]);
    // [25..28] averageWheelHitNormal
    out.extend_from_slice(&a[195..198]);
    // [28..31] eventScaleSecondary
    if input.body_scale != 1. {
        out.extend_from_slice(&[
            f(p[26] * input.body_scale),
            f(p[27] * input.body_scale),
            f(p[28] * input.body_scale),
        ]);
    } else {
        out.extend_from_slice(&p[26..29]);
    }
    // [31..40] motion & rider scalars
    out.extend_from_slice(&[
        n(35),
        n(63),
        n(25),
        n(20),
        n(58),
        n(59),
        visual_mode,
        n(52),
        input.raw_steer,
    ]);
    // [40..46] hud & gauges
    out.extend_from_slice(&[
        n(57),
        a[223],
        if gauge_length == 0. {
            0.
        } else {
            f(f(n(7)) / gauge_length)
        },
        core::number_word(n(10)) as f64,
        if a[296] != 0. { 0. } else { 500. },
        if unlimited { 0. } else { n(4) },
    ]);
    // [46..51] teamFullAtMs, slots[0..3], slotWindowStartMs
    out.extend_from_slice(&[
        if flag(5) {
            core::number_word(n(83)) as f64
        } else {
            0.
        },
        if input.slot_count > 0 { a[240] } else { 0. },
        if input.slot_count > 1 { a[241] } else { 0. },
        if input.slot_count > 2 { a[242] } else { 0. },
        super::slot_window_start_ms(a),
    ]);
    // [51..66] tachometer
    let (nb_at, nb_dur) = tacho
        .normal_booster
        .unwrap_or_else(|| (event.map_or(0., |event| f64::from(event.at_ms)), 0.));
    out.extend_from_slice(&[
        tacho.layer_threshold,
        tacho.animation_state,
        tacho.dual_booster_mode,
        tacho.dual_booster_state,
        tacho.drift_max_gauge,
        tacho.team_settled_at_ms,
        tacho.collision_anchor_ms,
        tacho.refill_anchor_ms,
        tacho.cooldown_ms,
        tacho.exceed_usable_threshold_ratio,
        tacho.charger_count,
        tacho.charger_capacity,
        tacho.charger_duration_ms,
        nb_at,
        nb_dur,
    ]);
    // [66..71] controls, crashes, poseRevision, reset
    out.extend_from_slice(&[
        feedback.secondary_charge,
        n(17),
        obs.pose_revision as f64,
        obs.reset_phase,
        obs.reset_start,
    ]);
    // [71..74] variable tail counts
    out.extend_from_slice(&[
        input.expired_events.len() as f64,
        effect_count as f64,
        map_count as f64,
    ]);
    debug_assert_eq!(out.len() - start, PROJECTED_FIXED_WORDS);

    // Variable tail
    out.extend(input.expired_events.iter().map(|&id| id as f64));
    for row in effects {
        out.extend_from_slice(row);
    }
    for row in map_effects {
        out.extend_from_slice(row);
    }
    if let Some(event) = event {
        out.push(f64::from(event.sequence));
    }
    debug_assert_eq!(out.len(), words);
    out
}

pub(super) fn encode_race_reply(
    frame_result: &FrameResult,
    projected: &ProjectedInputs<'_>,
) -> Vec<f64> {
    let mut env_flags: u32 = 0;
    if frame_result.origin.is_some() {
        env_flags |= ENVELOPE_FLAG_HAS_ORIGIN;
    }
    let envelope_words =
        7 + frame_result.life.len() + frame_result.input.len() + frame_result.actions.len() * 5;
    encode_projected(projected, envelope_words, |out| {
        out.extend_from_slice(&[
            ENVELOPE_RACE,
            env_flags as f64,
            frame_result.time,
            frame_result.origin.unwrap_or(0.),
            frame_result.low_speed as f64,
            frame_result.elapsed,
        ]);
        out.extend_from_slice(&frame_result.life);
        out.extend_from_slice(&frame_result.input);
        out.push(frame_result.actions.len() as f64);
        for row in &frame_result.actions {
            out.extend_from_slice(row);
        }
    })
}

pub(super) fn encode_multiplayer_reply(
    input: &[f64],
    has_sideband: bool,
    projected: &ProjectedInputs<'_>,
) -> Vec<f64> {
    debug_assert_eq!(input.len(), 24);
    let env_flags = if has_sideband {
        ENVELOPE_FLAG_HAS_SIDEBAND
    } else {
        0
    };
    encode_projected(projected, 26, |out| {
        out.extend_from_slice(&[ENVELOPE_MULTIPLAYER, env_flags as f64]);
        out.extend_from_slice(&input[..24]);
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binary_projected_frame_layout_preserves_every_field_and_variable_tail() {
        let mut a = [0.; 512];
        let mut flags = [0u8; 36];
        a[0..3].copy_from_slice(&[1., 2., 3.]);
        a[9..12].copy_from_slice(&[4., 5., 6.]);
        a[12..15].copy_from_slice(&[7., 8., 9.]);
        a[15..18].copy_from_slice(&[10., 11., 12.]);
        a[195..198].copy_from_slice(&[0., 1., 0.]);
        a[222] = 1.;
        a[223] = 0.75;
        a[240..243].copy_from_slice(&[6., 14., -1.]);
        a[245..248].copy_from_slice(&[0., 1., 0.]);
        a[281] = 1.;
        a[292] = 2.;
        a[293] = 1.;
        a[296] = 0.;
        a[300] = 200.;
        a[301] = 100.;
        a[314] = 50.;
        a[320] = 1500.;
        a[323] = 3.;
        a[324] = 1000.;
        a[413] = 2400.;
        a[424..429].copy_from_slice(&[1., 210., 2., 3., 450.]);
        a[32 + 4] = 0.5;
        a[32 + 7] = 60.;
        a[32 + 10] = 7.;
        a[32 + 17] = 3.;
        a[32 + 19] = 1234.;
        a[32 + 20] = 0.25;
        a[32 + 25] = 0.1;
        a[32 + 34] = 1.;
        a[32 + 35] = 2.;
        a[32 + 48] = 1.;
        a[32 + 51] = 5000.;
        a[32 + 52] = 180.;
        a[32 + 57] = 215.;
        a[32 + 58] = 0.8;
        a[32 + 59] = 0.4;
        a[32 + 63] = 4.;
        a[32 + 83] = 9000.;
        a[32 + 88] = 1.15;
        a[32 + 89] = 1.5;
        flags[5] = 1;
        flags[6] = 1;
        flags[7] = 1;
        flags[17] = 1;
        flags[18] = 1;
        flags[22] = 1;
        flags[25] = 1;
        flags[32] = 1;

        let mut io = [0.; 64];
        io[29] = 1.;
        io[16] = 42.;
        let mut packet = [0.; 38];
        packet[20] = f(0.2);
        packet[26..29].copy_from_slice(&[1., 2., 3.]);
        packet[35] = 1.;
        let obs = DriverFrame {
            io,
            packet,
            route: [5., 2., 12., 100., 112., 0., 0., 0., 0.],
            reset_phase: 1.,
            reset_start: 300.,
            interaction: true,
            pose_revision: 99,
            elapsed: 5.,
            gauge_full: true,
            effects: vec![
                [11., 500., 1., 0., 0., 0.],
                [4., 600., 1., 1., 1., 0.5],
                [6., 700., 3., 2., 0., 0.],
            ],
        };
        let expired = [12u32, 34u32];
        let rev = Revision {
            generation: 2,
            simulation: 17,
            presentation: 15,
        };
        let mut frame_result = FrameResult {
            time: 1234.5,
            origin: Some(100.),
            low_speed: 4,
            life: std::array::from_fn(|i| 10. + i as f64),
            input: std::array::from_fn(|i| 30. + i as f64),
            elapsed: 16.6,
            actions: vec![[1., 2., 3., 4., 5.]],
            driver: obs,
        };
        let rows: Vec<(&[f64; 6], bool)> = frame_result
            .driver
            .effects
            .iter()
            .map(|r| (r, false))
            .collect();
        let projected = ProjectedInputs {
            delivery: true,
            revision: rev,
            time_ms: 1234.5,
            raw_steer: -0.5,
            slot_count: 3,
            body_scale: 1.,
            warp_active_or_pending: true,
            draft_on: false,
            numbers: &a,
            flags: &flags,
            observation: &frame_result.driver,
            charger: core::physics::ChargerPresentation {
                active: true,
                duration: 4500.,
            },
            booster_hud_event: Some(core::physics::BoosterHudEvent {
                sequence: 8,
                at_ms: 1234,
                duration_ms: Some(2400),
            }),
            event_rows: &rows,
            expired_events: &expired,
        };
        let words = encode_race_reply(&frame_result, &projected);
        assert_eq!(words[0], ENVELOPE_RACE);
        assert_eq!(words[1] as u32, ENVELOPE_FLAG_HAS_ORIGIN);
        assert_eq!(words[2], 1234.5);
        assert_eq!(words[3], 100.);
        assert_eq!(words[4], 4.);
        assert_eq!(words[5], 16.6);
        assert_eq!(words[45], 1.); // 1 action row
        let base = 46 + 5;
        assert_eq!(words[base], PROJECTED_SCHEMA);
        assert_eq!(words[base + 1], KIND_DELIVERY);
        assert_eq!(words[base + 2], 2.);
        assert_eq!(words[base + 3], 17.);
        assert_eq!(words[base + 4], 15.);
        let mask = words[base + 6] as u32;
        assert_ne!(mask & FLAG_WHEEL_CONTACT, 0);
        assert_ne!(mask & FLAG_ACTION8, 0);
        assert_ne!(mask & FLAG_SLOT_REORDERED, 0);
        assert_ne!(mask & FLAG_GAUGE_FULL, 0);
        assert_ne!(mask & FLAG_SLOT1_DISABLED, 0);
        assert_eq!(mask & FLAG_SLOT0_DISABLED, 0);
        assert_ne!(mask & FLAG_WARP_ACTIVE_OR_PENDING, 0);
        assert_eq!(mask & FLAG_DRAFT_ON, 0);
        assert_eq!(words[base + 7], 3.); // slotCount
        assert_eq!(words[base + 8], 5.); // route.section
        assert_eq!(words[base + 37], 1.); // visualScaleMode = 1
        assert_eq!(words[base + 39], -0.5); // rawSteer
        assert_eq!(words[base + 46], 9000.); // teamFullAtMs
        assert_eq!(words[base + 50], 4000.); // slotWindowStartMs
        assert_eq!(words[base + 64], 1234.); // normalBooster.atMs
        assert_eq!(words[base + 65], 2400.); // normalBooster.durationMs
        assert_eq!(words[base + 71], 2.); // expired: [12, 34]
        assert_eq!(words[base + 72], 2.); // effects: wrong-way + scale
        assert_eq!(words[base + 73], 1.); // mapEffects: kind 6
        let tail = base + PROJECTED_FIXED_WORDS;
        assert_eq!(&words[tail..tail + 2], &[12., 34.]);
        assert_eq!(words[base + 63], 4500.);
        assert_ne!(mask & FLAG_HAS_BOOSTER_HUD_EVENT, 0);
        assert_eq!(words.len(), tail + 2 + (2 + 1) * 6 + 1);
        assert_eq!(words.last(), Some(&8.));
        assert_eq!(words.capacity(), words.len());

        // Same projected payload, independently sized multiplayer envelope.
        let multi = encode_multiplayer_reply(&frame_result.input, true, &projected);
        assert_eq!(&multi[26..], &words[base..]);
        assert_eq!(multi.capacity(), multi.len());

        frame_result.actions.clear();
        let mut cooled = a;
        cooled[32 + 88] = 1.;
        let mut quiet = ProjectedInputs {
            event_rows: &[],
            expired_events: &[],
            booster_hud_event: None,
            draft_on: true,
            numbers: &cooled,
            ..projected
        };
        let packet = encode_race_reply(&frame_result, &quiet);
        assert_ne!(packet[46 + 6] as u32 & FLAG_DRAFT_ON, 0);
        assert_eq!(packet.len(), 46 + PROJECTED_FIXED_WORDS);
        assert_eq!(packet.capacity(), packet.len());

        // Kind 5 is delivered only once. Keep order within each effect group.
        let events = [
            (&[5.; 6], true),
            (&[6.; 6], true),
            (&[11.; 6], true),
            (&[5.; 6], false),
            (&[3.; 6], false),
            (&[12.; 6], false),
        ];
        quiet.event_rows = &events;
        let packet = encode_race_reply(&frame_result, &quiet);
        let tail = 46 + PROJECTED_FIXED_WORDS;
        assert_eq!(&packet[tail - 3..tail], &[0., 2., 2.]);
        assert_eq!(
            &packet[tail..],
            &[[11.; 6], [3.; 6], [6.; 6], [5.; 6]].concat()
        );
        assert_eq!(packet.capacity(), packet.len());
    }
}
