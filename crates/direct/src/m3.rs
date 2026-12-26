use super::*;
use openkart_race_host::{authority::Limits, PreparedRace, RaceOptions, Region};
use prediction::{Correction, Prediction};
pub(crate) const RACE: RaceId = RaceId(42);
const POLICY: Policy = Policy {
    ahead: 20,
    hold_steps: 3,
};
pub(super) fn load() -> Result<PreparedRace, String> {
    load_kart("dragonSaberX")
}

// Single-driver replay only applies to cars without a peer-dependent boost.
pub(super) const STATIC_KART: &str = "cotton5";

fn load_kart(kart: &str) -> Result<PreparedRace, String> {
    assert!(std::env::var_os("OPENKART_GHOST_DIR").is_some());
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").expect("P3563 Data");
    PreparedRace::load(
        data.as_ref(),
        "village_R01",
        kart,
        "bazzi",
        RaceOptions::new(1),
        Region::Cn,
    )
}
pub(super) fn authority(p: &mut PreparedRace, n: u8) -> Result<Authority, String> {
    let entries = (0..n)
        .map(|slot| Entry {
            slot,
            participant: ParticipantId(slot as u64 + 1),
            vehicle: VehicleId(slot as u64 + 21),
        })
        .collect();
    p.authority(
        Roster::new(RACE, entries)?,
        POLICY,
        Limits {
            loading_steps: 100,
            first_finish_steps: None,
            grace_steps: 40,
            finish_steps: 400,
        },
    )
}

#[test]
#[ignore = "P3563 and isolated ghost directory"]
fn m3_prediction_delayed_authority_and_cold_recovery() -> Result<(), String> {
    let mut p = load()?;
    let shared = authority(&mut p, 2)?;
    assert!(shared.manifest().requires_baselines());
    assert!(Prediction::new(&mut p, shared.manifest(), ParticipantId(1)).is_err());
    prediction_recovery(load_kart(STATIC_KART)?)
}

pub(crate) fn prediction_recovery(mut p: PreparedRace) -> Result<(), String> {
    let mut a = authority(&mut p, 2)?;
    let m = a.manifest().clone();
    a.begin_loading(0)?;
    let mut seats = vec![];
    for e in m.roster.entries() {
        a.loaded(1, RACE, e.participant, &m)?;
        seats.push(Seat::new(&m.roster, e.participant, POLICY)?);
    }
    let id = ParticipantId(2);
    let mut pred = Prediction::new(&mut p, &m, id)?;
    let mut error = 0.;
    let mut prev = None;
    for t in 0..345 {
        let command = Controls(1, vec![]);
        pred.predict(Some(command.clone()))?;
        for seat in &mut seats {
            if seat.id == id && (300..309).contains(&t) {
                continue;
            }
            seat.receive(&encode(
                RACE,
                &Inputs {
                    participant: seat.id.0,
                    rows: vec![(t, u64::from(t) + 1, command.clone())],
                },
            )?);
        }
        let mut inputs = vec![];
        for seat in &seats {
            inputs.extend(seat.due()?);
        }
        a.advance(RACE, u64::from(t) + 2, &inputs)?;
        for seat in &mut seats {
            seat.commit();
        }
        if t % 3 == 2 {
            if let Some(s) = prev.take() {
                match pred.reconcile(&s)? {
                    Correction::Replayed(d) => error += d,
                    Correction::Verified => (),
                    other => return Err(format!("Unexpected {other:?} at {t}")),
                }
            }
            prev = Some(NetworkSnapshot::capture(&a, &seats, 1, 0, false));
        }
    }
    assert!(error > 0.);
    let full = NetworkSnapshot::capture(&a, &seats, 1, 0, true);
    let mut discontinuity = full.clone();
    discontinuity.state.reset = true;
    assert_eq!(pred.reconcile(&discontinuity)?, Correction::NeedBaseline);
    discontinuity.state.reset = false;
    discontinuity.state.position[0] += 20.;
    assert_eq!(pred.reconcile(&discontinuity)?, Correction::NeedBaseline);
    pred.reconcile(&full)?;
    assert_eq!(pred.depth(), 0);
    assert_eq!(pred.frame().unwrap(), &a.frames()[1]);
    let mut cold = Prediction::new(&mut p, &m, id)?;
    assert_eq!(cold.reconcile(&prev.unwrap())?, Correction::NeedBaseline);
    cold.baseline(&mut p, &m, &full)?;
    assert_eq!(cold.frame(), pred.frame());
    Ok(())
}
mod fixture;
pub(crate) mod loopback;
