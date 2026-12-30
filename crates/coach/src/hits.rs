//! Checks a track's beats against its sound.
//!
//! Beats are found by an analysis that can be wrong, and some parts of a
//! track have none to hear. How far apart two decks were is only worth saying
//! where both tracks have a kick, or something as clear, on their beats.

use opendj_engine::Track;

/// Where the peaks of the bass, of everything, of the highs and of the middle
/// are in a waveform's slice, the surest first.
const BASS: usize = 0;
const BANDS: [usize; 4] = [BASS, 3, 2, 1];
/// How far from its beat a hit is looked for, in seconds.
const REACH: f64 = 0.06;
/// A hit is at least this much louder than what is just before it, out of 255.
/// Little, as loud tracks leave a kick no room to stand out. That hits keep
/// coming at the same place says more.
const RISE: u8 = 12;
/// The sound before and after a hit is taken over this long, in seconds.
const NEAR: f64 = 0.01;
/// Hits this near to the usual place come at that place, in seconds.
const SPREAD: f64 = 0.008;
/// The share of beats that need one there. Chance gives about a fifth.
const SHARE: f64 = 0.6;
/// Fewer beats than this say nothing.
const FEWEST: usize = 12;

/// How much later one track's hits come after its beats than the other's do, in
/// seconds. `None` if either has no clear hits on these beats.
pub(crate) fn apart(tracks: [&Track; 2], beats: [&[f64]; 2]) -> Option<f64> {
    let on = |n: usize, band| late(tracks[n], beats[n], band);
    // With the kick between the beats, those are half a beat out, and hats
    // would seem to prove them right.
    let between = |n: usize| {
        let halves: Vec<f64> = beats[n].iter().map(|b| b + 0.5).collect();
        on(n, BASS).is_none() && late(tracks[n], &halves, BASS).is_some()
    };
    if between(0) || between(1) {
        return None;
    }
    // Highs come some ms sooner than lows, so the same band is best.
    let both = |band| Some(on(1, band)? - on(0, band)?);
    let any = |n| BANDS.into_iter().find_map(|band| on(n, band));
    let same = BANDS.into_iter().find_map(both);
    same.or_else(|| Some(any(1)? - any(0)?))
}

/// How long after its beats a track's hits come, in seconds, in one band.
/// `None` if they don't keep coming at the same place.
fn late(track: &Track, beats: &[f64], band: usize) -> Option<f64> {
    let wave = &track.waveform;
    let slices = wave.levels.first()?;
    let per_second = wave.bins_per_second;
    if per_second <= 0.0 || beats.len() < FEWEST {
        return None;
    }
    let near = ((NEAR * per_second) as usize).max(1);
    let hit = |beat: &f64| {
        let at = track.seconds_at(*beat);
        let slice = |s: f64| ((s * per_second).max(0.0) as usize).min(slices.len());
        let peak = |from: usize, to: usize| {
            let part = slices[from.min(slices.len())..to.min(slices.len())].iter();
            part.map(|b| b[band]).max().unwrap_or(0)
        };
        // Where it gets louder by the most.
        let rise = |i: usize| {
            let before = peak(i.saturating_sub(near), i);
            (peak(i, i + near).saturating_sub(before), before)
        };
        let places = slice(at - REACH)..slice(at + REACH);
        let (top, i) = places.map(|i| (rise(i), i)).max_by_key(|(r, _)| r.0)?;
        if top.0 < RISE {
            return None;
        }
        // Half way up from what was there before.
        let half = top.1 + top.0 / 2;
        let first = i.saturating_sub(near);
        let up = slices[first..].iter().take(3 * near);
        let up = up.take_while(|b| b[band] < half).count();
        Some((first + up) as f64 / per_second - at)
    };
    let hits: Vec<f64> = beats.iter().filter_map(hit).collect();
    let usual = median(hits.iter().copied());
    let there = hits.iter().filter(|h| (*h - usual).abs() <= SPREAD);
    (there.count() as f64 >= beats.len() as f64 * SHARE).then_some(usual)
}

/// The middle value, or 0 if there is none.
pub(crate) fn median(values: impl Iterator<Item = f64>) -> f64 {
    let mut all: Vec<f64> = values.collect();
    if all.is_empty() {
        return 0.0;
    }
    let n = all.len() / 2;
    *all.select_nth_unstable_by(n, f64::total_cmp).1
}
