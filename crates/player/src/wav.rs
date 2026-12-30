//! Writes sound to a WAV file, for listening to a mix outside Segue.

use std::io::{self, Write};

/// Writes stereo sound as 32-bit float WAV, which keeps every bit.
pub fn write(out: &mut impl Write, sample_rate: u32, sound: &[f32]) -> io::Result<()> {
    let bytes = u32::try_from(sound.len() * 4)
        .ok()
        .filter(|b| *b <= u32::MAX - 36)
        .ok_or_else(|| io::Error::other("too long for a WAV file"))?;
    out.write_all(b"RIFF")?;
    out.write_all(&(36 + bytes).to_le_bytes())?;
    out.write_all(b"WAVEfmt ")?;
    out.write_all(&16u32.to_le_bytes())?;
    // 3 is floating point; 2 is stereo.
    out.write_all(&3u16.to_le_bytes())?;
    out.write_all(&2u16.to_le_bytes())?;
    out.write_all(&sample_rate.to_le_bytes())?;
    out.write_all(&(sample_rate * 8).to_le_bytes())?;
    out.write_all(&8u16.to_le_bytes())?;
    out.write_all(&32u16.to_le_bytes())?;
    out.write_all(b"data")?;
    out.write_all(&bytes.to_le_bytes())?;
    for v in sound {
        out.write_all(&v.to_le_bytes())?;
    }
    Ok(())
}
