//! Works out what is playing in each part of a track, from its waveform.
//!
//! This is a measurement, not a separation: it looks for hits, for bass that
//! goes on between them, and for middle tones that do. A deep kick with a long
//! tail can pass for bass, and singing counts as melody.

use opendj_engine::track::MarkerKind;
use opendj_engine::{Track, WaveformBin};

#[cfg(doc)]
use crate::Library;

/// Where the bass, middle and treble are in a slice of the waveform.
const BASS: usize = 4;
const MIDDLE: usize = 5;
const TREBLE: usize = 6;
/// Quieter than this isn't heard as playing, as a share of full volume.
const FLOOR: f32 = 0.012;
/// Something plays if it is this loud next to where it is loudest.
const SHARE: f32 = 0.3;
/// Changes that last fewer bars than this are fills, not sections.
const SHORTEST: usize = 4;

/// A part of a track, such as its intro.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Section {
    /// In seconds.
    pub start: f64,
    pub end: f64,
    /// Such as "Intro" or "Drop". A guess, and empty if there is none.
    pub name: String,
    pub drums: bool,
    pub bass: bool,
    pub melody: bool,
    /// Whether the DJ set this label, rather than the measurement.
    pub corrected: bool,
}

impl Section {
    fn plays(&self) -> [bool; 3] {
        [self.drums, self.bass, self.melody]
    }
}

/// How loud each thing is in a bar.
#[derive(Clone, Copy, Default)]
struct Bar {
    start: f64,
    kick: f32,
    hats: f32,
    bass: f32,
    melody: f32,
}

/// The parts of a track that has been analysed, in order, as measured. Use
/// [`Library::sections`] for what to show and act on: it has the DJ's
/// corrections. A new one starts
/// where openDJ found a phrase, and wherever something comes in or drops out
/// for at least [`SHORTEST`] bars.
pub fn measured_sections(track: &Track) -> Vec<Section> {
    let bars = bars(track);
    if bars.is_empty() {
        return Vec::new();
    }
    let loudest = |of: fn(&Bar) -> f32| at_share(bars.iter().map(of).collect(), 0.9);
    let limits = [
        loudest(|b| b.kick),
        loudest(|b| b.hats),
        loudest(|b| b.bass),
        loudest(|b| b.melody),
    ]
    .map(|top| (top * SHARE).max(FLOOR));
    let mut found: Vec<Section> = Vec::new();
    let markers = track.info.markers.iter();
    let mut phrases: Vec<_> = markers
        .filter(|m| m.kind == MarkerKind::Phrase)
        .map(|m| (m.seconds, m.end.unwrap_or(track.duration), m.name.as_str()))
        .collect();
    if phrases.is_empty() {
        // Too steady or too short to have any. It still has things playing.
        phrases.push((0.0, track.duration, ""));
    }
    for (start, end, name) in phrases {
        // Bars that only touch the edge say more about the next part.
        let inside = |b: &&Bar| b.start >= start - 0.05 && b.start < end - 0.05;
        let inside: Vec<Bar> = bars.iter().filter(inside).copied().collect();
        // Bars left over at the end belong to the last few.
        let groups = (inside.len() / SHORTEST).max(1);
        let first = found.len();
        for n in 0..groups {
            let from = n * SHORTEST;
            let to = if n + 1 == groups {
                inside.len()
            } else {
                from + SHORTEST
            };
            let usual =
                |of: fn(&Bar) -> f32| at_share(inside[from..to].iter().map(of).collect(), 0.5);
            let section = Section {
                start: if n == 0 { start } else { inside[from].start },
                end,
                name: name.into(),
                drums: usual(|b| b.kick) > limits[0] || usual(|b| b.hats) > limits[1],
                bass: usual(|b| b.bass) > limits[2],
                melody: usual(|b| b.melody) > limits[3],
                corrected: false,
            };
            match found[first..].last_mut() {
                Some(last) if last.plays() == section.plays() => {}
                Some(last) => {
                    last.end = section.start;
                    found.push(section);
                }
                None => found.push(section),
            }
        }
    }
    found
}

fn bars(track: &Track) -> Vec<Bar> {
    let wave = &track.waveform;
    let Some(slices) = wave.levels.first() else {
        return Vec::new();
    };
    if track.bpm <= 0.0 || wave.bins_per_second <= 0.0 {
        return Vec::new();
    }
    let slice = |s: f64| ((s * wave.bins_per_second).max(0.0) as usize).min(slices.len());
    let first = (track.beat_at(0.0) / 4.0 - 1e-6).ceil() * 4.0;
    (0..)
        .map(|n| first + 4.0 * f64::from(n))
        .map(|beat| (track.seconds_at(beat), track.seconds_at(beat + 4.0)))
        .take_while(|(from, to)| to > from && *to <= track.duration)
        .map(|(start, end)| {
            let bar = &slices[slice(start)..slice(end)];
            // A kick makes the first quarter of each beat louder than any
            // other. The notes of a bass line are about as loud as each other.
            let quarter = (end - start) / 16.0;
            let bass = |n: i32| {
                let at = start + f64::from(n) * quarter;
                let part = &slices[slice(at)..slice(at + quarter)];
                let level = |b: &WaveformBin| (f32::from(b[BASS]) / 255.0).powi(2);
                part.iter().map(level).sum::<f32>() / part.len().max(1) as f32
            };
            let kick = (0..4).map(|beat| {
                let rest = (1..4).map(|q| bass(4 * beat + q)).fold(0.0, f32::max);
                (bass(4 * beat) - rest).max(0.0)
            });
            let kick = kick.sum::<f32>() / 4.0;
            // How loud a band is for all but this share of the bar.
            let level = |band: usize, share: f32| {
                let band = bar.iter().map(|b| (f32::from(b[band]) / 255.0).powi(2));
                at_share(band.collect(), share)
            };
            // Hits are loud for a moment. Notes last.
            let (bass, melody) = (level(BASS, 0.4), level(MIDDLE, 0.4));
            let hats = (level(TREBLE, 0.92) - level(TREBLE, 0.4)).max(0.0);
            Bar {
                start,
                kick,
                hats,
                bass,
                melody,
            }
        })
        .collect()
}

/// The value which this share of them are below.
fn at_share(mut values: Vec<f32>, share: f32) -> f32 {
    if values.is_empty() {
        return 0.0;
    }
    let n = ((values.len() - 1) as f32 * share) as usize;
    *values.select_nth_unstable_by(n, f32::total_cmp).1
}
