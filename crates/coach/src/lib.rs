//! Measures the blends in a saved mix and says what might be worth another
//! try.
//!
//! The mix is played through the engine again, and every stretch where both
//! decks are heard is a blend. [`Facts`] are what was measured in one, and a
//! [`Note`] puts one of them into words: what happened, and something to try.
//! Notes are never a judgement of taste, and a fact that can't be measured
//! well is `None` rather than a guess.

mod compare;
mod hits;
mod measure;
mod notes;
mod trace;

use std::sync::atomic::AtomicBool;

use segue_library::Section;
use segue_mixlog::Mix;
use segue_player::{OnDeck, Tracks};

pub use compare::{compare, Change, Comparison, Measure, Retake, Row};
pub use measure::{Bass, Beats, Effect, Facts, Keys, Start, Tempo, Volume};
pub use notes::{About, Help, Note};

/// Both decks heard at once.
#[derive(Clone, Debug, PartialEq)]
pub struct Blend {
    /// The titles of the track that was playing and the one that came in.
    pub from: String,
    pub to: String,
    /// Fingerprints of the same two. Titles can change or repeat, and these
    /// don't.
    pub sounds: [String; 2],
    /// In seconds from the start of the mix.
    pub start: f64,
    pub end: f64,
    pub facts: Facts,
    /// In the order they happened.
    pub notes: Vec<Note>,
}

/// Measures every blend in a mix that was recorded between these frames.
/// `tracks` needs every track in it, and `sections` gives the parts of each,
/// as the DJ corrected them. This plays it through, about thirty times faster
/// than it sounds. Set `stop` to give up.
pub fn listen(
    mix: &Mix,
    start: u64,
    end: u64,
    tracks: &Tracks,
    sections: impl Fn(&OnDeck) -> Result<Vec<Section>, String>,
    stop: &AtomicBool,
) -> Result<Vec<Blend>, String> {
    let trace = trace::trace(mix, start, end, tracks, sections, stop)?;
    let blends = trace.blends().into_iter().map(|part| {
        let facts = measure::measure(&trace, &part);
        let title = |deck: usize| trace.songs[part.on[deck]].track.title.clone();
        let (start, end) = (trace.points[part.from].at, trace.points[part.to].at);
        Blend {
            from: title(1 - part.new),
            to: title(part.new),
            sounds: [1 - part.new, part.new].map(|d| trace.sounds[part.on[d]].clone()),
            start,
            end,
            notes: notes::notes(&facts, start, end),
            facts,
        }
    });
    Ok(blends.collect())
}
