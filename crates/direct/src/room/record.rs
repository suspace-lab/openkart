//! Completed direct races only. A replay contains no invitations or connection state.
use super::*;
use transport::fingerprint;

#[derive(Serialize, Deserialize, PartialEq)]
enum Input {
    Received(u64, Controls),
    Hold(u8),
    Release,
    Neutral,
}

impl From<&StepInput> for Input {
    fn from(input: &StepInput) -> Self {
        match input.decision {
            Decision::Received(seq) => Self::Received(
                seq,
                Controls(
                    input.held,
                    input
                        .frame()
                        .edges
                        .iter()
                        .map(|e| ((e.action as u8) << 1) | u8::from(e.down != 0.))
                        .collect(),
                ),
            ),
            Decision::Hold => Self::Hold(input.held),
            Decision::Release => Self::Release,
            Decision::Neutral => Self::Neutral,
        }
    }
}

#[derive(Serialize, Deserialize, PartialEq)]
pub(super) struct Step {
    inputs: Vec<Input>,
    digest: String,
}

impl Step {
    pub(super) fn capture(
        a: &Authority,
        batch: &[StepInput],
        world: &World,
        bytes: &mut Vec<u8>,
    ) -> Outcome<Self> {
        let states: Vec<_> = a.frames().iter().map(State::from).collect();
        let gates: Vec<_> = a
            .events()
            .iter()
            .map(|e| {
                (
                    Event::from(e),
                    [e.pass.fraction, e.pass.t0, e.pass.t1].map(f64::to_bits),
                    e.pass.finish,
                )
            })
            .collect();
        let items: Vec<_> = a
            .items()
            .into_iter()
            .flat_map(|s| s.events.iter())
            .map(Reliable::from)
            .collect();
        let dnf = batch
            .iter()
            .map(|i| a.is_dnf(i.participant))
            .collect::<Result<Vec<_>, _>>()?;
        bytes.clear();
        serde_json::to_writer(&mut *bytes, &(a.steps(), states, gates, world, items, dnf))?;
        Ok(Self {
            inputs: batch.iter().map(Input::from).collect(),
            digest: fingerprint(bytes),
        })
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Recording {
    version: u32,
    race: u64,
    agreement: Agreement,
    rules: Rules,
    steps: Vec<Step>,
    result: Finish,
}

pub(super) fn save(
    dir: &str,
    m: &Manifest,
    rules: &Rules,
    steps: Vec<Step>,
    result: &Finish,
) -> Outcome<()> {
    let record = Recording {
        version: 1,
        race: m.roster.race().0,
        agreement: Agreement::from(m),
        rules: rules.clone(),
        steps,
        result: result.clone(),
    };
    let bytes = serde_json::to_vec(&record)?;
    let tmp = Path::new(dir).join("race.okr.tmp");
    let mut file = std::fs::File::create_new(&tmp)?;
    writeln!(file, "{}", fingerprint(&bytes))?;
    file.write_all(&bytes)?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(tmp, Path::new(dir).join("race.okr"))?;
    Ok(())
}

fn decode_record(bytes: &[u8]) -> Outcome<Recording> {
    let (checksum, body) = bytes.split_at_checked(65).ok_or("short recording")?;
    if checksum[64] != b'\n' || checksum[..64] != *fingerprint(body).as_bytes() {
        return Err("recording checksum mismatch".into());
    }
    let record: Recording = serde_json::from_slice(body)?;
    if record.version != 1
        || record.steps.len() != record.result.steps as usize
        || !(1..=12_600).contains(&record.steps.len())
    {
        return Err("unsupported or incomplete recording".into());
    }
    Ok(record)
}

fn check_agreement(
    rules: &Rules,
    agreement: &Agreement,
    prepared: &PreparedRace,
    manifest: &Manifest,
) -> Outcome<()> {
    if rules.items.is_some() && agreement.simulation != manifest.simulation {
        return Err("incompatible item simulation version or rules in recording".into());
    }
    // Before shared riders, plain rooms hashed exactly four rule fields.
    // Require that exact digest and every other current manifest field.
    if rules.items.is_none() && rules.rider.is_none() && agreement.rules != manifest.rules {
        let mut legacy = manifest.clone();
        legacy.rules = prepared.legacy_recording_rules()?;
        agreement.check(&legacy)?;
    } else {
        agreement.check(manifest)?;
    }
    Ok(())
}

pub(super) fn verify(path: &str, data: &str) -> Outcome<()> {
    let file = std::fs::File::open(path)?;
    use std::io::Read;
    let mut bytes = vec![];
    file.take(64 * 1024 * 1024 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > 64 * 1024 * 1024 {
        return Err("recording too large".into());
    }
    let r = decode_record(&bytes)?;
    let race = RaceId(r.race);
    let count = u8::try_from(r.agreement.roster.len())?;
    let (prepared, mut a) = prepare(&r.rules, data, &r.agreement.track, count, race)?;
    let m = a.manifest().clone();
    check_agreement(&r.rules, &r.agreement, &prepared, &m)?;
    a.begin_loading(0)?;
    for e in m.roster.entries() {
        a.loaded(0, race, e.participant, &m)?;
    }
    let mut inputs = Vec::with_capacity(usize::from(count));
    let mut digest_bytes = Vec::new();
    for (step, row) in r.steps.iter().enumerate() {
        if row.inputs.len() != usize::from(count) {
            return Err("incomplete grid".into());
        }
        inputs.clear();
        for (i, input) in row.inputs.iter().enumerate() {
            if let Input::Received(seq, c) = input {
                if *seq != step as u64 + 1 {
                    return Err("invalid sequence".into());
                }
                inputs.push(received(
                    race,
                    m.roster.entries()[i].participant,
                    step as u64,
                    *seq,
                    c,
                )?);
            }
        }
        let batch = a.advance_batch(race, step as u64 + 1, &inputs)?;
        if Step::capture(&a, &batch, &World::capture(&a), &mut digest_bytes)? != *row {
            return Err(format!("replay divergence at step {step}").into());
        }
    }
    let result = Finish::from(a.pending().ok_or("missing replay result")?.as_ref());
    if result != r.result {
        return Err("replay settlement mismatch".into());
    }
    println!("race={} result={}", race.0, serde_json::to_string(&result)?);
    Ok(())
}

#[test]
fn rejects_invalid_records() {
    for bad in [b"".as_slice(), &[0; 65], &[b'x'; 100]] {
        assert!(decode_record(bad).is_err());
    }
}

// The authority can repair up to eight held transitions after decoding a
// twelve-edge datagram. Preserve the resulting edges verbatim on replay.
fn received(
    race: RaceId,
    id: ParticipantId,
    step: u64,
    seq: u64,
    controls: &Controls,
) -> Outcome<StepInput> {
    if controls.1.len() > Controls::MAX_EFFECTIVE_EDGES {
        return Err("invalid effective edge count".into());
    }
    let edges: Vec<_> = controls
        .1
        .iter()
        .map(|&e| InputEdge {
            action: u32::from(e >> 1),
            down: e & 1 != 0,
        })
        .collect();
    Ok(StepInput::from_edges(
        race,
        id,
        step,
        seq,
        Action::from_mask(controls.0),
        &edges,
    )?)
}

#[test]
fn repaired_edges_round_trip_without_network_truncation() -> Outcome<()> {
    let button = action::BOOST as u8 * 2;
    let packet = Controls(1, [button + 1, button].repeat(6));
    let race = RaceId(1);
    let id = ParticipantId(1);
    let effective = packet.input(race, id, 0, 0)?;
    let Input::Received(seq, controls) = Input::from(&effective) else {
        unreachable!()
    };
    assert_eq!(controls.1.len(), 13);
    let restored = received(race, id, 0, seq, &controls)?;
    assert!(Input::from(&restored) == Input::from(&effective));
    Ok(())
}

#[test]
fn repairs_all_held_buttons_after_a_full_packet() -> Outcome<()> {
    let reset = action::RESET as u8 * 2;
    let mut packet = Controls(u8::MAX, [reset + 1, reset].repeat(6));
    let race = RaceId(1);
    let id = ParticipantId(1);
    let effective = packet.input(race, id, 0, 0)?;
    assert_eq!(effective.frame().edges.len(), 20);
    packet.1.push(reset);
    assert!(packet.input(race, id, 0, 0).is_err());
    Ok(())
}

#[cfg(test)]
pub(super) fn reset_edges(path: &Path) -> Outcome<Vec<(usize, bool)>> {
    let record = decode_record(&std::fs::read(path)?)?;
    let mut taps = Vec::new();
    for row in record.steps {
        for (slot, input) in row.inputs.into_iter().enumerate() {
            if let Input::Received(_, controls) = input {
                for edge in controls.1 {
                    if u32::from(edge >> 1) == action::RESET {
                        taps.push((slot, edge & 1 != 0));
                    }
                }
            }
        }
    }
    Ok(taps)
}

#[test]
#[ignore = "requires P3563 and isolated ghost storage"]
fn legacy_recording_admission_is_limited_to_plain_rooms() -> Outcome<()> {
    let data = std::env::var("OPENKART_TEST_P3563_DATA")?;
    let mut rules = Rules::default();
    let (prepared, a) = prepare(&rules, &data, "village_R01", 2, RaceId(1))?;
    let m = a.manifest();
    let mut old = Agreement::from(m);
    check_agreement(&rules, &old, &prepared, m)?;
    // Historical SHA-256 of ["time-attack","standard","modern",3000].
    old.rules = [
        236, 236, 155, 110, 19, 226, 118, 5, 230, 176, 135, 160, 252, 128, 4, 239, 142, 58, 44, 25,
        19, 106, 56, 89, 112, 245, 210, 198, 142, 244, 71, 76,
    ];
    assert!(old.check(m).is_err());
    check_agreement(&rules, &old, &prepared, m)?;
    old.vehicle[0] ^= 1;
    assert!(check_agreement(&rules, &old, &prepared, m).is_err());
    old.vehicle[0] ^= 1;
    old.rules[0] ^= 1;
    assert!(check_agreement(&rules, &old, &prepared, m).is_err());
    rules.items = Some(ItemRules {
        seed: 42,
        boxes: vec![],
    });
    let mut old_wire = serde_json::to_value(Agreement::from(m))?;
    old_wire.as_object_mut().unwrap().remove("items");
    let plain: Agreement = serde_json::from_value(old_wire)?;
    plain.check(m)?;
    old.simulation.push_str("+items-v2-old");
    assert!(check_agreement(&rules, &old, &prepared, m)
        .unwrap_err()
        .to_string()
        .contains("version"));
    Ok(())
}
