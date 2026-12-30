//! Plays the joined mix: the first one, the way across, then the second.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};

use segue_mixlog::{Action, Control, Mix, Move, Value};
use segue_player::{DeckView, Hands, Live, MixerView, Monitor, Recorded, Replay, Tracks, STEP};

use crate::trace::{heard, Plan, Point, Trace};
use crate::{Joined, Take};

const FRAMES: u64 = STEP as u64;
/// How far apart, in steps, eased knobs are moved: about 12 ms, as a
/// controller would.
const EVERY: u64 = 8;
/// Steps kept free at the end for switches, which need one each.
const SWITCHES: f64 = 48.0;
/// A deck this far from where it was in the second mix, in seconds, would
/// sound different.
const OFF: f64 = 0.003;
/// How soon before the second mix takes over an unheard deck starts playing.
const RUN_UP: f64 = 0.4;

/// A DJ who never misses.
struct Robot {
    hands: Hands,
    live: Live,
    recorded: Recorded,
    monitor: Monitor,
    moves: Vec<u8>,
    sound: [f32; STEP * 2],
}

impl Robot {
    fn frame(&self) -> u64 {
        self.live.position()
    }

    fn send(&mut self, action: Action) -> Result<(), String> {
        self.hands.send(action).map_err(|_| busy())
    }

    fn step(&mut self) -> Result<(), String> {
        self.live.render(&mut self.sound);
        if (self.frame() / FRAMES).is_multiple_of(32) {
            self.write()?;
        }
        Ok(())
    }

    fn write(&mut self) -> Result<(), String> {
        self.recorded
            .write(&mut self.moves)
            .map_err(|e| e.to_string())
    }

    /// Makes moves one at a time, each heard before the next.
    fn all(&mut self, actions: Vec<Action>) -> Result<(), String> {
        for action in actions {
            self.send(action)?;
            self.step()?;
        }
        Ok(())
    }

    fn deck(&self, deck: usize) -> DeckView {
        self.monitor.deck(deck as u8 + 1)
    }
}

fn busy() -> String {
    "The mixes have too many moves at once to join".into()
}

fn number(deck: usize, control: Control, value: f64) -> Action {
    Action::deck(deck as u8 + 1, control, value)
}

fn switch(deck: usize, control: Control, on: bool) -> Action {
    number(deck, control, f64::from(u8::from(on)))
}

/// A move from the second mix, on the joined mix's decks.
fn moved(m: &Move, swap: bool) -> Action {
    let mut action = Action {
        deck: m.deck,
        control: m.c,
        value: m.v.clone(),
    };
    if swap {
        action.deck = m.deck.map(|d| 3 - d);
        if let Value::Number(v) = &mut action.value {
            match m.c {
                Control::Crossfader => *v = 1.0 - *v,
                Control::FxDeck if *v != 0.0 => *v = 3.0 - *v,
                _ => {}
            }
        }
    }
    action
}

/// The knobs and faders of a deck that change its sound smoothly.
fn knobs(d: &DeckView) -> [(Control, f64); 7] {
    [
        (Control::Tempo, d.tempo),
        (Control::Trim, d.trim),
        (Control::EqHigh, d.high),
        (Control::EqMid, d.mid),
        (Control::EqLow, d.low),
        (Control::Filter, d.filter),
        (Control::Volume, d.volume),
    ]
}

/// The second mix at the place where it takes over, on the joined mix's decks.
fn wanted(p: &Point, swap: bool) -> ([DeckView; 2], MixerView) {
    let (mut decks, mut mixer) = (p.decks.clone(), p.mixer.clone());
    if swap {
        decks.swap(0, 1);
        mixer.crossfader = 1.0 - mixer.crossfader;
        if mixer.fx_deck != 0 {
            mixer.fx_deck = 3 - mixer.fx_deck;
        }
    }
    (decks, mixer)
}

pub(crate) fn splice(
    first: Take,
    second: Take,
    b: &Trace,
    plan: Plan,
    tracks: &Tracks,
    stop: &AtomicBool,
) -> Result<Joined, String> {
    let rate = f64::from(first.mix.header.sample_rate);
    let mut replay = Replay::new(first.mix.clone(), tracks)?;
    while replay.position() < plan.leave {
        if stop.load(Ordering::Relaxed) {
            return Err("Stopped".into());
        }
        let next = plan.leave.min(replay.position() + FRAMES * 1000);
        replay.skip_to(next).map_err(|e| e.to_string())?;
    }
    let (before, hands, live, recorded) = replay.take_over(tracks.clone());
    let mut dj = Robot {
        monitor: live.player().exact_monitor(),
        hands,
        live,
        recorded,
        moves: Vec::new(),
        sound: [0.0; STEP * 2],
    };

    let swap = plan.deck[0] != plan.deck[1];
    let (shared, other) = (plan.deck[0], 1 - plan.deck[0]);
    let enter = &b.points[plan.enter];
    let (want, mixer) = wanted(enter, swap);

    // Clear the way: only the shared track plays on.
    let now = dj.monitor.mixer();
    let same_effect = now.fx_type == mixer.fx_type && now.fx_deck == mixer.fx_deck;
    let mut clear = Vec::new();
    if now.fx_on && !(mixer.fx_on && same_effect) {
        clear.push(Action::shared(Control::FxOn, 0.0));
    }
    if dj.deck(shared).sync {
        clear.push(switch(shared, Control::Sync, false));
    }
    let left = dj.deck(other);
    if left.playing {
        clear.push(switch(other, Control::Play, false));
    }
    if left.sync {
        clear.push(switch(other, Control::Sync, false));
    }
    if left.looping.is_some() {
        clear.push(number(other, Control::Loop, 0.0));
    }
    dj.all(clear)?;
    prepare(&mut dj, b, enter, plan, other, &want[other])?;

    // Ease the shared track across.
    let from = dj.deck(shared);
    let crossfader = dj.monitor.mixer().crossfader;
    let target = want[shared].seconds;
    let per_step = |tempo: f64| tempo * FRAMES as f64 / rate;
    let whole = target - from.seconds - SWITCHES * per_step(want[shared].tempo);
    let mut switched = false;
    let mut running = false;
    let mut sent: Vec<f64> = vec![f64::NAN; 8];
    loop {
        let at = dj.deck(shared);
        let left = target - at.seconds;
        if left <= per_step(at.tempo) / 2.0 {
            break;
        }
        if !at.playing {
            return Err("The shared track ends before the second mix starts".into());
        }
        let done = ((at.seconds - from.seconds) / whole.max(1e-9)).clamp(0.0, 1.0);
        if (dj.frame() / FRAMES).is_multiple_of(EVERY) || (done == 1.0 && !switched) {
            let ease = |a: f64, b: f64| if done == 1.0 { b } else { a + (b - a) * done };
            let pairs = knobs(&from).into_iter().zip(knobs(&want[shared]));
            let mut turns: Vec<Action> = pairs
                .map(|((control, a), (_, b))| number(shared, control, ease(a, b)))
                .collect();
            turns.push(Action::shared(
                Control::Crossfader,
                ease(crossfader, mixer.crossfader),
            ));
            for (turn, last) in turns.into_iter().zip(&mut sent) {
                let Value::Number(v) = turn.value else {
                    continue;
                };
                let start = if last.is_nan() {
                    // Nothing is sent for a knob that stays where it is.
                    current(&dj, &turn)
                } else {
                    *last
                };
                if (v - start).abs() > 1e-9 {
                    *last = v;
                    dj.send(turn)?;
                } else if last.is_nan() {
                    *last = start;
                }
            }
        }
        if want[other].playing && !running && left <= RUN_UP * at.tempo {
            running = true;
            run_up(&mut dj, shared, other, target, &want[other], rate)?;
            continue;
        }
        if done == 1.0 && !switched {
            switched = true;
            let switches = last_switches(&dj, shared, other, &want, &mixer);
            for action in switches {
                dj.send(action)?;
            }
        }
        dj.step()?;
    }

    // The second mix, from the same place in the shared track.
    let entered = dj.frame();
    let later = |frame: u64| frame - enter.frame + entered;
    let mut rest: VecDeque<&Move> = second
        .mix
        .moves
        .iter()
        .filter(|m| m.f >= enter.frame)
        .collect();
    let mut points = b.points[plan.enter..].iter().peekable();
    let end = later(second.end.max(enter.frame));
    while dj.frame() < end {
        if let Some(p) = points.next_if(|p| later(p.frame) <= dj.frame()) {
            if stop.load(Ordering::Relaxed) {
                return Err("Stopped".into());
            }
            check(&dj, p, swap)?;
        }
        while let Some(m) = rest.front().filter(|m| later(m.f) <= dj.frame()) {
            let action = moved(m, swap);
            match (&m.track, action.deck, &action.value) {
                (Some(track), Some(deck), Value::Text(id)) => {
                    let track = tracks.as_played(track)?;
                    dj.hands.load(deck, id, &track).map_err(|_| busy())?;
                }
                _ => dj.send(action)?,
            }
            rest.pop_front();
        }
        dj.step()?;
    }
    dj.write()?;
    if let Some((action, why)) = dj.recorded.last_refused() {
        return Err(format!(
            "The second mix can't follow the first: {:?}, {why}",
            action.control
        ));
    }

    let mut lines = Vec::new();
    before.write(&mut lines).map_err(|e| e.to_string())?;
    lines.extend(dj.moves);
    Ok(Joined {
        mix: Mix::read(lines.as_slice()).map_err(|e| e.to_string())?,
        start: first.start,
        end,
        seam: (plan.leave, entered),
    })
}

/// Where the knob that a move turns is now.
fn current(dj: &Robot, turn: &Action) -> f64 {
    match turn.deck {
        Some(d) => {
            let all = knobs(&dj.deck(usize::from(d) - 1));
            let mut all = all.iter();
            all.find(|k| k.0 == turn.control).map_or(f64::NAN, |k| k.1)
        }
        None => dj.monitor.mixer().crossfader,
    }
}

/// Puts the second mix's other track on the deck that isn't heard, as it was.
fn prepare(
    dj: &mut Robot,
    b: &Trace,
    enter: &Point,
    plan: Plan,
    other: usize,
    want: &DeckView,
) -> Result<(), String> {
    let mut moves = vec![switch(other, Control::Quantize, false)];
    if let Some(load) = enter.on[1 - plan.deck[1]] {
        let on = &b.loads[load];
        // Its hot cues as they were by then, not as it was loaded.
        let mut track = (*on.track).clone();
        let cues = want.hot_cues.iter().enumerate();
        track.info.hotcues = cues
            .filter_map(|(number, at)| Some(segue_player::hot_cue(number, (*at)?)))
            .collect();
        let sent = dj.hands.load(other as u8 + 1, &on.audio, &track);
        sent.map_err(|_| busy())?;
        for _ in 0..8 {
            dj.step()?;
        }
        if (dj.deck(other).cue - want.cue).abs() > 1e-4 {
            // CUE marks the place where a stopped track is.
            moves.push(number(other, Control::Seek, want.cue.max(0.0)));
            moves.push(switch(other, Control::Cue, true));
            moves.push(switch(other, Control::Cue, false));
        }
        moves.push(number(other, Control::Seek, want.seconds.max(0.0)));
    }
    moves.push(switch(other, Control::KeyLock, want.key_lock));
    moves.push(switch(other, Control::Listen, want.listening));
    // Its fader waits until the crossfader is where it was too.
    moves.push(number(other, Control::Volume, 0.0));
    let knobs = knobs(want).into_iter();
    moves.extend(
        knobs
            .filter(|k| k.0 != Control::Volume)
            .map(|(control, v)| number(other, control, v)),
    );
    dj.all(moves)
}

/// Starts the unheard deck so that it is in the right place when the second
/// mix takes over.
fn run_up(
    dj: &mut Robot,
    shared: usize,
    other: usize,
    target: f64,
    want: &DeckView,
    rate: f64,
) -> Result<(), String> {
    dj.all(vec![switch(other, Control::Play, true)])?;
    // Getting up to speed takes a moment.
    for _ in 0..32 {
        dj.step()?;
    }
    // Each try corrects what the one before got wrong.
    let mut correction = 0.0;
    for _ in 0..3 {
        let lead = |dj: &Robot| {
            let (s, o) = (dj.deck(shared), dj.deck(other));
            let time = (target - s.seconds) / s.tempo;
            (want.seconds - time * want.tempo, o.seconds)
        };
        let (due, _) = lead(dj);
        let ahead = FRAMES as f64 / rate * want.tempo;
        let place = (due + ahead + correction).max(0.0);
        dj.all(vec![number(other, Control::Seek, place)])?;
        for _ in 0..8 {
            dj.step()?;
        }
        let (due, is) = lead(dj);
        if (due - is).abs() < OFF / 30.0 {
            break;
        }
        correction += due - is;
    }
    Ok(())
}

/// The switches that differ just before the second mix takes over.
fn last_switches(
    dj: &Robot,
    shared: usize,
    other: usize,
    want: &[DeckView; 2],
    mixer: &MixerView,
) -> Vec<Action> {
    let now = dj.monitor.mixer();
    let mut all = Vec::new();
    for d in [shared, other] {
        let (is, to) = (dj.deck(d), &want[d]);
        for (control, is, to) in [
            (Control::KeyLock, is.key_lock, to.key_lock),
            (Control::Quantize, is.quantize, to.quantize),
            (Control::Listen, is.listening, to.listening),
            (Control::Sync, is.sync, to.sync),
        ] {
            if is != to {
                all.push(switch(d, control, to));
            }
        }
    }
    all.push(number(other, Control::Volume, want[other].volume));
    if now.fx_type != mixer.fx_type && !mixer.fx_type.is_empty() {
        all.push(Action::shared(Control::FxType, mixer.fx_type));
    }
    if now.fx_deck != mixer.fx_deck {
        all.push(Action::shared(Control::FxDeck, f64::from(mixer.fx_deck)));
    }
    for (control, is, to) in [
        (Control::FxBeats, now.fx_beats, mixer.fx_beats),
        (Control::FxDepth, now.fx_depth, mixer.fx_depth),
        (Control::HeadMix, now.head_mix, mixer.head_mix),
        (Control::HeadLevel, now.head_level, mixer.head_level),
    ] {
        if is != to {
            all.push(Action::shared(control, to));
        }
    }
    if now.fx_on != mixer.fx_on {
        let on = f64::from(u8::from(mixer.fx_on));
        all.push(Action::shared(Control::FxOn, on));
    }
    all
}

/// Whether what is heard is what was heard in the second mix.
fn check(dj: &Robot, p: &Point, swap: bool) -> Result<(), String> {
    let (want, mixer) = wanted(p, swap);
    let now = dj.monitor.mixer();
    for (d, want) in want.iter().enumerate() {
        let is = dj.deck(d);
        let hears = heard(d, want, &mixer);
        let off = (is.seconds - want.seconds).abs();
        if hears != heard(d, &is, &now) || (hears && off > OFF) {
            return Err("The second mix wouldn't sound the way you played it".into());
        }
    }
    Ok(())
}
