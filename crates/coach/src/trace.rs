//! Plays a mix through and finds where both decks are heard.

use std::f64::consts::{FRAC_PI_2, SQRT_2};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use opendj_engine::loudness::LiveLoudness;
use opendj_engine::Track;
use segue_library::Section;
use segue_mixlog::Mix;
use segue_player::{DeckView, MixerView, Moment, OnDeck, Tracks, Walk, STEP};

/// Engine steps between the points kept: about a tenth of a second.
const APART: u64 = 64;
/// A deck that moves this many seconds more or less than it should has jumped.
const JUMP: f64 = 0.03;
/// Decks heard together for less than this are a cut, not a blend. A deck
/// that is gone for less than this hasn't left. In seconds.
const SHORT: f64 = 2.0;

/// A mix at one moment.
pub(crate) struct Point {
    /// In seconds from the start of the mix.
    pub at: f64,
    pub decks: [DeckView; 2],
    pub mixer: MixerView,
    /// How loud the faders let each deck be, from 0 to 1.
    pub gain: [f64; 2],
    /// What is on each deck, as a place in [`Trace::songs`].
    pub on: [Option<usize>; 2],
    /// The last time each deck started or jumped, if that was in the mix.
    pub since: [Option<Started>; 2],
    /// The power of what is heard, as loudness meters count it.
    pub power: f64,
}

/// A deck starting to play from somewhere.
#[derive(Clone, Copy)]
pub(crate) struct Started {
    /// In seconds from the start of the mix.
    pub at: f64,
    /// Where both decks were in their tracks.
    pub places: [f64; 2],
}

/// A track the mix loads.
pub(crate) struct Song {
    pub track: Arc<Track>,
    pub sections: Vec<Section>,
}

pub(crate) struct Trace {
    /// The fingerprint of each of the songs.
    pub sounds: Vec<String>,
    pub points: Vec<Point>,
    pub songs: Vec<Song>,
}

/// Both decks heard, from one place in [`Trace::points`] to another.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Part {
    pub from: usize,
    pub to: usize,
    /// The deck whose track came in, 0 or 1.
    pub new: usize,
    pub on: [usize; 2],
}

pub(crate) fn trace(
    mix: &Mix,
    start: u64,
    end: u64,
    tracks: &Tracks,
    sections: impl Fn(&OnDeck) -> Result<Vec<Section>, String>,
    stop: &AtomicBool,
) -> Result<Trace, String> {
    let mut walk = Walk::new(mix, tracks, start, end)?;
    let sounds = walk.loads().iter().map(|l| l.2.audio.clone()).collect();
    let rate = f64::from(mix.header.sample_rate);
    let mut meter = LiveLoudness::new(rate);
    let mut points = Vec::new();
    let mut last: Option<[DeckView; 2]> = None;
    let mut since = [None; 2];
    while let Some(Moment {
        frame,
        decks,
        mixer,
        sound,
    }) = walk.next(stop)?
    {
        let at = frame.saturating_sub(start) as f64 / rate;
        for s in sound.as_chunks::<2>().0 {
            meter.push(*s);
        }
        if let Some(last) = &last {
            for (d, (now, was)) in decks.iter().zip(last).enumerate() {
                let due = was.seconds + now.speed * STEP as f64 / rate;
                let jumped = (now.seconds - due).abs() > JUMP;
                // Going round a loop is no new start.
                if now.playing && (!was.playing || jumped && now.looping.is_none()) {
                    since[d] = Some(Started {
                        at,
                        places: [decks[0].seconds, decks[1].seconds],
                    });
                }
            }
        }
        if (frame / STEP as u64).is_multiple_of(APART) {
            let gain = |d: usize| {
                if mixer.hears(d, &decks[d]) {
                    decks[d].volume * crossfade(mixer.away(d))
                } else {
                    0.0
                }
            };
            points.push(Point {
                at,
                gain: [gain(0), gain(1)],
                on: [walk.on(1), walk.on(2)],
                since,
                power: meter.momentary().map_or(0.0, |l| 10f64.powf(l / 10.0)),
                decks: decks.clone(),
                mixer,
            });
        }
        last = Some(decks);
    }
    let song = |(_, _, on): &(u64, u8, OnDeck)| {
        Ok(Song {
            sections: sections(on)?,
            track: on.track.clone(),
        })
    };
    Ok(Trace {
        sounds,
        points,
        songs: walk
            .loads()
            .iter()
            .map(song)
            .collect::<Result<_, String>>()?,
    })
}

/// What openDJ's crossfader leaves of a deck.
fn crossfade(away: f64) -> f64 {
    ((away * FRAC_PI_2).cos() * SQRT_2).min(1.0)
}

impl Trace {
    fn both(&self, i: usize) -> bool {
        self.points[i].gain.iter().all(|g| *g > 0.0)
    }

    pub fn blends(&self) -> Vec<Part> {
        let mut parts: Vec<(usize, usize)> = Vec::new();
        for i in (0..self.points.len()).filter(|i| self.both(*i)) {
            match parts.last_mut() {
                Some((_, to))
                    if self.points[*to].on == self.points[i].on
                        && self.points[i].at - self.points[*to].at < SHORT =>
                {
                    *to = i;
                }
                _ => parts.push((i, i)),
            }
        }
        parts.retain(|(from, to)| self.points[*to].at - self.points[*from].at >= SHORT);
        parts
            .into_iter()
            .filter_map(|(from, to)| {
                let on = self.points[from].on;
                Some(Part {
                    from,
                    to,
                    new: self.came_in(from, to),
                    on: [on[0]?, on[1]?],
                })
            })
            .collect()
    }

    /// The deck that wasn't heard before a blend, or else the one that was
    /// left at the end of it.
    fn came_in(&self, from: usize, to: usize) -> usize {
        let only = |p: &Point| match p.gain.map(|g| g > 0.0) {
            [true, false] => Some(0),
            [false, true] => Some(1),
            _ => None,
        };
        if let Some(old) = self.points[..from].last().and_then(only) {
            return 1 - old;
        }
        if let Some(left) = self.points.get(to + 1).and_then(only) {
            return left;
        }
        // The one with more of its track to go.
        let share = |d: usize| {
            let p = &self.points[from];
            let length = p.on[d].map_or(0.0, |n| self.songs[n].track.duration);
            p.decks[d].seconds / length.max(0.001)
        };
        usize::from(share(1) < share(0))
    }
}
