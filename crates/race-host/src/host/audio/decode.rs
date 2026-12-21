use lewton::{inside_ogg::OggStreamReader, samples::InterleavedSamples};
use rodio::buffer::SamplesBuffer;
use std::io::Cursor;

mod mp3;

const MAX_SAMPLES: usize = 48_000 * 2 * 60 * 12;

pub(super) fn decode_clip(path: &str, bytes: Vec<u8>) -> Result<SamplesBuffer, String> {
    decode(&bytes).map_err(|err| format!("{path}: decode audio: {err}"))
}

fn decode(bytes: &[u8]) -> Result<SamplesBuffer, String> {
    let (channels, rate, samples) = match bytes {
        [b'R', b'I', b'F', b'F', ..] => wav(bytes),
        [b'O', b'g', b'g', b'S', ..] => vorbis(bytes),
        [b'f', b'L', b'a', b'C', ..] => flac(bytes),
        [b'I', b'D', b'3', ..] | [0xff, ..] => mp3::decode(bytes),
        _ => Err("unsupported audio container".into()),
    }?;
    let channels = channels
        .try_into()
        .map_err(|_| "invalid PCM channel count")?;
    let rate = rate.try_into().map_err(|_| "invalid PCM sample rate")?;
    if samples.is_empty() || samples.iter().any(|sample| !sample.is_finite()) {
        return Err("invalid decoded PCM samples".into());
    }
    Ok(SamplesBuffer::new(channels, rate, samples))
}

type Pcm = (u16, u32, Vec<f32>);

fn wav(bytes: &[u8]) -> Result<Pcm, String> {
    let header = bytes.get(..12).ok_or("incomplete RIFF header")?;
    let riff_size = u32::from_le_bytes(header[4..8].try_into().unwrap()) as usize;
    if riff_size != bytes.len() - 8 || &header[8..12] != b"WAVE" {
        return Err("RIFF/WAVE size does not match the file".into());
    }
    let mut chunks = &bytes[12..];
    while !chunks.is_empty() {
        let header = chunks.get(..8).ok_or("incomplete RIFF chunk header")?;
        let size = u32::from_le_bytes(header[4..8].try_into().unwrap()) as u64;
        let end = usize::try_from(8 + size + size % 2).map_err(|_| "RIFF chunk is too large")?;
        chunks = chunks.get(end..).ok_or("incomplete RIFF chunk data")?;
    }

    let mut reader = hound::WavReader::new(Cursor::new(bytes)).map_err(|err| err.to_string())?;
    let spec = reader.spec();
    let count = reader.len() as usize;
    if count > MAX_SAMPLES || count.checked_rem(usize::from(spec.channels)) != Some(0) {
        return Err("invalid WAV sample count".into());
    }
    let samples = match spec.sample_format {
        hound::SampleFormat::Float => reader.samples::<f32>().collect::<Result<Vec<_>, _>>(),
        hound::SampleFormat::Int => {
            let scale = 2_f32.powi(i32::from(spec.bits_per_sample) - 1);
            reader
                .samples::<i32>()
                .map(|sample| sample.map(|value| value as f32 / scale))
                .collect()
        }
    }
    .map_err(|err| err.to_string())?;
    if samples.len() != count {
        return Err("WAV ended before its declared sample count".into());
    }
    Ok((spec.channels, spec.sample_rate, samples))
}

fn ogg_frames(mut bytes: &[u8]) -> Result<u64, String> {
    // Packet readers may resynchronize after a discontinuity or report EOF
    // while looking for the next capture pattern. Pack clips are one complete
    // logical Vorbis stream, so require its full page chain through EOS.
    let mut stream = None;
    let mut sequence = 0_u32;
    let mut continued = false;
    while !bytes.is_empty() {
        let header = bytes.get(..27).ok_or("incomplete Ogg page header")?;
        let serial = &header[14..18];
        let flags = header[5];
        if &header[..5] != b"OggS\0"
            || flags & !7 != 0
            || stream.get_or_insert(serial) != &serial
            || u32::from_le_bytes(header[18..22].try_into().unwrap()) != sequence
            || (flags & 2 != 0) != (sequence == 0)
            || (flags & 1 != 0) != continued
        {
            return Err("discontinuous Ogg page chain".into());
        }
        sequence = sequence
            .checked_add(1)
            .ok_or("Ogg page sequence overflow")?;
        let lacing_end = 27 + usize::from(header[26]);
        let lacing = bytes
            .get(27..lacing_end)
            .ok_or("incomplete Ogg lacing table")?;
        let length = lacing_end + lacing.iter().map(|&n| usize::from(n)).sum::<usize>();
        bytes = bytes.get(length..).ok_or("incomplete Ogg page payload")?;
        continued = lacing.last().is_some_and(|&value| value == 255);
        if flags & 4 != 0 {
            if continued || !bytes.is_empty() {
                return Err("invalid Ogg end-of-stream page".into());
            }
            return Ok(u64::from_le_bytes(header[6..14].try_into().unwrap()));
        }
    }
    Err("missing Ogg end-of-stream page".into())
}

fn vorbis(bytes: &[u8]) -> Result<Pcm, String> {
    let frames = ogg_frames(bytes)?;
    let mut reader = OggStreamReader::new(Cursor::new(bytes)).map_err(|err| err.to_string())?;
    let channels = u16::from(reader.ident_hdr.audio_channels);
    let rate = reader.ident_hdr.audio_sample_rate;
    let count = frames
        .checked_mul(u64::from(channels))
        .filter(|&count| count <= MAX_SAMPLES as u64)
        .ok_or("invalid Ogg end granule")? as usize;
    let mut samples = Vec::new();
    let mut before_last_packet = 0;
    while let Some(packet) = reader
        .read_dec_packet_generic::<InterleavedSamples<f32>>()
        .map_err(|err| err.to_string())?
    {
        if samples.len() > count {
            return Err("Vorbis exceeds the Ogg end granule before its final packet".into());
        }
        before_last_packet = samples.len();
        samples.extend(packet.samples);
    }
    if samples.len() < count || before_last_packet > count {
        return Err(format!(
            "decoded {} Vorbis samples, expected {count} from Ogg end granule",
            samples.len()
        ));
    }
    // If all audio packets fit on the EOS page, Lewton has no earlier
    // page granule to trim against. The stream granule excludes window padding.
    samples.truncate(count);
    Ok((channels, rate, samples))
}

fn flac(bytes: &[u8]) -> Result<Pcm, String> {
    let mut reader = claxon::FlacReader::new(bytes).map_err(|err| err.to_string())?;
    let info = reader.streaminfo();
    let scale = 2_f32.powi(info.bits_per_sample as i32 - 1);
    let samples = reader
        .samples()
        .take(MAX_SAMPLES + 1)
        .map(|sample| sample.map(|value| value as f32 / scale))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|err| err.to_string())?;
    if samples.len() > MAX_SAMPLES
        || info
            .samples
            .is_some_and(|frames| frames * u64::from(info.channels) != samples.len() as u64)
    {
        return Err("FLAC sample count does not match STREAMINFO".into());
    }
    Ok((info.channels as u16, info.sample_rate, samples))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rodio::Source;

    #[test]
    fn compressed_streams_require_complete_final_frames() {
        // Generated 440 Hz, 8 kHz, 200 ms sine waves, with no source metadata.
        for (path, bytes, channels) in [
            (
                "tone.ogg",
                &include_bytes!("../../../tests/fixtures/audio/tone.ogg")[..],
                2,
            ),
            (
                "tone.mp3",
                &include_bytes!("../../../tests/fixtures/audio/tone.mp3")[..],
                1,
            ),
        ] {
            let valid = decode_clip(path, bytes.to_vec()).unwrap();
            assert_eq!(valid.channels().get(), channels);
            assert_eq!(valid.sample_rate().get(), 8000);
            assert!(valid.count() >= 1600 * usize::from(channels));
            let error = decode_clip(path, bytes[..bytes.len() - 1].to_vec())
                .err()
                .unwrap();
            assert!(
                error.contains(path) && error.contains("incomplete"),
                "{error}"
            );
        }
    }
}
