//! Puts the facts of a blend into words.
//!
//! The titles are left out, as there can be little room for them: "the new
//! track" is the one that came in.

use crate::measure::{Beats, Facts, Start, FLAM};

/// Facts that lasted for less than this aren't worth a note, in seconds.
const BRIEF: f64 = 2.0;
/// The same for two melodies, which often get along.
const MELODIES: f64 = 8.0;
/// Drops and rises smaller than these are hard to notice, in dB.
const DROP: f64 = 4.0;
const STEP: f64 = 3.0;
/// Tracks sound changed when they are this much faster or slower.
const STRETCH: f64 = 0.06;
/// The most notes for one blend.
const MOST: usize = 4;

/// What a note is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum About {
    Beats,
    Bass,
    Start,
    Volume,
    Tempo,
    Keys,
}

/// One thing that happened in a blend.
#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    pub about: About,
    /// In seconds from the start of the mix.
    pub at: f64,
    /// What was measured, such as "Both basslines played together for 16 s".
    pub what: String,
    /// Something to do about it, such as "Wait 2 more bars before starting it".
    pub hint: String,
}

pub(crate) fn notes(facts: &Facts, start: f64, end: f64) -> Vec<Note> {
    let mut notes = Vec::new();
    let mut say = |about, at, what: String, hint: String| {
        notes.push(Note {
            about,
            at,
            what,
            hint,
        });
    };
    // The most important first.
    if let Some(t) = facts.tempo.as_ref().filter(|t| !t.fits) {
        let [a, b] = t.bpm;
        say(
            About::Tempo,
            start,
            format!("The tracks played at {a:.0} and {b:.0} BPM, too far apart to line up"),
            "Try a quick cut between them".into(),
        );
    }
    if let Some(b) = facts.beats.as_ref().filter(|b| b.apart >= BRIEF) {
        let (what, hint) = beats(b, facts.tempo.as_ref().map(|t| t.bpm));
        say(About::Beats, b.apart_at, what, hint);
    }
    if let Some(b) = facts.bass.as_ref().filter(|b| b.longest >= BRIEF) {
        say(
            About::Bass,
            b.at,
            format!("Both basslines played together for {:.0} s", b.longest),
            "Keep one low knob down until you swap them".into(),
        );
    }
    if let Some(s) = facts.start.as_ref().filter(|s| s.bars != 0) {
        let (what, hint) = phrase(s);
        say(About::Start, s.at, what, hint);
    }
    if let Some(v) = &facts.volume {
        let levels = v.before.iter().chain(&v.after).copied();
        let drop = levels.fold(f64::INFINITY, f64::min) - v.lowest;
        // The music may have got quieter too. That isn't the DJ's doing.
        let drop = drop.min(v.faders);
        if drop >= DROP {
            say(
                About::Volume,
                v.lowest_at,
                format!("The volume dropped by {drop:.0} dB during the blend"),
                "Bring the new track up before the old one goes down".into(),
            );
        }
        if let (Some(before), Some(after), true) = (v.before, v.after, v.alike) {
            let up = after - before;
            if up.abs() >= STEP {
                let (louder, turn) = if up > 0.0 {
                    ("louder", "down")
                } else {
                    ("quieter", "up")
                };
                say(
                    About::Volume,
                    end,
                    format!(
                        "The new track was {:.0} dB {louder} than the old one",
                        up.abs()
                    ),
                    format!("Turn its trim {turn} until their meters match"),
                );
            }
        }
    }
    if let Some(k) = &facts.keys {
        if !k.fit && k.melodies >= MELODIES {
            let [a, b] = &k.keys;
            say(
                About::Keys,
                k.at,
                format!(
                    "Both melodies played for {:.0} s in distant keys, {a} and {b}",
                    k.melodies
                ),
                "Blend where one of them has only drums".into(),
            );
        }
    }
    if let Some(t) = facts.tempo.as_ref().filter(|t| t.fits) {
        let [old, new] = t.stretch;
        let (which, by, bpm) = if new.abs() >= old.abs() {
            ("new", new, t.bpm[1])
        } else {
            ("old", old, t.bpm[0])
        };
        if by.abs() > STRETCH {
            let faster = if by > 0.0 { "faster" } else { "slower" };
            say(
                About::Tempo,
                start,
                format!(
                    "The {which} track played {:.0}% {faster} than its own tempo",
                    by.abs() * 100.0
                ),
                format!("Try one that is nearer to {bpm:.0} BPM"),
            );
        }
    }
    notes.truncate(MOST);
    notes.sort_by(|a, b| a.at.total_cmp(&b.at));
    notes
}

fn beats(b: &Beats, bpm: Option<[f64; 2]>) -> (String, String) {
    let ms = |s: f64| format!("{:.0}", s.abs() * 1000.0);
    let slid = (b.last - b.first).abs() >= FLAM;
    if slid && b.last.abs() < FLAM {
        return (
            format!(
                "The beats were {} ms apart until you lined them up",
                ms(b.apart_by)
            ),
            "Line them up in the headphones before the fader goes up".into(),
        );
    }
    if slid {
        let tempos = bpm.map(|[x, y]| (format!("{x:.1}"), format!("{y:.1}")));
        let tempos = match tempos {
            Some((x, y)) if x != y => format!(", at {x} and {y} BPM"),
            _ => String::new(),
        };
        return (
            format!(
                "The beats slid from {} to {} ms apart{tempos}",
                ms(b.first),
                ms(b.last)
            ),
            "Match the tempos, or press Sync, before the fader goes up".into(),
        );
    }
    let (side, way) = if b.apart_by > 0.0 {
        ("ahead of", "back")
    } else {
        ("behind", "forward")
    };
    (
        format!(
            "The new track ran {} ms {side} the old one for {:.0} s",
            ms(b.apart_by),
            b.apart
        ),
        format!("Nudge its wheel {way} until the kicks hit together"),
    )
}

fn phrase(s: &Start) -> (String, String) {
    let n = s.bars.unsigned_abs();
    let bars = if n == 1 {
        "1 bar".into()
    } else {
        format!("{n} bars")
    };
    let late = s.bars > 0;
    if !s.on_phrase {
        let when = if late { "earlier" } else { "later" };
        return (
            format!("The phrases of the two tracks fell {bars} apart"),
            format!("Start the new track {bars} {when}"),
        );
    }
    if late {
        (
            format!("The new track started {bars} after a phrase began"),
            format!("Start it {bars} earlier, as the phrase begins"),
        )
    } else {
        (
            format!("The new track started {bars} before a phrase began"),
            format!("Wait {bars} more before starting it"),
        )
    }
}

impl Facts {
    /// What a blend is checked for, and whether that could be done.
    pub fn checked(&self) -> [(&'static str, bool); 4] {
        [
            ("beats", self.beats.is_some()),
            ("basslines", self.bass.is_some()),
            ("start", self.start.is_some()),
            ("volume", self.volume.is_some()),
        ]
    }
}
