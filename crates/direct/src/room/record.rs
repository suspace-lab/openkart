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
    #[serde(default, skip_serializing_if = "no_reload")]
    reloading: u8,
    digest: String,
}

impl Step {
    pub(super) fn capture(
        a: &Authority,
        batch: &[StepInput],
        reloading: u8,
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
        // Preserve every pre-existing digest for a normal step.
        if reloading != 0 {
            bytes.push(reloading);
        }
        Ok(Self {
            inputs: batch.iter().map(Input::from).collect(),
            reloading,
            digest: fingerprint(bytes),
        })
    }
}

const RECORDING_VERSION: u32 = 2;

fn read_version<'de, D: serde::Deserializer<'de>>(de: D) -> Result<u32, D::Error> {
    let version = u32::deserialize(de)?;
    if version != RECORDING_VERSION {
        return Err(serde::de::Error::custom(format!(
            "Unsupported recording format {version}, expected {RECORDING_VERSION}"
        )));
    }
    Ok(version)
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Recording {
    #[serde(deserialize_with = "read_version")]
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
        version: RECORDING_VERSION,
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
    if record.steps.len() != record.result.steps as usize
        || !(1..=recording_capacity()).contains(&record.steps.len())
    {
        return Err("unsupported or incomplete recording".into());
    }
    record.agreement.check_rules()?;
    Ok(record)
}

pub(super) fn verify(path: &str, source: Source) -> Outcome<()> {
    let file = std::fs::File::open(path)?;
    use std::io::Read;
    let mut bytes = vec![];
    file.take(64 * 1024 * 1024 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > 64 * 1024 * 1024 {
        return Err("recording too large".into());
    }
    let r = decode_record(&bytes)?;
    use openkart_race_host::match_rules::RuleSource;
    match (&r.agreement.rules.source, &source) {
        (RuleSource::ContentV1 { .. }, Source::Legacy(_)) => {
            return Err("content recording requires --content DIR --kart ID --character ID".into());
        }
        (RuleSource::Legacy { .. }, Source::Content { .. }) => {
            return Err("legacy recording requires a client Data directory".into());
        }
        _ => {}
    }
    let race = RaceId(r.race);
    let count = u8::try_from(r.agreement.roster.len())?;
    let (_, mut a) = prepare(&r.rules, source, &r.agreement.track, count, race)?;
    let m = a.manifest().clone();
    r.agreement.check(&m)?;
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
            if row.reloading & (1 << i) != 0
                && (!matches!(input, Input::Neutral)
                    || a.is_dnf(m.roster.entries()[i].participant)?)
            {
                return Err(format!("invalid reconnect at step {step}").into());
            }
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
        let batch = a.advance_reconnecting(race, step as u64 + 1, &inputs, row.reloading)?;
        if Step::capture(
            &a,
            &batch,
            row.reloading,
            &World::capture(&a),
            &mut digest_bytes,
        )? != *row
        {
            return Err(format!("replay divergence at step {step}").into());
        }
    }
    let result = r
        .rules
        .finish(a.pending().ok_or("missing replay result")?.as_ref());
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
pub(super) fn check_reloads(path: &Path) -> Outcome<()> {
    let r = decode_record(&std::fs::read(path)?)?;
    assert!(r.steps.iter().any(|s| s.reloading == 0xc0));
    // Count from the last input the authority actually consumed, including
    // in-flight rows. A preparation ACK or a successful hello is not input.
    for seat in [6, 7] {
        let received = |s: &Step| matches!(s.inputs[seat], Input::Received(..));
        let protected = r
            .steps
            .iter()
            .position(|s| s.reloading & (1 << seat) != 0)
            .unwrap();
        let last = r.steps[..protected].iter().rposition(received).unwrap();
        let next = protected + r.steps[protected..].iter().position(received).unwrap();
        let forward = next + r.steps[next..]
            .iter()
            .position(
                |s| matches!(&s.inputs[seat], Input::Received(_, controls) if controls.0 & 1 != 0),
            )
            .unwrap();
        let missing = (next - last - 1) as u32;
        // A stream of released controls may end the transport gap while
        // the driver still cannot move. Require the test's forward press
        // to reach the same authoritative budget, counting both phases.
        let drive_gap = forward - last - 1;
        eprintln!(
            "seat={} last={last} adopted={next} missing={missing} forward={forward} drive_gap={drive_gap}",
            seat + 1
        );
        assert!((LIMITS.grace_steps + 1..=LIMITS.reconnect_steps()).contains(&missing));
        assert!(drive_gap <= LIMITS.reconnect_steps() as usize);
        assert_eq!(protected - last - 1, LIMITS.grace_steps as usize);
        assert!(r.steps[protected..next]
            .iter()
            .all(|s| s.reloading & (1 << seat) != 0));
    }
    // Seat 7 received the extension on the second gap. Inputs already in
    // flight can consume part of the fixed window before the first miss.
    let held = r
        .steps
        .iter()
        .rev()
        .skip_while(|s| s.reloading == 0)
        .take_while(|s| s.reloading == 0x40)
        .count();
    let extension = (LIMITS.reconnect_steps() - LIMITS.grace_steps) as usize;
    assert!(
        (extension - POLICY.ahead as usize - 1..=extension).contains(&held),
        "{held}"
    );
    for step in &r.steps {
        for (i, input) in step.inputs.iter().enumerate() {
            if step.reloading & (1 << i) != 0 {
                assert!(matches!(input, Input::Neutral));
            }
        }
    }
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
fn rejects_legacy_format_before_reading_incomplete_rules() {
    let body = r#"{"version":1,"agreement":{"simulation":"old"}}"#;
    let bytes = format!("{}\n{body}", fingerprint(body.as_bytes()));
    let error = decode_record(bytes.as_bytes()).err().unwrap();
    assert!(error.to_string().contains("Unsupported recording format 1"));
}

#[test]
fn recording_checks_rules_independently_of_file_checksum() -> Outcome<()> {
    let m = crate::agreement_tests::manifest();
    let mut record = Recording {
        version: RECORDING_VERSION,
        race: m.roster.race().0,
        agreement: Agreement::from(&m),
        rules: serde_json::from_str(r#"{"teams":[1,2],"items":{"seed":0},"contact":true}"#)?,
        steps: vec![Step {
            inputs: vec![Input::Neutral, Input::Neutral],
            reloading: 0,
            digest: "step".into(),
        }],
        result: Finish {
            steps: 1,
            ranked: vec![],
            dnf: vec![1, 2],
            teams: vec![],
            perfect: None,
            details_by_seat: vec![],
            winning_team: None,
        },
    };
    let read = |r: &Recording| -> Outcome<Recording> {
        let body = serde_json::to_string(r)?;
        let bytes = format!("{}\n{body}", fingerprint(body.as_bytes()));
        decode_record(bytes.as_bytes())
    };
    read(&record)?.agreement.check(&m)?;
    // A recording produced before the grid fix has a valid checksum and
    // rules digest but must fail before loading a course or replaying inputs.
    record.agreement.rules.physics = 1;
    record.agreement.rules_digest = record.agreement.rules.digest();
    assert!(read(&record)
        .err()
        .unwrap()
        .to_string()
        .contains("rules.physics"));
    record.agreement = Agreement::from(&m);
    record.agreement.rules.contact = Some(2);
    record.agreement.rules_digest = record.agreement.rules.digest();
    assert!(read(&record)
        .err()
        .unwrap()
        .to_string()
        .contains("rules.contact"));
    record.agreement = Agreement::from(&m);
    record.agreement.rules.items.as_mut().unwrap().seed = 1;
    assert!(read(&record)
        .err()
        .unwrap()
        .to_string()
        .contains("rules digest"));
    record.agreement.rules_digest = record.agreement.rules.digest();
    assert!(read(&record)?
        .agreement
        .check(&m)
        .unwrap_err()
        .contains("rules.items.seed"));
    Ok(())
}
