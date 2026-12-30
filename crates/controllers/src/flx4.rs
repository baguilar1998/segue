//! The Pioneer DDJ-FLX4.
//!
//! Message numbers come from openDJ's DDJ-FLX4 device file and mapping, which
//! build on the Mixxx mapping by Warker, nschloe, dj3730, jusko and Robert904,
//! and on ElHanko's. The code here is Segue's own. It has not been tried on a
//! real FLX4 yet.
//!
//! What the messages have in common:
//!
//! - Deck 1 is on MIDI channel 1 and deck 2 on channel 2. Their pads are on
//!   channels 8 and 10, or 9 and 11 while SHIFT is held. Beat FX is on 5 and
//!   6, and the rest of the mixer and the browser on 7.
//! - SHIFT makes most buttons send another number, so its layer needs no
//!   memory here. The Beat FX arrows are the exception.
//! - Each pad mode has its own eight numbers, so a pad says its mode too.
//! - A light has the number of its button. Many have a second one for while
//!   SHIFT is held.

use segue_mixlog::{Action, Control};
use segue_player::{DeckView, MixerView};

use crate::Event;

/// Asks the unit where its knobs are. It also has to be told every so often
/// that DJ software is there, and this does that too.
pub(crate) const HELLO: [u8; 12] = [
    0xF0, 0x00, 0x40, 0x05, 0x00, 0x00, 0x04, 0x05, 0x00, 0x50, 0x02, 0xF7,
];

/// Knobs and faders: the status byte, the number of the rough half, the deck
/// or 0 for both, and what it is. The fine half comes next, 0x20 higher.
#[rustfmt::skip]
const KNOBS: [(u8, u8, u8, Control); 19] = [
    (0xB0, 0x00, 1, Control::Tempo),
    (0xB0, 0x04, 1, Control::Trim),
    (0xB0, 0x07, 1, Control::EqHigh),
    (0xB0, 0x0B, 1, Control::EqMid),
    (0xB0, 0x0F, 1, Control::EqLow),
    (0xB0, 0x13, 1, Control::Volume),
    (0xB1, 0x00, 2, Control::Tempo),
    (0xB1, 0x04, 2, Control::Trim),
    (0xB1, 0x07, 2, Control::EqHigh),
    (0xB1, 0x0B, 2, Control::EqMid),
    (0xB1, 0x0F, 2, Control::EqLow),
    (0xB1, 0x13, 2, Control::Volume),
    (0xB6, 0x17, 1, Control::Filter),
    (0xB6, 0x18, 2, Control::Filter),
    (0xB6, 0x0C, 0, Control::HeadMix),
    (0xB6, 0x0D, 0, Control::HeadLevel),
    (0xB6, 0x1F, 0, Control::Crossfader),
    // One knob. The channel follows the Beat FX channel switch.
    (0xB4, 0x02, 0, Control::FxDepth),
    (0xB5, 0x02, 0, Control::FxDepth),
];
const FINE: u8 = 0x20;

/// How far the tempo slider reaches either way. SHIFT + BEAT SYNC steps on.
const TEMPO_RANGES: [f64; 4] = [0.06, 0.10, 0.16, 0.50];

/// The wheel's steps in a full turn.
const TICKS_PER_TURN: f64 = 720.0;
const DEGREES_PER_TICK: f64 = 360.0 / TICKS_PER_TURN;
/// [`Control::Jog`] units for each step of the rim. A quarter turn a second
/// then bends the tempo by 2.5%, as openDJ found right for this wheel.
const BEND: f64 = 0.14;
/// Seconds of track that SHIFT and the wheel search through each step.
const SEARCH: f64 = 0.75;
/// Seconds one jog unit moves a deck that is playing or held, and one that is
/// paused.
const JOG_MOVING: f64 = 0.001;
const JOG_PAUSED: f64 = 0.018;

/// The first pad's number in each mode Segue uses.
const HOT_CUES: u8 = 0x00;
const JUMPS: u8 = 0x20;
const LOOPS: u8 = 0x60;
/// Beats, pad by pad.
const JUMP_BEATS: [f64; 8] = [-1.0, 1.0, -2.0, 2.0, -4.0, 4.0, -8.0, 8.0];
const LOOP_BEATS: [f64; 8] = [0.25, 0.5, 1.0, 2.0, 4.0, 8.0, 16.0, 32.0];
/// The shortest and longest loop the player has.
const LOOP_LIMITS: std::ops::RangeInclusive<f64> = 0.25..=64.0;
/// SHIFT + CUE/LOOP CALL jumps this far.
const FAR_JUMP: f64 = 32.0;

/// The pad mode buttons: HOT CUE, PAD FX 1, BEAT JUMP and SAMPLER, then
/// KEYBOARD, PAD FX 2, BEAT LOOP and KEY SHIFT, which are the same four with
/// SHIFT.
const PAD_MODES: [u8; 8] = [0x1B, 0x1E, 0x20, 0x22, 0x69, 0x6B, 0x6D, 0x6F];

/// The player's beat effects, in the order FX SELECT goes through them.
const EFFECTS: [&str; 9] = [
    "echo",
    "reverb",
    "trans",
    "ping_pong",
    "flanger",
    "phaser",
    "roll",
    "brake",
    "noise",
];
/// The shortest and longest effect the player takes, in beats.
const FX_LIMITS: std::ops::RangeInclusive<f64> = 0.0625..=32.0;

const ON: u8 = 0x7F;

/// What this side of the unit is doing.
#[derive(Clone, Copy)]
struct Side {
    shift: bool,
    touched: bool,
    cue_held: bool,
    /// The pad mode button last pressed.
    pads: u8,
    /// Which of [`TEMPO_RANGES`] is on.
    range: usize,
}

/// Turns the DDJ-FLX4's messages into moves, and the state of the decks into
/// messages for its lights. It does no input or output of its own.
pub struct Flx4 {
    sides: [Side; 2],
    /// The rough half of each of [`KNOBS`], waiting for the fine one.
    rough: [Option<u8>; KNOBS.len()],
    /// Where each of [`KNOBS`] was last.
    places: [Option<u16>; KNOBS.len()],
    /// Whether the Beat FX channel switch sends to each deck.
    fx_channels: [bool; 2],
    /// The lights as last sent, always in the same order.
    lit: Vec<[u8; 3]>,
}

impl Default for Flx4 {
    fn default() -> Self {
        Self::new()
    }
}

impl Flx4 {
    /// Starts as the unit does: hot cue pads, and a tempo slider of ±6%.
    pub fn new() -> Self {
        Self {
            sides: [Side {
                shift: false,
                touched: false,
                cue_held: false,
                pads: PAD_MODES[0],
                range: 0,
            }; 2],
            rough: [None; KNOBS.len()],
            places: [None; KNOBS.len()],
            fx_channels: [false; 2],
            lit: Vec::new(),
        }
    }

    /// Adds what a message means to `out`. Switches flip what `decks` and
    /// `mixer` say, so pass the state as it is now. Anything unknown is
    /// ignored.
    pub fn message(
        &mut self,
        bytes: &[u8],
        decks: &[DeckView; 2],
        mixer: &MixerView,
        out: &mut Vec<Event>,
    ) {
        let &[status, number, value] = bytes else {
            return;
        };
        if number > 0x7F || value > 0x7F {
            return;
        }
        // A release can also come as a "note off", 0x10 below.
        let (status, value) = match status {
            0x80..=0x8F => (status + 0x10, 0),
            _ => (status, value),
        };
        let down = value > 0;
        match status {
            0x90 | 0x91 => {
                let d = usize::from(status - 0x90);
                self.button(d, number, down, &decks[d], out);
            }
            0x94 | 0x95 => self.effect(status, number, down, mixer, out),
            0x96 if down => match number {
                0x41 => out.push(Event::BrowsePress),
                0x46 => out.push(Event::Load(1)),
                0x47 => out.push(Event::Load(2)),
                _ => {}
            },
            0x97..=0x9A if down => {
                let (deck, shift) = ((status - 0x97) / 2 + 1, (status - 0x97) % 2 == 1);
                pad(deck, number, shift, out);
            }
            0xB0 | 0xB1 if matches!(number, 0x21..=0x23 | 0x29) => {
                let d = usize::from(status - 0xB0);
                self.wheel(d, number, f64::from(value) - 64.0, &decks[d], out);
            }
            0xB6 if number == 0x40 => {
                // 1, 2... clockwise and 127, 126... the other way.
                let steps = i32::from(value) - if value >= 64 { 128 } else { 0 };
                if steps != 0 {
                    out.push(Event::Browse(steps));
                }
            }
            _ => self.knob(status, number, value, out),
        }
    }

    /// The buttons on deck `d`, counting from 0.
    fn button(&mut self, d: usize, number: u8, down: bool, view: &DeckView, out: &mut Vec<Event>) {
        let side = &mut self.sides[d];
        let mut send =
            |c: Control, v: f64| out.push(Event::Action(Action::deck(d as u8 + 1, c, v)));
        // Held buttons first. SHIFT may change while one is down, so either
        // of its numbers lets go of it.
        match number {
            0x3F => side.shift = down,
            0x36 | 0x67 => {
                if side.touched != down {
                    side.touched = down;
                    send(Control::Touch, on(down));
                }
            }
            0x0C if down => {
                side.cue_held = true;
                send(Control::Cue, 1.0);
            }
            0x0C | 0x48 if !down => {
                if std::mem::take(&mut side.cue_held) {
                    send(Control::Cue, 0.0);
                }
            }
            _ => {}
        }
        if !down {
            return;
        }
        match number {
            0x0B => send(Control::Play, on(!view.playing)),
            // SHIFT + CUE: back to the start of the track.
            0x48 => send(Control::Seek, 0.0),
            0x58 => send(Control::Sync, on(!view.sync)),
            // BEAT SYNC held down.
            0x5C => send(Control::Sync, 1.0),
            0x60 => {
                side.range = (side.range + 1) % TEMPO_RANGES.len();
                // The slider hasn't moved, but it now means another tempo.
                let tempo = KNOBS
                    .iter()
                    .position(|k| (k.2, k.3) == (d as u8 + 1, Control::Tempo));
                if let Some((i, place)) = tempo.and_then(|i| Some((i, self.places[i]?))) {
                    out.push(self.turned(i, place));
                }
            }
            0x54 => send(Control::Listen, on(!view.listening)),
            0x68 => send(Control::Quantize, on(!view.quantize)),
            0x10 => send(Control::LoopIn, 1.0),
            0x11 => send(Control::LoopOut, 1.0),
            0x4D if view.looping.is_some() => send(Control::Loop, 0.0),
            0x4D => send(Control::Loop, 4.0),
            0x50 => send(Control::Reloop, 1.0),
            0x51 | 0x53 => {
                let step = if number == 0x51 { -1.0 } else { 1.0 };
                // A loop marked by hand can be any length, so this goes to
                // the nearest one the player has.
                let beats = loop_beats(view).map(|b| (b.log2() + step).round().exp2());
                if let Some(beats) = beats.filter(|b| LOOP_LIMITS.contains(b)) {
                    send(Control::Loop, beats);
                }
            }
            0x3E => send(Control::Jump, -FAR_JUMP),
            0x3D => send(Control::Jump, FAR_JUMP),
            _ if PAD_MODES.contains(&number) => side.pads = number,
            _ => {}
        }
    }

    /// The wheel on deck `d`, counting from 0, turned this many steps.
    fn wheel(&self, d: usize, number: u8, ticks: f64, view: &DeckView, out: &mut Vec<Event>) {
        let held = self.sides[d].touched;
        let (control, value) = match number {
            // The rim, and the top when it isn't set to scratch.
            0x21 | 0x23 => (Control::Jog, ticks * BEND),
            // The top. It can run on after the hand has let go, and the
            // record is only held while it is touched.
            0x22 if held => (Control::Scratch, ticks * DEGREES_PER_TICK),
            // With SHIFT: a search.
            0x29 if held || view.playing => (Control::Jog, ticks * SEARCH / JOG_MOVING),
            0x29 => (Control::Jog, ticks * SEARCH / JOG_PAUSED),
            _ => return,
        };
        if ticks != 0.0 {
            out.push(Event::Action(Action::deck(d as u8 + 1, control, value)));
        }
    }

    /// The Beat FX strip.
    fn effect(
        &mut self,
        status: u8,
        number: u8,
        down: bool,
        mixer: &MixerView,
        out: &mut Vec<Event>,
    ) {
        let mut send = |a: Action| out.push(Event::Action(a));
        match (status, number) {
            // The switch says which position it left as well as which it
            // came to. In the middle both should be on.
            (0x94, 0x10) | (0x95, 0x11) => {
                self.fx_channels[usize::from(status - 0x94)] = down;
                let deck = match self.fx_channels {
                    [true, true] => 0.0,
                    [true, false] => 1.0,
                    [false, true] => 2.0,
                    [false, false] => return,
                };
                send(Action::shared(Control::FxDeck, deck));
            }
            _ if !down => {}
            (0x94, 0x63 | 0x64) => {
                let step = if number == 0x63 { 1 } else { EFFECTS.len() - 1 };
                let next = EFFECTS
                    .iter()
                    .position(|e| *e == mixer.fx_type)
                    .map_or(0, |i| (i + step) % EFFECTS.len());
                send(Action::shared(Control::FxType, EFFECTS[next]));
            }
            // With SHIFT these set the effect's tempo, which Segue can't.
            (0x94, 0x4A | 0x4B) if !self.sides.iter().any(|s| s.shift) => {
                let beats = mixer.fx_beats * if number == 0x4A { 0.5 } else { 2.0 };
                if FX_LIMITS.contains(&beats) {
                    send(Action::shared(Control::FxBeats, beats));
                }
            }
            // The channel follows the channel switch.
            (_, 0x47) => send(Action::shared(Control::FxOn, on(!mixer.fx_on))),
            _ => {}
        }
    }

    /// Half of a knob's place. Nothing is sent until both halves are in, as
    /// one new half with one old one would be a place it never was.
    fn knob(&mut self, status: u8, number: u8, value: u8, out: &mut Vec<Event>) {
        for (i, &(s, rough, ..)) in KNOBS.iter().enumerate() {
            if s != status {
                continue;
            }
            if number == rough {
                self.rough[i] = Some(value);
            } else if number == rough + FINE {
                let Some(rough) = self.rough[i] else { return };
                let place = u16::from(rough) << 7 | u16::from(value);
                if self.places[i].replace(place) != Some(place) {
                    out.push(self.turned(i, place));
                }
            }
        }
    }

    /// One of [`KNOBS`] at a place from 0 to 16383.
    fn turned(&self, i: usize, place: u16) -> Event {
        let (_, _, deck, control) = KNOBS[i];
        let mut value = fraction(place);
        if deck == 0 {
            return Event::Action(Action::shared(control, value));
        }
        if control == Control::Tempo {
            // The top sends 0 and is slowest, as on all Pioneer decks.
            let range = TEMPO_RANGES[self.sides[usize::from(deck - 1)].range];
            value = 1.0 + range * (value * 2.0 - 1.0);
        }
        Event::Action(Action::deck(deck, control, value))
    }

    /// The messages that bring the lights up to date: only what changed since
    /// the last call, or all of them the first time.
    pub fn lights(&mut self, decks: &[DeckView; 2], mixer: &MixerView) -> Vec<[u8; 3]> {
        let now = self.all_lights(decks, mixer);
        let changed = now
            .iter()
            .enumerate()
            .filter(|(i, light)| self.lit.get(*i) != Some(*light))
            .map(|(_, light)| *light)
            .collect();
        self.lit = now;
        changed
    }

    /// Makes the next [`Flx4::lights`] send every light again.
    pub fn refresh_lights(&mut self) {
        self.lit.clear();
    }

    /// The messages that turn every light off.
    pub fn lights_off(&mut self) -> Vec<[u8; 3]> {
        self.lit = self.all_lights(&Default::default(), &Default::default());
        for light in &mut self.lit {
            light[2] = 0;
        }
        self.lit.clone()
    }

    /// Call this when the unit is unplugged. It lets go of anything held, so
    /// a deck isn't left stuck under a hand that is gone, and forgets where
    /// everything was, ready for the unit to come back. The tempo ranges stay.
    pub fn unplugged(&mut self, out: &mut Vec<Event>) {
        for (deck, side) in (1..).zip(&self.sides) {
            if side.touched {
                out.push(Event::Action(Action::deck(deck, Control::Touch, 0.0)));
            }
            if side.cue_held {
                out.push(Event::Action(Action::deck(deck, Control::Cue, 0.0)));
            }
        }
        let ranges = self.sides.map(|s| s.range);
        *self = Self::new();
        for (side, range) in self.sides.iter_mut().zip(ranges) {
            side.range = range;
        }
    }

    fn all_lights(&self, decks: &[DeckView; 2], mixer: &MixerView) -> Vec<[u8; 3]> {
        let mut all = Vec::new();
        let mut light = |status: u8, number: u8, lit: bool| {
            all.push([status, number, if lit { ON } else { 0 }])
        };
        for (d, (view, side)) in (0..).zip(decks.iter().zip(&self.sides)) {
            let deck = 0x90 + d;
            // The sources disagree on PLAY's light with SHIFT: 0x47 or 0x0E.
            for number in [0x0B, 0x47, 0x0E] {
                light(deck, number, view.playing);
            }
            let at_cue = view.loaded && !view.playing && (view.seconds - view.cue).abs() < 0.01;
            for number in [0x0C, 0x48] {
                light(deck, number, at_cue || side.cue_held);
            }
            light(deck, 0x58, view.sync);
            light(deck, 0x54, view.listening);
            for number in [0x10, 0x4C, 0x11, 0x4E, 0x4D, 0x50] {
                light(deck, number, view.looping.is_some());
            }
            for mode in PAD_MODES {
                light(deck, mode, mode == side.pads);
            }
            let beats = loop_beats(view);
            for pads in [0x97 + 2 * d, 0x98 + 2 * d] {
                for n in 0..8u8 {
                    let i = usize::from(n);
                    light(pads, HOT_CUES + n, view.hot_cues[i].is_some());
                    light(pads, JUMPS + n, view.loaded);
                    let this = beats.is_some_and(|b| (b / LOOP_BEATS[i] - 1.0).abs() < 0.02);
                    light(pads, LOOPS + n, this);
                }
            }
            // The unit's own show for a loaded track.
            light(0x9F, d, view.loaded);
        }
        for (status, number) in [(0x94, 0x47), (0x94, 0x43), (0x95, 0x47)] {
            light(status, number, mixer.fx_on);
        }
        for (status, view) in [0xB0, 0xB1].into_iter().zip(decks) {
            let level = (view.level.clamp(0.0, 1.0) * f64::from(ON)).round();
            all.push([status, 0x02, level as u8]);
        }
        all
    }
}

fn on(yes: bool) -> f64 {
    f64::from(u8::from(yes))
}

/// A knob's place from 0 to 16383 as 0 to 1. The middle of 14 bits is 8192,
/// which isn't halfway, so each side has its own scale to make it 0.5 exactly.
fn fraction(place: u16) -> f64 {
    const MIDDLE: f64 = 8192.0;
    let place = f64::from(place);
    if place <= MIDDLE {
        place / MIDDLE / 2.0
    } else {
        0.5 + (place - MIDDLE) / (MIDDLE - 1.0) / 2.0
    }
}

/// A pad going down.
fn pad(deck: u8, number: u8, shift: bool, out: &mut Vec<Event>) {
    let n = number % 8;
    let (control, value) = match (number - n, shift) {
        (HOT_CUES, false) => (Control::HotCue, f64::from(n) + 1.0),
        (HOT_CUES, true) => (Control::HotCueClear, f64::from(n) + 1.0),
        (JUMPS, false) => (Control::Jump, JUMP_BEATS[usize::from(n)]),
        (LOOPS, false) => (Control::Loop, LOOP_BEATS[usize::from(n)]),
        _ => return,
    };
    out.push(Event::Action(Action::deck(deck, control, value)));
}

/// How long the loop that is on lasts, in beats.
fn loop_beats(view: &DeckView) -> Option<f64> {
    let (from, to) = view.looping?;
    // `bpm` is what is heard, so take the tempo back out of it.
    let beats = (to - from) * view.bpm / view.tempo / 60.0;
    (beats.is_finite() && beats > 0.0).then_some(beats)
}
