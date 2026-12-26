use std::fs::File;
use std::io::BufReader;
use std::path::Path;

use hound::{SampleFormat, WavSpec, WavWriter};
use vorbis_rs::VorbisDecoder;

use crate::Error;

#[derive(Clone, Copy)]
enum DecodeMode {
    Source,
    Mono,
}

pub fn decode_vorbis_to_wav_file(
    ogg_path: impl AsRef<Path>,
    wav_path: impl AsRef<Path>,
) -> Result<(), Error> {
    decode_vorbis_to_wav_file_with_mode(ogg_path, wav_path, DecodeMode::Source)
}

pub fn decode_vorbis_to_mono_wav_file(
    ogg_path: impl AsRef<Path>,
    wav_path: impl AsRef<Path>,
) -> Result<(), Error> {
    decode_vorbis_to_wav_file_with_mode(ogg_path, wav_path, DecodeMode::Mono)
}

/// Whether both channels carry the same audio, so that mono loses nothing.
///
/// Reads up to the first difference, and the whole file when there is none. The
/// answer decides whether a recording is reduced to mono for good, and its start
/// says little: both channels are silent until somebody speaks.
pub fn ogg_has_identical_channels(ogg_path: impl AsRef<Path>) -> Result<bool, Error> {
    const EPSILON: f32 = 1e-6;

    let ogg_reader = BufReader::new(File::open(ogg_path)?);
    let mut decoder = VorbisDecoder::new(ogg_reader)?;

    if decoder.channels().get() != 2 {
        return Ok(true);
    }

    while let Some(block) = decoder.decode_audio_block()? {
        let [left, right] = block.samples() else {
            continue;
        };
        if left.len() != right.len() {
            return Err(Error::ChannelDataLengthMismatch { channel: 1 });
        }
        if left
            .iter()
            .zip(right.iter())
            .any(|(l, r)| (l - r).abs() > EPSILON)
        {
            return Ok(false);
        }
    }

    Ok(true)
}

fn decode_vorbis_to_wav_file_with_mode(
    ogg_path: impl AsRef<Path>,
    wav_path: impl AsRef<Path>,
    mode: DecodeMode,
) -> Result<(), Error> {
    let ogg_reader = BufReader::new(File::open(ogg_path)?);
    let mut decoder = VorbisDecoder::new(ogg_reader)?;

    let wav_spec = WavSpec {
        channels: match mode {
            DecodeMode::Source => decoder.channels().get() as u16,
            DecodeMode::Mono => 1,
        },
        sample_rate: decoder.sampling_frequency().get(),
        bits_per_sample: 32,
        sample_format: SampleFormat::Float,
    };

    let mut writer = WavWriter::create(wav_path, wav_spec)?;

    while let Some(block) = decoder.decode_audio_block()? {
        let samples = block.samples();
        if samples.is_empty() {
            continue;
        }

        let frame_count = samples[0].len();
        for (index, channel) in samples.iter().enumerate() {
            if channel.len() != frame_count {
                return Err(Error::ChannelDataLengthMismatch { channel: index });
            }
        }

        match mode {
            DecodeMode::Source => {
                for frame in 0..frame_count {
                    for channel in samples.iter() {
                        writer.write_sample(channel[frame])?;
                    }
                }
            }
            DecodeMode::Mono => {
                let channel_count = samples.len() as f32;
                for frame in 0..frame_count {
                    let sum: f32 = samples.iter().map(|channel| channel[frame]).sum();
                    writer.write_sample(sum / channel_count)?;
                }
            }
        }
    }

    writer.flush()?;
    writer.finalize()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::num::{NonZeroU8, NonZeroU32};

    const RATE: usize = 16_000;

    fn tone(hz: f32, silent_frames: usize) -> Vec<f32> {
        (0..RATE * 2)
            .map(|i| {
                if i < silent_frames {
                    0.0
                } else {
                    (i as f32 / RATE as f32 * hz * std::f32::consts::TAU).sin() * 0.5
                }
            })
            .collect()
    }

    fn identical(name: &str, left: &[f32], right: &[f32]) -> bool {
        let path = std::env::temp_dir().join(format!("{name}-{}.ogg", std::process::id()));
        let mut encoder = vorbis_rs::VorbisEncoderBuilder::new(
            NonZeroU32::new(RATE as u32).unwrap(),
            NonZeroU8::new(2).unwrap(),
            File::create(&path).unwrap(),
        )
        .unwrap()
        .build()
        .unwrap();
        encoder.encode_audio_block([left, right]).unwrap();
        encoder.finish().unwrap();
        let result = ogg_has_identical_channels(&path);
        std::fs::remove_file(&path).unwrap();
        result.unwrap()
    }

    #[test]
    fn channels_that_differ_only_after_a_silent_start_are_not_identical() {
        let (mic, speaker) = (tone(220.0, RATE), tone(880.0, RATE));
        assert!(!identical("silent-start", &mic, &speaker));
        assert!(!identical("one-side", &mic, &vec![0.0; mic.len()]));
    }

    #[test]
    fn the_same_audio_on_both_channels_is_identical() {
        let audio = tone(220.0, RATE);
        assert!(identical("same", &audio, &audio));
        assert!(identical("silence", &vec![0.0; RATE], &vec![0.0; RATE]));
    }
}
