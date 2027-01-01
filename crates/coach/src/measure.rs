//! Works out the facts of a blend.

use std::collections::BTreeSet;
use std::f64::consts::SQRT_2;

use opendj_engine::key::Key;
use opendj_engine::Track;
use segue_library::Section;

use crate::hits::{apart, median};
use crate::trace::{Part, Point, Song, Trace};

/// A deck quieter than this next to full can't clash with another.
const FAINT: f64 = 0.25;
/// Beats are compared once both decks are at least this loud.
const FADED: f64 = 0.1;
/// Beats further apart than this are heard as two. In seconds.
pub(crate) const FLAM: f64 = 0.020;
/// If the sound puts beats this much elsewhere than the analysis does, one of
/// them is wrong. In seconds.
pub(crate) const DOUBT: f64 = 0.010;
/// Tempos further apart than this share don't belong together.
pub(crate) const REACH: f64 = 0.10;
/// A low knob above this lets the bass through, and a filter past this takes
/// it away.
const LOW_OPEN: f64 = 0.25;
const FILTERED: f64 = 0.65;
/// Knobs this near their middle leave the sound as it is.
const CENTRE: f64 = 0.1;
/// Beats in a phrase. Longer ones are made of these.
const PHRASE: f64 = 32.0;
/// Fewer beats than this off a phrase is still on it.
pub(crate) const SLACK: f64 = 2.0;
/// A track that ran for longer than this before it was heard, in seconds, was
/// being matched in the headphones.
const UNHEARD: f64 = 8.0;
/// How long the level before and after a blend is taken over, in seconds.
const AROUND: f64 = 8.0;
/// Shorter dips than this are gaps between hits. In seconds.
const DIP: f64 = 1.5;
/// With the depth knob no further up than this, most beat effects are 17 dB
/// or more below the music.
const SHALLOW: f64 = 0.1;
/// These don't follow the depth knob: they are as strong at 0.
const ALWAYS_DEEP: [&str; 2] = ["roll", "brake"];
/// Turning a knob by this much takes a hand. Less can be the knob's own noise.
const TOUCHED: f64 = 0.02;
/// An effect that nobody touched for more bars than this, with the old track
/// gone, was left on. DJs hold an effect until the next phrase and let go
/// there, at most 8 bars on. This is that, and as much again as anything may
/// be off a phrase. By then the change it was held for has come and gone.
pub(crate) const LEFT: f64 = (PHRASE + SLACK) / 4.0;

/// What was measured in a blend. `None` is what couldn't be.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Facts {
    pub beats: Option<Beats>,
    pub bass: Option<Bass>,
    pub start: Option<Start>,
    pub volume: Option<Volume>,
    pub tempo: Option<Tempo>,
    pub keys: Option<Keys>,
    /// Every effect that could be heard, the old track's first. Not known if
    /// none was surely left on, but one was still on the new track with too
    /// little left to tell.
    pub effects: Option<Vec<Effect>>,
}

/// How far apart the beats were. Above 0 the new track was early. All in
/// seconds.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Beats {
    /// The usual distance.
    pub usual: f64,
    /// The mean distance, whichever track was early.
    pub average: f64,
    /// At the start and the end of the blend.
    pub first: f64,
    pub last: f64,
    /// How long they were far enough apart to hear, and when that began.
    pub apart: f64,
    pub apart_at: f64,
    /// The usual distance while they were.
    pub apart_by: f64,
}

/// Both basslines playing at once, in seconds.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Bass {
    /// All of it.
    pub together: f64,
    /// The longest go, and when it began.
    pub longest: f64,
    pub at: f64,
}

/// How the new track's phrases fell on the other's.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Start {
    /// When it started, or came in if it had been running unheard.
    pub at: f64,
    /// Whole bars from the nearest place where it would have fitted. Above 0
    /// it was late.
    pub bars: i32,
    /// The same in beats, not rounded.
    pub beats: f64,
    /// It started from a phrase of its own, while it could be heard.
    pub on_phrase: bool,
}

/// How loud the mix was, in LUFS.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Volume {
    /// With one track, before and after.
    pub before: Option<f64>,
    pub after: Option<f64>,
    pub lowest: f64,
    pub lowest_at: f64,
    /// How far the faders alone brought it down at that moment, in dB.
    pub faders: f64,
    /// The same things play before and after with the knobs in the middle, so
    /// that their levels can be compared.
    pub alike: bool,
}

impl Volume {
    /// How far the faders let the volume drop during the blend, in dB.
    pub fn dip(&self) -> f64 {
        let levels = self.before.iter().chain(&self.after).copied();
        let drop = levels.fold(f64::INFINITY, f64::min) - self.lowest;
        // The music may have got quieter too. That isn't the DJ's doing.
        drop.min(self.faders).max(0.0)
    }

    /// How much louder the new track was than the old one, in dB.
    pub fn step(&self) -> Option<f64> {
        let step = self.after? - self.before?;
        self.alike.then_some(step)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tempo {
    /// As played, the new track last.
    pub bpm: [f64; 2],
    /// How far each track was from its own tempo, as a share of it.
    pub stretch: [f64; 2],
    /// Beats can line up, if need be at half or double time.
    pub fits: bool,
}

impl Tempo {
    /// How far apart the tempos were, as a share, at half or double time if
    /// that is nearer.
    pub fn gap(&self) -> f64 {
        let [a, b] = times(self.bpm);
        (self.bpm[0] * a / (self.bpm[1] * b) - 1.0).abs()
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Keys {
    /// As heard, such as "8A", the new track last.
    pub keys: [String; 2],
    /// Neighbours on the Camelot wheel, or nearer.
    pub fit: bool,
    /// How long both melodies played, in seconds, and since when.
    pub melodies: f64,
    pub at: f64,
}

/// A beat effect or the filter, while it could be heard on one of the tracks.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Effect {
    /// As the log names it, such as "echo", or "filter".
    pub name: &'static str,
    /// It was on the track that came in, not the one that was left.
    pub on_new: bool,
    /// How long it was heard during the blend, in seconds.
    pub during: f64,
    /// How long it stayed on once only the new track was left, in bars.
    pub after: f64,
    /// The longest of that without a hand on it, in bars.
    pub alone: f64,
    /// Where its knob was in the end, from 0 to 1: the filter, or the depth.
    pub knob: f64,
}

impl Effect {
    /// It was more likely forgotten than meant.
    pub fn left_on(&self) -> bool {
        self.alone > LEFT
    }
}

/// A blend with its old track first and its new one second.
struct Pair<'a> {
    points: &'a [Point],
    decks: [usize; 2],
    songs: [&'a Song; 2],
}

pub(crate) fn measure(trace: &Trace, part: &Part) -> Facts {
    let decks = [1 - part.new, part.new];
    let pair = Pair {
        points: &trace.points[part.from..=part.to],
        decks,
        songs: decks.map(|d| &trace.songs[part.on[d]]),
    };
    let tempo = pair.tempo();
    let times = tempo.as_ref().filter(|t| t.fits).map(|t| times(t.bpm));
    Facts {
        beats: times.and_then(|t| pair.beats(t)),
        bass: pair.bass(),
        start: times.and_then(|t| pair.start(t)),
        volume: volume(trace, part, &pair),
        keys: pair.keys(),
        effects: effects(trace, part, &pair, tempo.as_ref().map(|t| t.bpm[1])),
        tempo,
    }
}

/// How many beats each track counts for one of the faster one's.
fn times(bpm: [f64; 2]) -> [f64; 2] {
    let ratio = bpm[1] / bpm[0];
    if ratio > SQRT_2 {
        [2.0, 1.0]
    } else if ratio < 1.0 / SQRT_2 {
        [1.0, 2.0]
    } else {
        [1.0, 1.0]
    }
}
impl Pair<'_> {
    fn track(&self, n: usize) -> &Track {
        &self.songs[n].track
    }

    fn beat(&self, n: usize, p: &Point) -> f64 {
        self.track(n).beat_at(p.decks[self.decks[n]].seconds)
    }

    fn section(&self, n: usize, p: &Point) -> Option<&Section> {
        let at = p.decks[self.decks[n]].seconds;
        let mut sections = self.songs[n].sections.iter();
        sections.find(|s| s.start <= at && at < s.end)
    }

    fn tempo(&self) -> Option<Tempo> {
        let usual = |f: &dyn Fn(usize, &Point) -> f64| {
            [0, 1].map(|n| median(self.points.iter().map(|p| f(n, p))))
        };
        let tempo = |n: usize, p: &Point| p.decks[self.decks[n]].tempo;
        let bpm = usual(&|n, p| {
            let deck = &p.decks[self.decks[n]];
            self.track(n).bpm_at(deck.seconds) * deck.tempo
        });
        if bpm.iter().any(|b| *b <= 0.0) {
            return None;
        }
        let mut tempo = Tempo {
            bpm,
            stretch: usual(&tempo).map(|t| t - 1.0),
            fits: false,
        };
        tempo.fits = tempo.gap() <= REACH;
        Some(tempo)
    }

    fn beats(&self, times: [f64; 2]) -> Option<Beats> {
        // Hands on a wheel, or a deck that isn't really playing, say nothing.
        let steady = |p: &&Point| {
            let deck = |d: usize| {
                let v = &p.decks[d];
                p.gain[d] > FADED && !v.touched && (0.4..1.6).contains(&v.speed)
            };
            deck(0) && deck(1)
        };
        let points: Vec<&Point> = self.points.iter().filter(steady).collect();
        if !self.on_the_beat(&points) {
            return None;
        }
        // (when, how early the new track is), without leaps of a whole beat.
        let mut off: Vec<(f64, f64)> = Vec::new();
        let mut last = 0.0;
        for p in &points {
            let beats = self.beat(1, p) * times[1] - self.beat(0, p) * times[0];
            let n = usize::from(times[1] < times[0]);
            let deck = &p.decks[self.decks[n]];
            let beat = 60.0 / (self.track(n).bpm_at(deck.seconds) * deck.tempo);
            let near = beats - (beats - last).round();
            last = near;
            off.push((p.at, near * beat));
        }
        let some = off.len().min(8);
        let mut found = Beats {
            usual: median(off.iter().map(|o| o.1)),
            average: mean(off.iter().map(|o| o.1.abs())),
            first: median(off[..some].iter().map(|o| o.1)),
            last: median(off[off.len() - some..].iter().map(|o| o.1)),
            ..Beats::default()
        };
        let apart = |o: &(f64, f64)| o.1.abs() >= FLAM;
        let spans = spans(off.iter().map(|o| (o.0, apart(o))), 0.0);
        found.apart = spans.iter().map(|(a, b)| b - a).sum();
        found.apart_at = longest(&spans).0;
        found.apart_by = median(off.iter().filter(|o| apart(o)).map(|o| o.1));
        Some(found)
    }

    /// Whether both tracks can be heard to hit on their beats here.
    fn on_the_beat(&self, points: &[&Point]) -> bool {
        let beats = [0, 1].map(|n| {
            let beats: BTreeSet<i64> = points
                .iter()
                .map(|p| self.beat(n, p).floor() as i64)
                .collect();
            beats.into_iter().map(|b| b as f64).collect::<Vec<_>>()
        });
        let apart = apart([self.track(0), self.track(1)], [&beats[0], &beats[1]]);
        apart.is_some_and(|a| a.abs() <= DOUBT)
    }

    /// Where something plays on both decks, loud enough to clash.
    fn together(&self, plays: impl Fn(usize, &Point, &Section) -> bool) -> Vec<(f64, f64)> {
        let on = |n: usize, p: &Point| {
            p.gain[self.decks[n]] > FAINT && self.section(n, p).is_some_and(|s| plays(n, p, s))
        };
        let both = self.points.iter().map(|p| (p.at, on(0, p) && on(1, p)));
        spans(both, 0.5)
    }

    fn known(&self) -> bool {
        self.songs.iter().all(|s| !s.sections.is_empty())
    }

    fn bass(&self) -> Option<Bass> {
        let spans = self.together(|n, p, s| {
            let deck = &p.decks[self.decks[n]];
            s.bass && deck.low > LOW_OPEN && deck.filter < FILTERED
        });
        let (at, longest) = longest(&spans);
        self.known().then(|| Bass {
            together: spans.iter().map(|(a, b)| b - a).sum(),
            longest,
            at,
        })
    }

    fn keys(&self) -> Option<Keys> {
        let p = &self.points[self.points.len() / 2];
        let [a, b] = [0, 1].map(|n| {
            let deck = &p.decks[self.decks[n]];
            let key = Key::parse(&self.track(n).key)?;
            Some(key.playing(0.0, deck.tempo, deck.key_lock))
        });
        let (a, b) = (a?, b?);
        let spans = self.together(|_, _, s| s.melody);
        let (at, longest) = longest(&spans);
        self.known().then(|| Keys {
            keys: [a.camelot(), b.camelot()],
            fit: a.mix_rank(b).is_some(),
            melodies: longest,
            at,
        })
    }

    fn start(&self, times: [f64; 2]) -> Option<Start> {
        let heard = &self.points[0];
        // One section is the whole track, and has no phrases to go by.
        if self.songs[0].sections.len() < 2 || heard.decks.iter().any(|d| d.looping.is_some()) {
            return None;
        }
        let [old, new] = self.decks;
        // If it ran unheard for longer, only how the phrases fall counts. A
        // jump on the other deck since then moved those.
        let started = heard.since[new]
            .filter(|s| heard.at - s.at < UNHEARD && heard.since[old].is_none_or(|o| o.at < s.at));
        let (at, places) = match started {
            Some(s) => (s.at, s.places),
            None => (heard.at, [heard.decks[0].seconds, heard.decks[1].seconds]),
        };
        let theirs = self.phase(0, places[old], times[0]);
        let own = self.phase(1, places[new], times[1]);
        let nearest = |own: &[f64]| {
            let pairs = theirs
                .iter()
                .flat_map(|a| own.iter().map(move |b| wrap(a - b)));
            pairs.min_by(|a, b| a.abs().total_cmp(&b.abs()))
        };
        let top = self.track(1).beat_at(places[new]).abs() < SLACK;
        let on_phrase =
            started.is_some() && (top || own.is_empty() || own.iter().any(|b| b.abs() < SLACK));
        let from_there = nearest(&[0.0])?;
        // Starting in the middle of its own phrase is fine where the other
        // track began one, or if later ones fall together.
        let off = if on_phrase || started.is_some() && from_there.abs() < SLACK {
            from_there
        } else {
            nearest(&own)?
        };
        Some(Start {
            at,
            bars: (off / 4.0).round() as i32,
            beats: off,
            on_phrase,
        })
    }

    /// Beats since a track's last section began, and until its next, below 0.
    /// Whole phrases are left out. The two differ where one is an odd length.
    fn phase(&self, n: usize, seconds: f64, times: f64) -> Vec<f64> {
        let track = self.track(n);
        let here = track.beat_at(seconds);
        let starts = self.songs[n].sections.iter().skip(1);
        let (past, coming): (Vec<f64>, Vec<f64>) = starts
            .map(|s| here - track.beat_at(s.start).round())
            .partition(|beats| *beats >= 0.0);
        let last = past.into_iter().min_by(f64::total_cmp);
        let next = coming.into_iter().max_by(f64::total_cmp);
        let both = last.into_iter().chain(next);
        both.map(|beats| wrap(beats * times)).collect()
    }
}

/// The nearest way to somewhere in a phrase, in beats.
fn wrap(beats: f64) -> f64 {
    beats - (beats / PHRASE).round() * PHRASE
}

/// Where something is so, from when to when, leaving out gaps this short.
fn spans(points: impl Iterator<Item = (f64, bool)>, gap: f64) -> Vec<(f64, f64)> {
    let mut found: Vec<(f64, f64)> = Vec::new();
    let mut before = false;
    for (at, so) in points {
        if so {
            match found.last_mut() {
                Some(last) if before || at - last.1 <= gap => last.1 = at,
                _ => found.push((at, at)),
            }
        }
        before = so;
    }
    found
}

/// When the longest began, and how long it lasted.
fn longest(spans: &[(f64, f64)]) -> (f64, f64) {
    let length = |s: &(f64, f64)| s.1 - s.0;
    let most = spans.iter().max_by(|a, b| length(a).total_cmp(&length(b)));
    most.map_or((0.0, 0.0), |s| (s.0, length(s)))
}

fn volume(trace: &Trace, part: &Part, pair: &Pair) -> Option<Volume> {
    let (from, to) = (trace.points[part.from].at, trace.points[part.to].at);
    let [old, new] = pair.decks;
    // One deck alone, near the blend.
    let alone = |deck: usize, since: f64, until: f64| {
        let alone = |p: &&Point| {
            (since..until).contains(&p.at)
                && p.gain[deck] > 0.0
                && p.gain[1 - deck] == 0.0
                && p.on[deck] == Some(part.on[deck])
        };
        let points: Vec<&Point> = trace.points.iter().filter(alone).collect();
        (points.len() > 20).then_some(points)
    };
    // What is measured now was heard up to 0.4 seconds ago.
    let before = alone(old, from - AROUND, from);
    let after = alone(new, to + 0.5, to + AROUND);
    let level = |points: &[&Point]| db(mean(points.iter().map(|p| p.power)));
    let faders = |p: &Point| p.gain.iter().map(|g| g * g).sum::<f64>();
    let hands = |points: &[&Point]| db(mean(points.iter().map(|p| faders(p))));
    let around = [before.as_deref(), after.as_deref()];
    let quieter = |of: &dyn Fn(&[&Point]) -> f64| {
        let levels = around.iter().flatten().map(|p| of(p));
        levels.min_by(f64::total_cmp)
    };

    let mut lowest = (f64::INFINITY, from, 0.0);
    for (i, p) in pair.points.iter().enumerate() {
        let rest = pair.points[i..].iter();
        let window: Vec<&Point> = rest.take_while(|q| q.at < p.at + DIP).collect();
        if to - p.at < DIP {
            break;
        }
        let level = level(&window);
        if level < lowest.0 {
            lowest = (level, p.at, hands(&window));
        }
    }
    let usual = quieter(&hands)?;
    if !lowest.0.is_finite() {
        return None;
    }
    // What plays for most of the time.
    let plays = |points: &[&Point], n: usize| {
        let has = |f: fn(&Section) -> bool| {
            let yes = points.iter().filter(|p| pair.section(n, p).is_some_and(f));
            yes.count() * 2 > points.len()
        };
        [has(|s| s.drums), has(|s| s.bass), has(|s| s.melody)]
    };
    // A knob that takes something out of a track changes its level too.
    let whole = |points: &[&Point], n: usize| {
        points.iter().all(|p| {
            let d = &p.decks[pair.decks[n]];
            let knobs = [d.high, d.mid, d.low, d.filter];
            knobs.iter().all(|k| (k - 0.5).abs() < CENTRE)
                && beat_effect(p, pair.decks[n]).is_none()
        })
    };
    let alike = match (&before, &after) {
        (Some(b), Some(a)) => {
            pair.known() && plays(b, 0) == plays(a, 1) && whole(b, 0) && whole(a, 1)
        }
        _ => false,
    };
    Some(Volume {
        before: before.as_deref().map(level),
        after: after.as_deref().map(level),
        lowest: lowest.0,
        lowest_at: lowest.1,
        faders: usual - lowest.2,
        alike,
    })
}

/// The beat effect that changes how a deck sounds, and where its knobs are:
/// the depth, and the beats as a power of 2.
fn beat_effect(p: &Point, deck: usize) -> Option<(&'static str, [f64; 2])> {
    let m = &p.mixer;
    let here = m.fx_deck == 0 || usize::from(m.fx_deck) == deck + 1;
    let deep = m.fx_depth > SHALLOW || ALWAYS_DEEP.contains(&m.fx_type);
    let heard = m.fx_on && !m.fx_type.is_empty() && here && deep && p.gain[deck] > 0.0;
    heard.then(|| (m.fx_type, [m.fx_depth, m.fx_beats.log2()]))
}

/// The same for the filter, which only has the one knob.
fn filter(p: &Point, deck: usize) -> Option<(&'static str, [f64; 2])> {
    let knob = p.decks[deck].filter;
    let heard = (knob - 0.5).abs() > CENTRE && p.gain[deck] > 0.0;
    heard.then_some(("filter", [knob, 0.0]))
}

fn effects(trace: &Trace, part: &Part, pair: &Pair, bpm: Option<f64>) -> Option<Vec<Effect>> {
    let end = &trace.points[part.to];
    let new = part.new;
    // The new track on its own, until another joins it or it goes too.
    let after = trace.points[part.to + 1..].iter().take_while(|p| {
        p.on[new] == Some(part.on[new]) && p.gain[new] > 0.0 && p.gain[1 - new] == 0.0
    });
    let after: Vec<&Point> = after.collect();
    let mut found: Vec<Effect> = Vec::new();
    let mut unsure = false;
    for (n, deck) in pair.decks.into_iter().enumerate() {
        for read in [beat_effect, filter] {
            let heard = pair.points.iter().filter_map(|p| Some(read(p, deck)?.0));
            for name in heard.collect::<BTreeSet<_>>() {
                let on = |p: &Point| read(p, deck).filter(|e| e.0 == name).map(|e| e.1);
                let during = spans(pair.points.iter().map(|p| (p.at, on(p).is_some())), 0.0);
                let mut effect = Effect {
                    name,
                    on_new: n == 1,
                    during: during.iter().map(|(a, b)| b - a).sum(),
                    ..Effect::default()
                };
                if let Some(knobs) = on(end).filter(|_| effect.on_new) {
                    effect.knob = knobs[0];
                    // Without a tempo there are no bars to count.
                    let bars = |seconds: f64| Some(seconds * bpm? / 240.0);
                    let (mut held, mut since) = (knobs, end.at);
                    let mut still_on = true;
                    for p in &after {
                        let Some(knobs) = on(p) else {
                            still_on = false;
                            break;
                        };
                        if knobs.iter().zip(held).any(|(k, h)| (k - h).abs() > TOUCHED) {
                            (held, since) = (knobs, p.at);
                        }
                        effect.knob = knobs[0];
                        effect.after = bars(p.at - end.at)?;
                        effect.alone = effect.alone.max(bars(p.at - since)?);
                    }
                    unsure |= still_on && !effect.left_on();
                }
                found.push(effect);
            }
        }
    }
    // One that was surely left on counts, whatever became of the others.
    (!unsure || found.iter().any(Effect::left_on)).then_some(found)
}

fn mean(values: impl Iterator<Item = f64>) -> f64 {
    let (sum, n) = values.fold((0.0, 0u32), |(s, n), v| (s + v, n + 1));
    sum / f64::from(n.max(1))
}

fn db(power: f64) -> f64 {
    10.0 * power.max(1e-12).log10()
}
