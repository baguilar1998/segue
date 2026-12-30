//! Plays a mix through and works out where it can be joined.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use segue_player::{DeckView, MixerView, OnDeck, Replay, Tracks, STEP};

use crate::Take;

/// Engine steps between the points kept: about a tenth of a second.
const APART: u64 = 64;
/// Faders below this can't be heard.
const SILENT: f64 = 0.03;
/// A track that moves this much more or less than it should has jumped.
const JUMP: f64 = 0.01;
/// The most the tempo is eased, as a share of it, in each bar.
const EASE: f64 = 0.005;
/// Tempos closer than this are the same.
const SAME_TEMPO: f64 = 0.0005;
/// Bars over which knobs go back, and the fewest that will do.
const KNOB_BARS: [f64; 2] = [4.0, 1.0];

/// A mix at one moment.
pub(crate) struct Point {
    pub frame: u64,
    pub decks: [DeckView; 2],
    pub mixer: MixerView,
    /// What is on each deck, as a place in [`Trace::loads`].
    pub on: [Option<usize>; 2],
    /// Since the last point some deck jumped, looped, was held or fell silent.
    broken: [bool; 2],
    /// Decks heard at any time since the last point.
    heard: [bool; 2],
}

pub(crate) struct Trace {
    pub points: Vec<Point>,
    pub loads: Vec<OnDeck>,
}

/// Where two mixes are joined.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Plan {
    /// The deck the shared track is on in each mix, 0 or 1.
    pub deck: [usize; 2],
    /// The frame at which the first mix's moves stop.
    pub leave: u64,
    /// The point in the second mix from which its moves follow.
    pub enter: usize,
}

/// Whether a deck can be heard.
pub(crate) fn heard(deck: usize, view: &DeckView, mixer: &MixerView) -> bool {
    let away = if deck == 0 {
        mixer.crossfader
    } else {
        1.0 - mixer.crossfader
    };
    view.playing && view.volume > SILENT && away < 1.0 - SILENT
}

pub(crate) fn trace(take: Take, tracks: &Tracks, stop: &AtomicBool) -> Result<Trace, String> {
    let mut replay = Replay::new(take.mix.clone(), tracks)?;
    let monitor = replay.player().exact_monitor();
    let step = STEP as u64;
    let rate = f64::from(take.mix.header.sample_rate);
    let loads: Vec<_> = replay.loads().collect();

    let mut at = take.start.next_multiple_of(step);
    while replay.position() < at {
        if stop.load(Ordering::Relaxed) {
            return Err("Stopped".into());
        }
        let next = at.min(replay.position() + step * 1000);
        replay.skip_to(next).map_err(|e| e.to_string())?;
    }

    let mut points = Vec::new();
    let mut last: Option<[DeckView; 2]> = None;
    let (mut broken, mut audible) = ([true; 2], [false; 2]);
    while at <= take.end {
        let decks = [monitor.deck(1), monitor.deck(2)];
        let mixer = monitor.mixer();
        for d in 0..2 {
            let now = &decks[d];
            let moved = last
                .as_ref()
                .map_or(f64::MAX, |l| now.seconds - l[d].seconds);
            let due = now.speed * step as f64 / rate;
            let steady = (0.4..1.6).contains(&now.speed) && (moved - due).abs() < JUMP;
            let hears = heard(d, now, &mixer);
            audible[d] |= hears;
            broken[d] |= !hears || !steady || now.looping.is_some() || now.touched;
        }
        last = Some(decks);
        if (at / step).is_multiple_of(APART) {
            if stop.load(Ordering::Relaxed) {
                return Err("Stopped".into());
            }
            // Loads made before this frame.
            let on = [1, 2].map(|deck| loads.iter().rposition(|l| l.0 < at && l.1 == deck));
            points.push(Point {
                frame: at,
                decks: last.clone().unwrap_or_default(),
                mixer,
                on,
                broken: std::mem::take(&mut broken),
                heard: std::mem::take(&mut audible),
            });
        }
        at += step;
        replay.skip_to(at).map_err(|e| e.to_string())?;
    }
    Ok(Trace {
        points,
        loads: loads.into_iter().map(|l| l.2).collect(),
    })
}

/// A track playing alone without a break, as places in [`Trace::points`].
#[derive(Clone, Copy, Debug, PartialEq)]
struct Alone {
    deck: usize,
    load: usize,
    from: usize,
    to: usize,
}

impl Trace {
    /// The one deck heard at a point, if there is just one.
    fn only(&self, i: usize) -> Option<(usize, usize)> {
        let p = &self.points[i];
        let deck = match p.heard {
            [true, false] => 0,
            [false, true] => 1,
            _ => return None,
        };
        Some((deck, p.on[deck]?))
    }

    fn silent(&self, i: usize) -> bool {
        self.points[i].heard == [false, false]
    }

    fn audio(&self, load: usize) -> &str {
        &self.loads[load].audio
    }

    fn title(&self, load: usize) -> &str {
        &self.loads[load].track.title
    }

    fn seconds(&self, a: &Alone, i: usize) -> f64 {
        self.points[i].decks[a.deck].seconds
    }

    /// How far a track goes on alone from a point on its own.
    fn unbroken(&self, from: usize, deck: usize) -> usize {
        let rest = &self.points[from + 1..];
        let more = rest
            .iter()
            .take_while(|p| !p.broken[deck] && !p.heard[1 - deck]);
        from + more.count()
    }

    /// The first stretch of the last track alone, once the one before is gone.
    fn ending(&self) -> Result<Alone, String> {
        let last = (0..self.points.len()).rev().find(|i| !self.silent(*i));
        let last = last.ok_or("The first mix has no sound in it")?;
        let (deck, load) = self.only(last).ok_or(
            "The first mix stops with both tracks still playing. End it with one on its own",
        )?;
        let same = |i: &usize| self.silent(*i) || self.only(*i) == Some((deck, load));
        let clear = (0..=last).rev().take_while(same).last().unwrap_or(last);
        let from = (clear..=last).find(|i| self.usable(*i, deck));
        let from = from.ok_or("The first mix never lets its last track play on its own")?;
        let to = self.unbroken(from, deck);
        Ok(Alone {
            deck,
            load,
            from,
            to,
        })
    }

    /// The last stretch of the first track alone, before the next is heard.
    fn beginning(&self) -> Result<Alone, String> {
        let first = (0..self.points.len()).find(|i| !self.silent(*i));
        let first = first.ok_or("The second mix has no sound in it")?;
        let (deck, load) = self.only(first).ok_or(
            "The second mix starts with both tracks playing. Start it with one on its own",
        )?;
        let same = |i: &usize| self.silent(*i) || self.only(*i) == Some((deck, load));
        let until = (first..self.points.len()).take_while(same).last();
        let until = until.unwrap_or(first);
        let to = (first..=until).rev().find(|i| self.usable(*i, deck));
        let to = to.ok_or("The second mix never lets its first track play on its own")?;
        let broken = |i: &usize| self.points[*i].broken[deck] || !self.usable(*i, deck);
        // The first point after a break is fine: only the way to it was broken.
        let from = (first..=to).rev().find(broken).unwrap_or(first);
        let from = if self.usable(from, deck) {
            from
        } else {
            from + 1
        };
        Ok(Alone {
            deck,
            load,
            from,
            to,
        })
    }

    /// Whether a deck is simply playing at a point, and nothing else is.
    fn usable(&self, i: usize, deck: usize) -> bool {
        let p = &self.points[i];
        let simple = |d: &DeckView| d.looping.is_none() && !d.touched;
        heard(deck, &p.decks[deck], &p.mixer)
            && !p.heard[1 - deck]
            && p.decks.iter().all(simple)
            && (0.4..1.6).contains(&p.decks[deck].speed)
    }
}

/// What a knob does to the sound of the shared track.
fn knobs(deck: usize, p: &Point) -> [f64; 7] {
    let d = &p.decks[deck];
    let away = if deck == 0 {
        p.mixer.crossfader
    } else {
        1.0 - p.mixer.crossfader
    };
    [d.trim, d.high, d.mid, d.low, d.filter, d.volume, away]
}

/// Finds the earliest place in the second mix that the first can reach.
pub(crate) fn plan(a: &Trace, b: &Trace) -> Result<Plan, String> {
    let (out, coming) = (a.ending()?, b.beginning()?);
    if a.audio(out.load) != b.audio(coming.load) {
        return Err(format!(
            "The first mix ends with {}, but the second starts with {}. They need to share that track",
            a.title(out.load),
            b.title(coming.load)
        ));
    }
    let track: &Arc<_> = &b.loads[coming.load].track;
    let bar = if track.bpm > 0.0 {
        240.0 / track.bpm
    } else {
        2.0
    };
    // Bars it takes to get from one point's tempo and knobs to another's.
    let tempo_bars = |p: usize, q: usize| {
        let (from, to) = (
            a.points[p].decks[out.deck].tempo,
            b.points[q].decks[coming.deck].tempo,
        );
        let change = (to / from - 1.0).abs();
        if change <= SAME_TEMPO {
            0.0
        } else {
            (change / EASE).max(1.0)
        }
    };
    for gentle in KNOB_BARS {
        for q in coming.from..=coming.to {
            if !b.usable(q, coming.deck) {
                continue;
            }
            let target = b.seconds(&coming, q);
            for p in (out.from..=out.to).rev() {
                let room = target - a.seconds(&out, p);
                if room < 0.0 {
                    continue;
                }
                let (k, l) = (
                    knobs(out.deck, &a.points[p]),
                    knobs(coming.deck, &b.points[q]),
                );
                let turned = k.iter().zip(&l).any(|(x, y)| (x - y).abs() > 0.01);
                let need = tempo_bars(p, q).max(if turned { gentle } else { 0.0 });
                // The next track also has to be put on the other deck.
                if room >= (need * bar).max(1.0) {
                    return Ok(Plan {
                        deck: [out.deck, coming.deck],
                        leave: a.points[p].frame,
                        enter: q,
                    });
                }
            }
        }
    }

    let (clear, next) = (a.seconds(&out, out.from), b.seconds(&coming, coming.to));
    let time = |s: f64| format!("{}:{:02}", s as u64 / 60, s as u64 % 60);
    let title = &track.title;
    if next <= clear {
        return Err(format!(
            "The first mix is still blending at {} of {title}, but the second moves on at {}. Start that blend later",
            time(clear),
            time(next)
        ));
    }
    Err(format!(
        "{title} is alone for only {:.0} bars between these mixes, and its tempo needs {:.0} to change",
        ((next - clear) / bar).floor(),
        tempo_bars(out.from, coming.to).max(1.0).ceil()
    ))
}
