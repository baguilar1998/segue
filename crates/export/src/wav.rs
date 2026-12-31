//! Stereo WAV with 24 bits a sample.

/// Bytes in a frame: two samples of three bytes.
pub const FRAME: usize = 6;
/// Full volume. The loudest sample is one step below it.
const FULL: f32 = 8_388_608.0;

/// Everything in the file before the sound, or `None` if it would be longer
/// than a WAV file can say.
pub fn header(sample_rate: u32, frames: u64) -> Option<Vec<u8>> {
    let frame = FRAME as u32;
    let bytes = u32::try_from(frames.checked_mul(FRAME as u64)?).ok()?;
    let mut out = Vec::with_capacity(44);
    out.extend(b"RIFF");
    out.extend(bytes.checked_add(36)?.to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(16u32.to_le_bytes());
    // Whole numbers, and two channels.
    out.extend(1u16.to_le_bytes());
    out.extend(2u16.to_le_bytes());
    out.extend(sample_rate.to_le_bytes());
    out.extend((sample_rate * frame).to_le_bytes());
    out.extend((frame as u16).to_le_bytes());
    out.extend(24u16.to_le_bytes());
    out.extend(b"data");
    out.extend(bytes.to_le_bytes());
    Some(out)
}

/// Adds sound as the file keeps it. What is over full volume is cut to the
/// loudest there is, never wrapped round to the other side. Returns how many
/// samples that was.
pub fn encode(sound: &[f32], out: &mut Vec<u8>) -> u64 {
    let mut clipped = 0;
    for v in sound {
        clipped += u64::from(v.abs() > 1.0);
        let n = (v * FULL).round().clamp(-FULL, FULL - 1.0) as i32;
        out.extend(&n.to_le_bytes()[..3]);
    }
    clipped
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encoded(sound: &[f32]) -> (Vec<i32>, u64) {
        let mut out = Vec::new();
        let clipped = encode(sound, &mut out);
        let whole = |b: &[u8]| i32::from_le_bytes([0, b[0], b[1], b[2]]) >> 8;
        (out.chunks(3).map(whole).collect(), clipped)
    }

    #[test]
    fn samples_keep_their_size_and_sign() {
        let (samples, clipped) = encoded(&[0.0, 0.5, -0.5, 1.0 / FULL, -1.0 / FULL, -1.0, 1.0]);
        assert_eq!(
            samples,
            [0, 4_194_304, -4_194_304, 1, -1, -8_388_608, 8_388_607]
        );
        assert_eq!(clipped, 0, "full volume is not too loud");
    }

    #[test]
    fn what_is_too_loud_is_cut_and_counted() {
        let (samples, clipped) = encoded(&[1.01, -1.01, 40.0, -400.0, f32::INFINITY, 0.99]);
        let (most, least) = (8_388_607, -8_388_608);
        assert_eq!(samples[..5], [most, least, most, least, most]);
        assert!((samples[5] - 8_304_722).abs() <= 1);
        assert_eq!(clipped, 5);
    }

    #[test]
    fn the_header_knows_its_limits() {
        let header = header(44_100, 10).unwrap();
        assert_eq!(header.len(), 44);
        assert_eq!(header[4..8], 96u32.to_le_bytes());
        assert_eq!(header[28..32], 264_600u32.to_le_bytes());
        assert_eq!(header[40..], 60u32.to_le_bytes());
        let hours = |n: u64| super::header(44_100, n * 3600 * 44_100);
        assert!(hours(4).is_some());
        assert!(hours(5).is_none());
    }
}
