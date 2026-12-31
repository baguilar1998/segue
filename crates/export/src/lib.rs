//! Renders a saved mix to an audio file. This is the one place where Segue
//! writes music to disk, and it only does so when the DJ asks.
//!
//! The mix is played again on the same engine as any replay, about thirty
//! times faster than it sounds and away from the sound card. Only the main
//! output is kept, never the headphones.
//!
//! The file is a stereo WAV of 24 bits at the mix's own sample rate. With 24
//! bits the rounding is far below anything that can be heard, so there is no
//! need to hide it under noise as with 16, and a quiet mix can be turned up
//! later. It costs half as much space again: about 16 MB a minute.

mod beside;
mod wav;

use std::io::{self, BufWriter, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use segue_mixlog::Mix;
use segue_player::{Replay, Tracks, STEP};

/// Frames played between looks at `stop`: about a second and a half of sound,
/// which takes a twentieth of a second.
const PART: usize = STEP * 1000;

/// A saved mix: every move since its session began, and the frames between
/// which it was recorded.
#[derive(Clone, Copy)]
pub struct Take<'a> {
    pub mix: &'a Mix,
    pub start: u64,
    pub end: u64,
}

/// A finished file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Exported {
    /// Its length. Divide by the sample rate for seconds.
    pub frames: u64,
    /// Samples louder than a file can hold, which were cut to the loudest it
    /// can. The engine's own limiter should leave none.
    pub clipped: u64,
}

/// Writes a mix to a WAV file, or says in a sentence why it can't. `tracks`
/// needs every track in the mix. `progress` is told the share that is done,
/// from 0 to 1. Set `stop` to give up, and there is no result.
///
/// The file only appears under its name once it is whole. Until then, and if
/// anything goes wrong, whatever had that name stays as it was.
pub fn export(
    take: Take,
    tracks: &Tracks,
    to: &Path,
    stop: &AtomicBool,
    mut progress: impl FnMut(f64),
) -> Result<Option<Exported>, String> {
    let Take { mix, start, end } = take;
    let frames = end.saturating_sub(start);
    if frames == 0 {
        return Err("There is nothing in this mix to export".into());
    }
    let header = wav::header(mix.header.sample_rate, frames)
        .ok_or("This mix is too long for a WAV file, which holds about four hours")?;
    // Before there is a file: this is where a missing track shows.
    let mut replay = Replay::new(mix.clone(), tracks)?;

    beside::write(to, |file| {
        let mut out = BufWriter::new(file);
        out.write_all(&header).map_err(|e| unwritten(&e))?;
        let mut clipped = 0;
        let mut sound = vec![0.0; PART * 2];
        let mut bytes = Vec::with_capacity(PART * wav::FRAME);
        while replay.position() < end {
            if stop.load(Ordering::Relaxed) {
                return Ok(None);
            }
            let at = replay.position();
            progress(at as f64 / end as f64);
            // The session up to the mix is played too, but not kept.
            if at < start {
                let next = start.min(at + PART as u64);
                replay.skip_to(next).map_err(|e| e.to_string())?;
                continue;
            }
            let part = (end - at).min(PART as u64) as usize;
            let sound = &mut sound[..part * 2];
            replay.render(sound).map_err(|e| e.to_string())?;
            bytes.clear();
            clipped += wav::encode(sound, &mut bytes);
            out.write_all(&bytes).map_err(|e| unwritten(&e))?;
        }
        out.flush().map_err(|e| unwritten(&e))?;
        progress(1.0);
        Ok((!stop.load(Ordering::Relaxed)).then_some(Exported { frames, clipped }))
    })
}

/// Why a file couldn't be written, for the DJ.
fn unwritten(e: &io::Error) -> String {
    let why = match e.kind() {
        io::ErrorKind::StorageFull => "the disk is full".into(),
        io::ErrorKind::PermissionDenied => "Segue isn't allowed to write there".into(),
        io::ErrorKind::ReadOnlyFilesystem => "the disk is read-only".into(),
        io::ErrorKind::NotFound => "the folder isn't there".into(),
        _ => e.to_string(),
    };
    format!("The file wasn't written: {why}")
}
