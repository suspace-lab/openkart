use super::{Pcm, MAX_SAMPLES};
use std::{io, io::Cursor};
use symphonia_bundle_mp3::{MpaDecoder, MpaReader};
use symphonia_core::{
    audio::SampleBuffer,
    codecs::{Decoder, DecoderOptions},
    errors::Error,
    formats::{FormatOptions, FormatReader},
    io::{MediaSourceStream, ReadOnlySource},
};

pub(super) fn decode(bytes: &[u8]) -> Result<Pcm, String> {
    let frames = strip_tags(bytes)?;
    let mut remaining = frames;
    let mut expected_samples_per_channel = 0;
    while !remaining.is_empty() {
        let (size, duration) = frame_size(remaining)?;
        remaining = remaining.get(size..).ok_or("incomplete MPEG audio frame")?;
        expected_samples_per_channel += duration;
        if expected_samples_per_channel > MAX_SAMPLES {
            return Err("MPEG audio exceeds the PCM budget".into());
        }
    }

    // Verify the framing first. The demuxer scans for sync words and would
    // otherwise report both a truncated final frame and clean EOF as EOF.
    // Disable seeking so its frame count comes only from Xing/Info/VBRI.
    let source = ReadOnlySource::new(Cursor::new(frames.to_vec()));
    let source = MediaSourceStream::new(Box::new(source), Default::default());
    let mut reader =
        MpaReader::try_new(source, &FormatOptions::default()).map_err(|err| err.to_string())?;
    let params = &reader.tracks()[0].codec_params;
    let declared = params.n_frames;
    let mut decoder =
        MpaDecoder::try_new(params, &DecoderOptions::default()).map_err(|err| err.to_string())?;
    let rate = params.sample_rate.ok_or("missing MPEG audio sample rate")?;
    let channels = params
        .channels
        .ok_or("missing MPEG audio channels")?
        .count();
    let mut output = Vec::new();
    loop {
        let packet = match reader.next_packet() {
            Ok(packet) => packet,
            Err(Error::IoError(err)) if err.kind() == io::ErrorKind::UnexpectedEof => break,
            Err(err) => return Err(err.to_string()),
        };
        let decoded = decoder.decode(&packet).map_err(|err| err.to_string())?;
        if decoded.frames() as u64 != packet.dur()
            || output.len() + decoded.frames() * channels > MAX_SAMPLES
        {
            return Err("invalid MPEG audio frame sample count".into());
        }
        let mut pcm = SampleBuffer::new(decoded.frames() as u64, *decoded.spec());
        pcm.copy_interleaved_ref(decoded);
        output.extend_from_slice(pcm.samples());
    }
    let decoded_frames = output.len() / channels;
    if declared.is_some_and(|count| count != decoded_frames as u64)
        || decoded_frames > expected_samples_per_channel
        || expected_samples_per_channel - decoded_frames > frame_size(frames)?.1
    {
        return Err("incomplete MPEG audio sample stream".into());
    }
    Ok((channels as u16, rate, output))
}

fn strip_tags(mut bytes: &[u8]) -> Result<&[u8], String> {
    if bytes.starts_with(b"ID3") {
        let header = bytes.get(..10).ok_or("incomplete ID3 header")?;
        if !(2..=4).contains(&header[3]) || header[6..].iter().any(|&byte| byte >= 128) {
            return Err("invalid ID3 header".into());
        }
        let size = header[6..]
            .iter()
            .fold(0, |n, &byte| n * 128 + usize::from(byte));
        let footer = if header[3] == 4 && header[5] & 0x10 != 0 {
            10
        } else {
            0
        };
        bytes = bytes
            .get(10 + size + footer..)
            .ok_or("incomplete ID3 tag")?;
    }
    if bytes.len() >= 128 && &bytes[bytes.len() - 128..][..3] == b"TAG" {
        bytes = &bytes[..bytes.len() - 128];
    }
    Ok(bytes)
}

fn frame_size(bytes: &[u8]) -> Result<(usize, usize), String> {
    const MPEG1_KBPS: [usize; 15] = [
        0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320,
    ];
    const MPEG2_KBPS: [usize; 15] = [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160];
    let header = bytes.get(..4).ok_or("incomplete MPEG audio header")?;
    let version = (header[1] >> 3) & 3;
    let bitrate_index = usize::from(header[2] >> 4);
    let rate_index = usize::from((header[2] >> 2) & 3);
    if header[0] != 0xff
        || header[1] & 0xe6 != 0xe2
        || version == 1
        || !(1..15).contains(&bitrate_index)
        || rate_index == 3
    {
        return Err("invalid MPEG Layer III frame header".into());
    }
    let (scale, rates, duration, divisor) = match version {
        3 => (144_000, MPEG1_KBPS, 1152, 1),
        2 => (72_000, MPEG2_KBPS, 576, 2),
        _ => (72_000, MPEG2_KBPS, 576, 4),
    };
    let sample_rate = [44_100, 48_000, 32_000][rate_index] / divisor;
    Ok((
        scale * rates[bitrate_index] / sample_rate + usize::from((header[2] >> 1) & 1),
        duration,
    ))
}
