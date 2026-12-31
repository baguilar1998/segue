//! Suggests what to do next, from what plays on each deck now and later.
//!
//! These are rules of thumb about when a blend is easy, not judgements of
//! taste. There is one at a time, and none when nothing useful can be said.

use segue_library::Section;
use segue_player::DeckView;

use crate::screen::TrackInfo;

/// A track stretched by more than this share of its tempo is easy to hear.
const REACH: f64 = 0.10;
/// Decks further apart than this drift audibly within a few bars.
const DRIFT: f64 = 0.003;
/// A low knob above this lets the bass through.
const LOW_OPEN: f64 = 0.25;
/// Starting the next track with fewer beats than this left is too late.
const ROOM: i64 = 8 * 4;
/// How long to blend, in beats, where the track offers no better place.
const BLEND: i64 = 16 * 4;
/// Changes further off than this aren't worth mentioning during a blend.
const SOON: i64 = 32;

#[derive(Clone, Copy)]
struct Deck<'a> {
    number: usize,
    track: &'a TrackInfo,
    view: &'a DeckView,
}

/// What to do next, if there is something. The decks come in order, and are
/// `None` when empty.
pub fn suggest(decks: [Option<(&TrackInfo, &DeckView)>; 2], crossfader: f64) -> Option<String> {
    let deck = |i: usize| {
        decks[i].map(|(track, view)| Deck {
            number: i + 1,
            track,
            view,
        })
    };
    let (one, two) = (deck(0)?, deck(1)?);
    match (one.view.playing, two.view.playing) {
        (true, false) => before(one, two),
        (false, true) => before(two, one),
        (true, true) if one.heard(crossfader) && two.heard(1.0 - crossfader) => {
            // The one nearer its end is on its way out.
            if one.share() >= two.share() {
                during(one, two)
            } else {
                during(two, one)
            }
        }
        _ => None,
    }
}

/// One deck plays and the next track waits.
fn before(playing: Deck, next: Deck) -> Option<String> {
    let (from, to) = (playing.bpm(), next.track.bpm);
    if from <= 0.0 || to <= 0.0 || playing.view.looping.is_some() {
        return None;
    }
    let n = next.number;
    if apart(from, to) > REACH {
        return Some(format!(
            "Too far apart in tempo to blend ({from:.0} and {to:.0} BPM). Try a hard cut"
        ));
    }
    let track = playing.track;
    let left = playing.beats_until(track.duration);
    let point = track
        .sections
        .windows(2)
        .filter(|w| w[1].start >= track.duration / 2.0)
        .filter_map(|w| Some((playing.beats_until(w[1].start), easier(&w[0], &w[1])?)))
        // Still in time to start during the first bar of it.
        .find(|(beats, _)| *beats > -4 && left - beats >= ROOM);
    if let Some((beats, why)) = point {
        let when = when(beats);
        return Some(format!(
            "Start deck {n} {when}, when deck {} {why}",
            playing.number
        ));
    }
    let number = playing.number;
    if left > BLEND {
        let (wait, blend) = (bars(left - BLEND), bars(BLEND));
        Some(format!(
            "Start deck {n} in {wait}, {blend} before deck {number} ends"
        ))
    } else if left > 0 {
        let bars = bars(left);
        Some(format!("Start deck {n} now. Deck {number} ends in {bars}"))
    } else {
        None
    }
}

/// Both decks are heard.
fn during(out: Deck, coming: Deck) -> Option<String> {
    let (a, b) = (out.bpm(), coming.bpm());
    if a > 0.0 && b > 0.0 && apart(a, b) > DRIFT {
        return Some(format!(
            "The decks are drifting apart ({a:.1} and {b:.1} BPM). Press Sync on deck {}",
            coming.number
        ));
    }
    let (from, to) = (out.section()?, coming.section()?);
    let (from_open, to_open) = (out.view.low > LOW_OPEN, coming.view.low > LOW_OPEN);
    if from.bass && to.bass && from_open && to_open {
        return Some(format!(
            "Both basslines are playing. Turn down the low on deck {}",
            out.number
        ));
    }
    if !(from.bass && from_open) || coming.view.looping.is_some() {
        return None;
    }
    // The new bass comes in by itself, or waits behind its knob for the next
    // section to start.
    let mut later = coming.track.sections.iter();
    let change = later.find(|s| s.start > coming.view.seconds && s.bass)?;
    let change = coming.beats_until(change.start);
    (change <= 4 * SOON).then(|| format!("Swap the bass {}", when(change)))
}

impl Deck<'_> {
    /// As it plays now.
    fn bpm(&self) -> f64 {
        self.track.bpm * self.view.tempo
    }

    /// How much of the track has played.
    fn share(&self) -> f64 {
        self.view.seconds / self.track.duration.max(0.001)
    }

    /// `away` is how far the crossfader is towards the other deck.
    fn heard(&self, away: f64) -> bool {
        self.view.volume > 0.05 && away < 0.95
    }

    fn section(&self) -> Option<&Section> {
        let at = self.view.seconds;
        let mut sections = self.track.sections.iter();
        sections.find(|s| s.start <= at && at < s.end)
    }

    /// Negative if it has passed.
    fn beats_until(&self, seconds: f64) -> i64 {
        // Sections start on a beat, give or take a rounding.
        let beat = |s: f64| self.track.beats.partition_point(|b| *b < s - 0.02) as i64;
        beat(seconds) - beat(self.view.seconds)
    }
}

/// How far one tempo is from the other, as a share of it. Half and double
/// time blend too.
fn apart(from: f64, to: f64) -> f64 {
    [0.5, 1.0, 2.0]
        .map(|times| (from * times / to - 1.0).abs())
        .into_iter()
        .fold(f64::INFINITY, f64::min)
}

/// Why the second section leaves more room for another track, if it does.
fn easier(before: &Section, after: &Section) -> Option<&'static str> {
    if before.bass && !after.bass {
        Some("loses its bass")
    } else if before.melody && !after.melody {
        Some("loses its melody")
    } else if after.name == "Outro" && before.name != "Outro" {
        Some("reaches its outro")
    } else {
        None
    }
}

fn when(beats: i64) -> String {
    if beats <= 0 {
        "now".into()
    } else {
        format!("in {}", bars(beats))
    }
}

fn bars(beats: i64) -> String {
    match (beats + 3) / 4 {
        1 => "1 bar".into(),
        n => format!("{n} bars"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// At 120 BPM a bar is two seconds. Each section lasts 16 bars.
    fn track(bpm: f64, plays: &[(&str, [bool; 3])]) -> TrackInfo {
        let beat = 60.0 / bpm;
        let length = 64.0 * beat;
        let sections = plays.iter().enumerate().map(|(n, (name, plays))| Section {
            start: n as f64 * length,
            end: (n + 1) as f64 * length,
            name: (*name).into(),
            drums: plays[0],
            bass: plays[1],
            melody: plays[2],
            corrected: false,
        });
        TrackInfo {
            bpm,
            duration: plays.len() as f64 * length,
            beats: (0..plays.len() * 64).map(|n| n as f64 * beat).collect(),
            sections: sections.collect(),
            ..TrackInfo::default()
        }
    }

    fn song(bpm: f64) -> TrackInfo {
        track(
            bpm,
            &[
                ("Intro", [true, false, false]),
                ("Drop", [true, true, true]),
                ("Drop", [true, true, true]),
                ("Outro", [true, false, false]),
            ],
        )
    }

    fn at(seconds: f64, playing: bool) -> DeckView {
        DeckView {
            loaded: true,
            playing,
            seconds,
            tempo: 1.0,
            low: 0.5,
            volume: 1.0,
            ..DeckView::default()
        }
    }

    fn say(one: (&TrackInfo, &DeckView), two: (&TrackInfo, &DeckView)) -> String {
        suggest([Some(one), Some(two)], 0.5).unwrap_or_default()
    }

    #[test]
    fn the_next_track_starts_where_the_first_makes_room() {
        let (a, b) = (song(120.0), song(124.0));
        let waiting = at(0.0, false);
        let told = |seconds| say((&a, &at(seconds, true)), (&b, &waiting));
        // The outro starts at 96 seconds, 28 bars after 40.
        assert_eq!(
            told(40.0),
            "Start deck 2 in 28 bars, when deck 1 loses its bass"
        );
        assert_eq!(
            told(94.1),
            "Start deck 2 in 1 bar, when deck 1 loses its bass"
        );
        assert_eq!(told(96.0), "Start deck 2 now, when deck 1 loses its bass");
        assert_eq!(told(100.0), "Start deck 2 now. Deck 1 ends in 14 bars");
        assert_eq!(
            say((&b, &waiting), (&a, &at(40.0, true))),
            "Start deck 1 in 28 bars, when deck 2 loses its bass"
        );
    }

    #[test]
    fn a_change_too_near_the_end_is_no_place_to_start() {
        let mut a = song(120.0);
        // The bass goes only two bars before the end, at 124 seconds.
        a.sections[2].end = 124.0;
        a.sections[3].start = 124.0;
        let (b, waiting) = (song(124.0), at(0.0, false));
        let told = |seconds| say((&a, &at(seconds, true)), (&b, &waiting));
        assert_eq!(
            told(40.0),
            "Start deck 2 in 28 bars, 16 bars before deck 1 ends"
        );
        assert_eq!(told(96.0), "Start deck 2 now. Deck 1 ends in 16 bars");
        assert_eq!(told(124.0), "Start deck 2 now. Deck 1 ends in 2 bars");
    }

    #[test]
    fn a_loop_puts_off_the_change() {
        let (a, b) = (song(120.0), song(124.0));
        let looping = DeckView {
            looping: Some((40.0, 48.0)),
            ..at(41.0, true)
        };
        assert_eq!(say((&a, &looping), (&b, &at(0.0, false))), "");
    }

    #[test]
    fn tracks_too_far_apart_get_a_cut() {
        let (a, b, half) = (song(100.0), song(147.0), song(74.0));
        let (on, off) = (at(10.0, true), at(0.0, false));
        assert_eq!(
            say((&a, &on), (&b, &off)),
            "Too far apart in tempo to blend (100 and 147 BPM). Try a hard cut"
        );
        assert!(say((&half, &on), (&b, &off)).starts_with("Start deck 2 in"));
    }

    #[test]
    fn two_basslines_are_one_too_many() {
        let (a, b) = (song(120.0), song(120.0));
        let out = at(70.0, true);
        let clash = at(40.0, true);
        assert_eq!(
            say((&a, &out), (&b, &clash)),
            "Both basslines are playing. Turn down the low on deck 1"
        );
        assert_eq!(
            say((&b, &clash), (&a, &out)),
            "Both basslines are playing. Turn down the low on deck 2"
        );
        // Its low is down, so it waits for the next section, at 64 seconds.
        let held = DeckView { low: 0.0, ..clash };
        assert_eq!(say((&a, &out), (&b, &held)), "Swap the bass in 12 bars");
        // In its intro the new track has no bass yet.
        assert_eq!(
            say((&a, &out), (&b, &at(16.0, true))),
            "Swap the bass in 8 bars"
        );
        assert_eq!(say((&a, &out), (&b, &at(31.8, true))), "Swap the bass now");
        // The first track's bass is out, so the swap is done.
        let done = DeckView { low: 0.0, ..out };
        assert_eq!(say((&a, &done), (&b, &at(40.0, true))), "");
    }

    #[test]
    fn drifting_decks_are_pointed_out() {
        let (a, b) = (song(120.0), song(122.0));
        assert_eq!(
            say((&a, &at(70.0, true)), (&b, &at(10.0, true))),
            "The decks are drifting apart (120.0 and 122.0 BPM). Press Sync on deck 2"
        );
        // Nobody hears a deck that is faded out.
        let silent = DeckView {
            volume: 0.0,
            ..at(10.0, true)
        };
        assert_eq!(say((&a, &at(70.0, true)), (&b, &silent)), "");
    }

    #[test]
    fn says_nothing_when_it_knows_nothing() {
        let a = song(120.0);
        let none = TrackInfo::default();
        assert_eq!(suggest([Some((&a, &at(0.0, true))), None], 0.5), None);
        assert_eq!(say((&a, &at(1.0, true)), (&none, &at(0.0, false))), "");
        assert_eq!(say((&none, &at(1.0, true)), (&none, &at(1.0, true))), "");
        assert_eq!(say((&a, &at(0.0, false)), (&a, &at(0.0, false))), "");
    }
}
