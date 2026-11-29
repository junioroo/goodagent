//! Recorded samples as the 16 kHz, 16-bit mono WAV that speech servers expect.

pub const RATE: u32 = 16_000;

/// Mono samples at `from` Hz resampled to `RATE` by linear interpolation.
pub fn resample(samples: &[f32], from: u32) -> Vec<f32> {
    if from == RATE || samples.is_empty() || from == 0 {
        return samples.to_vec();
    }
    let step = f64::from(from) / f64::from(RATE);
    let count = (samples.len() as f64 / step) as usize;
    (0..count)
        .map(|i| {
            let position = i as f64 * step;
            let index = position as usize;
            let next = samples.get(index + 1).unwrap_or(&samples[index]);
            let fraction = (position - index as f64) as f32;
            samples[index] + (next - samples[index]) * fraction
        })
        .collect()
}

/// A WAV file of 16 kHz mono samples.
pub fn encode(samples: &[f32]) -> Vec<u8> {
    let data_len = (samples.len() * 2) as u32;
    let mut bytes = Vec::with_capacity(44 + data_len as usize);
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36 + data_len).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes()); // PCM
    bytes.extend_from_slice(&1u16.to_le_bytes()); // mono
    bytes.extend_from_slice(&RATE.to_le_bytes());
    bytes.extend_from_slice(&(RATE * 2).to_le_bytes());
    bytes.extend_from_slice(&2u16.to_le_bytes());
    bytes.extend_from_slice(&16u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&data_len.to_le_bytes());
    for sample in samples {
        let value = (sample.clamp(-1.0, 1.0) * f32::from(i16::MAX)) as i16;
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wav_has_the_header_and_two_bytes_per_sample() {
        let wav = encode(&[0.0, 1.0, -1.0, 2.0]);
        assert_eq!(&wav[..4], b"RIFF");
        assert_eq!(&wav[8..16], b"WAVEfmt ");
        assert_eq!(u32::from_le_bytes(wav[24..28].try_into().unwrap()), RATE);
        assert_eq!(wav.len(), 44 + 8);
        assert_eq!(i16::from_le_bytes([wav[46], wav[47]]), i16::MAX);
        assert_eq!(i16::from_le_bytes([wav[50], wav[51]]), i16::MAX, "clamped");
    }

    #[test]
    fn resampling_keeps_the_duration() {
        let second_at_48k = vec![0.5; 48_000];
        let resampled = resample(&second_at_48k, 48_000);
        assert_eq!(resampled.len(), RATE as usize);
        assert!(resampled.iter().all(|s| (*s - 0.5).abs() < 1e-6));
        assert_eq!(resample(&[0.1, 0.2], RATE), vec![0.1, 0.2]);
    }
}
