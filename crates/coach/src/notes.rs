//! Puts the facts of a blend into words.
//!
//! The titles are left out, as there can be little room for them: "the new
//! track" is the one that came in.

use crate::measure::{Beats, Effect, Facts, Start, FLAM};

/// Facts that lasted for less than this aren't worth a note, in seconds.
pub(crate) const BRIEF: f64 = 2.0;
/// The same for two melodies, which often get along.
pub(crate) const MELODIES: f64 = 8.0;
/// Drops and rises smaller than these are hard to notice, in dB.
pub(crate) const DROP: f64 = 4.0;
pub(crate) const STEP: f64 = 3.0;
/// Tracks sound changed when they are this much faster or slower.
pub(crate) const STRETCH: f64 = 0.06;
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
    Effects,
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
    pub help: Help,
}

/// What stands behind a note, for a DJ who wants to know more. Written by
/// hand, and the same for every note of its kind. Each part has to fit on one
/// line of the screen.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Help {
    /// Why it matters: what a listener hears.
    pub why: &'static str,
    /// How to do what the hint says.
    pub how: &'static str,
}

const TOO_FAR: Help = Help {
    why: "The kicks drift in and out of time, which sounds like a mistake.",
    how: "Start the new track as a phrase begins and flick the crossfader over.",
};
const LINED_UP_LATE: Help = Help {
    why: "Until then, listeners heard the kicks clatter.",
    how: "Press its headphone button and nudge the wheel until you hear one kick.",
};
const SLID: Help = Help {
    why: "The kicks keep pulling apart, so the blend never settles.",
    how: "Move the tempo slider until both decks show the same BPM.",
};
const OFFSET: Help = Help {
    why: "Kicks that miss each other sound like a double hit and lose their punch.",
    how: "Turn the side of the wheel a little until two kicks become one.",
};
const BASSLINES: Help = Help {
    why: "Two basslines at once sound muddy and can drown the kick.",
    how: "Start with the new track's low knob down. Swap both as a phrase begins.",
};
const PHRASES_APART: Help = Help {
    why: "Drops and breaks land at different times, so the tracks compete.",
    how: "Set a hot cue on its first beat, and press it as a phrase begins.",
};
const LATE: Help = Help {
    why: "Its changes come after the old track has already moved on.",
    how: "Set a hot cue where it starts, and press it as the phrase begins.",
};
const EARLY: Help = Help {
    why: "Its changes come before the old track is ready for them.",
    how: "Watch for the next section line on the old track's waveform.",
};
const DIP: Help = Help {
    why: "The energy sags just when the new track should lift it.",
    how: "Raise the new fader first. Lower the old one once both are up.",
};
const LOUDER: Help = Help {
    why: "A sudden jump in loudness gives the blend away.",
    how: "Before you record, put both faders up and compare the meters.",
};
const QUIETER: Help = Help {
    why: "The mix loses energy just as the new track takes over.",
    how: LOUDER.how,
};
const DISTANT_KEYS: Help = Help {
    why: "Notes from distant keys rub against each other and can sound sour.",
    how: "Look at the waveform labels for a part without melody.",
};
const STRETCHED: Help = Help {
    why: "That far from its own speed, a track can start to sound odd.",
    how: "The track list shows the BPM of each one.",
};

/// What a listener hears of each beat effect that stays on.
const EFFECTS: [(&str, &str); 9] = [
    (
        "echo",
        "The repeats pile up over each new kick, so the track sounds blurred.",
    ),
    (
        "reverb",
        "Kicks and vocals blur together, so the track sounds far away.",
    ),
    (
        "trans",
        "The sound keeps cutting in and out, so the track never flows.",
    ),
    (
        "ping_pong",
        "The repeats pile up on both sides, so the track sounds blurred.",
    ),
    (
        "flanger",
        "The sweep never stops, so listeners don't hear the track as it is.",
    ),
    (
        "phaser",
        "The sweep never stops, so listeners don't hear the track as it is.",
    ),
    (
        "roll",
        "The same moment repeats, so the track never moves on.",
    ),
    (
        "brake",
        "The brake stops the sound, so listeners hear silence.",
    ),
    (
        "noise",
        "The hiss stays on top of the track and covers its detail.",
    ),
];
const SWITCH_OFF: &str = "On the DDJ-FLX4, press Beat FX ON/OFF. Its light goes out.";
const NO_LOWS: Help = Help {
    why: "The filter takes the bass away, so the new track sounds thin.",
    how: "On the DDJ-FLX4 it is the CFX knob. The middle is off.",
};
const NO_HIGHS: Help = Help {
    why: "The filter takes the highs away, so the new track sounds dull.",
    how: NO_LOWS.how,
};

pub(crate) fn notes(facts: &Facts, start: f64, end: f64) -> Vec<Note> {
    let mut notes = Vec::new();
    let mut say = |about, at, what: String, hint: String, help| {
        notes.push(Note {
            about,
            at,
            what,
            hint,
            help,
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
            TOO_FAR,
        );
    }
    if let Some(b) = facts.beats.as_ref().filter(|b| b.apart >= BRIEF) {
        let (what, hint, help) = beats(b, facts.tempo.as_ref().map(|t| t.bpm));
        say(About::Beats, b.apart_at, what, hint, help);
    }
    if let Some(b) = facts.bass.as_ref().filter(|b| b.longest >= BRIEF) {
        say(
            About::Bass,
            b.at,
            format!("Both basslines played together for {:.0} s", b.longest),
            "Keep one low knob down until you swap them".into(),
            BASSLINES,
        );
    }
    if let Some(s) = facts.start.as_ref().filter(|s| s.bars != 0) {
        let (what, hint, help) = phrase(s);
        say(About::Start, s.at, what, hint, help);
    }
    if let Some(v) = &facts.volume {
        let drop = v.dip();
        if drop >= DROP {
            say(
                About::Volume,
                v.lowest_at,
                format!("The volume dropped by {drop:.0} dB during the blend"),
                "Bring the new track up before the old one goes down".into(),
                DIP,
            );
        }
        if let Some(up) = v.step() {
            if up.abs() >= STEP {
                let (louder, turn, help) = if up > 0.0 {
                    ("louder", "down", LOUDER)
                } else {
                    ("quieter", "up", QUIETER)
                };
                say(
                    About::Volume,
                    end,
                    format!(
                        "The new track was {:.0} dB {louder} than the old one",
                        up.abs()
                    ),
                    format!("Turn its trim {turn} until their meters match"),
                    help,
                );
            }
        }
    }
    for e in facts.effects.iter().flatten().filter(|e| e.left_on()) {
        let (what, hint, help) = left_on(e);
        say(About::Effects, end, what, hint, help);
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
                DISTANT_KEYS,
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
                STRETCHED,
            );
        }
    }
    notes.truncate(MOST);
    notes.sort_by(|a, b| a.at.total_cmp(&b.at));
    notes
}

fn beats(b: &Beats, bpm: Option<[f64; 2]>) -> (String, String, Help) {
    let ms = |s: f64| format!("{:.0}", s.abs() * 1000.0);
    let slid = (b.last - b.first).abs() >= FLAM;
    if slid && b.last.abs() < FLAM {
        return (
            format!(
                "The beats were {} ms apart until you lined them up",
                ms(b.apart_by)
            ),
            "Line them up in the headphones before the fader goes up".into(),
            LINED_UP_LATE,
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
            SLID,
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
        OFFSET,
    )
}

fn phrase(s: &Start) -> (String, String, Help) {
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
            PHRASES_APART,
        );
    }
    if late {
        (
            format!("The new track started {bars} after a phrase began"),
            format!("Start it {bars} earlier, as the phrase begins"),
            LATE,
        )
    } else {
        (
            format!("The new track started {bars} before a phrase began"),
            format!("Wait {bars} more before starting it"),
            EARLY,
        )
    }
}

fn left_on(e: &Effect) -> (String, String, Help) {
    let bars = e.after;
    if e.name == "filter" {
        return (
            format!("The new track stayed filtered for {bars:.0} bars after the blend"),
            "Turn the filter back to the middle as the old track goes out".into(),
            if e.knob > 0.5 { NO_LOWS } else { NO_HIGHS },
        );
    }
    let why = EFFECTS.iter().find(|w| w.0 == e.name).map_or("", |w| w.1);
    (
        format!(
            "{} stayed on the new track for {bars:.0} bars after the blend",
            e.title()
        ),
        "Switch it off as the old track goes out".into(),
        Help {
            why,
            how: SWITCH_OFF,
        },
    )
}

impl Effect {
    /// Its name as the screen has it, such as "Ping pong".
    pub(crate) fn title(&self) -> String {
        let (first, rest) = self.name.split_at(self.name.len().min(1));
        first.to_uppercase() + &rest.replace('_', " ")
    }
}

impl Facts {
    /// What a blend is checked for, and whether that could be done.
    pub fn checked(&self) -> [(&'static str, bool); 5] {
        [
            ("beats", self.beats.is_some()),
            ("basslines", self.bass.is_some()),
            ("start", self.start.is_some()),
            ("volume", self.volume.is_some()),
            ("effects", self.effects.is_some()),
        ]
    }
}
