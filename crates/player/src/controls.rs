//! What each move means on openDJ's engine.

use std::sync::Arc;

use opendj_control::{ControlHandle, ControlRegistry};
use opendj_engine::{
    deck_group, effect_group, effect_unit_group, eq_group, quick_effect_group, AVAILABLE_EFFECTS,
    BEAT_FX_UNIT,
};
use segue_mixlog::Control;

use crate::monitor::{DeckHandles, MixerHandles, Monitor, Positions};
use crate::Refusal;

/// Segue has two decks.
pub(crate) const DECKS: usize = 2;
/// How far the tempo can move either way.
pub(crate) const TEMPO_RANGE: f64 = 0.5;
/// Hot cue pads on each deck.
pub(crate) const HOT_CUES: usize = 8;
/// Loop lengths in beats.
const LOOP_SIZES: [f64; 9] = [0.25, 0.5, 1.0, 2.0, 4.0, 8.0, 16.0, 32.0, 64.0];
/// A loop length the engine takes but no pad has.
const NO_PAD: f64 = 512.0;

/// Segue's names for effects, and openDJ's.
pub(crate) const EFFECTS: [(&str, &str); 9] = [
    ("echo", "Echo"),
    ("reverb", "Reverb"),
    ("trans", "Gate"),
    ("ping_pong", "Multi Tap"),
    ("flanger", "Flanger"),
    ("phaser", "Phaser"),
    ("roll", "Roll"),
    ("brake", "Brake"),
    ("noise", "Noise"),
];

struct Deck {
    play: ControlHandle,
    cue: ControlHandle,
    hot_cues: [ControlHandle; HOT_CUES],
    hot_cue_clears: [ControlHandle; HOT_CUES],
    jump: ControlHandle,
    touch: ControlHandle,
    scratch: ControlHandle,
    listen: ControlHandle,
    /// How long the track is, in seconds. 0 without one. openDJ's own control
    /// for this stops at an hour.
    length: f64,
    playposition: ControlHandle,
    jog: ControlHandle,
    loops: [ControlHandle; LOOP_SIZES.len()],
    loop_size: ControlHandle,
    loop_start: ControlHandle,
    loop_end: ControlHandle,
    bpm: ControlHandle,
    loop_on: ControlHandle,
    loop_in: ControlHandle,
    loop_out: ControlHandle,
    reloop: ControlHandle,
    loop_exit: ControlHandle,
    rate: ControlHandle,
    sync: ControlHandle,
    key_lock: ControlHandle,
    quantize: ControlHandle,
    trim: ControlHandle,
    high: ControlHandle,
    mid: ControlHandle,
    low: ControlHandle,
    filter: ControlHandle,
    volume: ControlHandle,
}

/// The engine's controls that moves act on, looked up once.
pub(crate) struct Controls {
    decks: [Deck; DECKS],
    crossfader: ControlHandle,
    fx_type: ControlHandle,
    fx_route: ControlHandle,
    fx_beats: ControlHandle,
    fx_depth: ControlHandle,
    fx_on: ControlHandle,
    head_mix: ControlHandle,
    head_level: ControlHandle,
}

fn find(registry: &ControlRegistry, group: &str, item: &str) -> Result<ControlHandle, String> {
    registry
        .get(group, item)
        .ok_or_else(|| format!("this engine has no control {group},{item}"))
}

impl Controls {
    /// Finds the controls and sets the ones a mix relies on, so that nothing
    /// depends on an engine default.
    pub(crate) fn new(registry: &ControlRegistry) -> Result<Self, String> {
        let find = |group: &str, item: &str| find(registry, group, item);
        let deck = |d: usize| -> Result<Deck, String> {
            let g = deck_group(d);
            let eq = eq_group(d);
            find(&g, "rateRange")?.set(TEMPO_RANGE);
            find(&g, "quantize")?.set_bool(false);
            // Up is faster.
            find(&g, "rate_dir")?.set(1.0);
            let pads = |what: &str| -> Result<[ControlHandle; HOT_CUES], String> {
                let all: Result<Vec<_>, _> = (1..=HOT_CUES)
                    .map(|n| find(&g, &format!("hotcue_{n}_{what}")))
                    .collect();
                all?.try_into().map_err(|_| "hot cues".into())
            };
            let mut loops = Vec::new();
            for beats in LOOP_SIZES {
                loops.push(find(&g, &format!("beatloop_{beats}_activate"))?);
            }
            Ok(Deck {
                play: find(&g, "play")?,
                cue: find(&g, "cue_default")?,
                hot_cues: pads("activate")?,
                hot_cue_clears: pads("clear")?,
                jump: find(&g, "beatjump")?,
                touch: find(&g, "scratch2_enable")?,
                scratch: find(&g, "jog_scratch")?,
                listen: find(&g, "pfl")?,
                length: 0.0,
                playposition: find(&g, "playposition")?,
                jog: find(&g, "jog")?,
                loops: loops.try_into().map_err(|_| "loop sizes")?,
                loop_size: find(&g, "beatloop_size")?,
                loop_start: find(&g, "loop_start_position")?,
                loop_end: find(&g, "loop_end_position")?,
                bpm: find(&g, "bpm")?,
                loop_on: find(&g, "loop_enabled")?,
                loop_in: find(&g, "loop_in")?,
                loop_out: find(&g, "loop_out")?,
                reloop: find(&g, "reloop_toggle")?,
                loop_exit: find(&g, "reloop_toggle")?,
                rate: find(&g, "rate")?,
                sync: find(&g, "sync_enabled")?,
                key_lock: find(&g, "keylock")?,
                quantize: find(&g, "quantize")?,
                trim: find(&g, "pregain")?,
                high: find(&eq, "parameter3")?,
                mid: find(&eq, "parameter2")?,
                low: find(&eq, "parameter1")?,
                filter: find(&quick_effect_group(d), "super1")?,
                volume: find(&g, "volume")?,
            })
        };
        let decks = [deck(0)?, deck(1)?];
        // Loading a track must not move the DJ's own knobs: the log would say
        // one thing and the engine another.
        for item in ["fx", "eq", "gain", "tempo"] {
            find("[Controls]", &format!("auto_reset_{item}"))?.set_bool(false);
        }
        for item in [
            "bpm_match_on_load",
            "sync_on_play",
            "key_match_on_load",
            "pfl_on_load",
        ] {
            find("[Controls]", item)?.set(0.0);
        }
        // Tracks play at the level they were made. Levelling is for later, and
        // will be a move of its own.
        find("[ReplayGain]", "ReplayGainEnabled")?.set_bool(false);
        find("[Master]", "gain")?.set(1.0);

        let unit = effect_unit_group(BEAT_FX_UNIT);
        let effect = effect_group(BEAT_FX_UNIT, 0);
        find(&unit, "enabled")?.set_bool(true);
        find(&unit, "mix")?.set(1.0);
        Ok(Self {
            decks,
            crossfader: find("[Master]", "crossfader")?,
            fx_type: find(&effect, "loaded_effect")?,
            fx_route: find(&unit, "route")?,
            fx_beats: find(&effect, "beats")?,
            fx_depth: find(&effect, "meta")?,
            fx_on: find(&effect, "enabled")?,
            head_mix: find("[Master]", "headMix")?,
            head_level: find("[Master]", "headGain")?,
        })
    }

    /// Read-only handles on everything the screen shows.
    pub(crate) fn monitor(&self, registry: Arc<ControlRegistry>, positions: Positions) -> Monitor {
        let deck = |i: usize| {
            let d = &self.decks[i];
            let g = deck_group(i);
            let extra = |item: &str| registry.get(&g, item);
            DeckHandles {
                loaded: extra("track_loaded"),
                play: d.play.clone(),
                bpm: extra("bpm"),
                rate: d.rate.clone(),
                sync: d.sync.clone(),
                key_lock: d.key_lock.clone(),
                quantize: d.quantize.clone(),
                listen: d.listen.clone(),
                touch: d.touch.clone(),
                trim: d.trim.clone(),
                high: d.high.clone(),
                mid: d.mid.clone(),
                low: d.low.clone(),
                filter: d.filter.clone(),
                volume: d.volume.clone(),
                level: extra("VuMeter"),
                cue: extra("cue_point"),
                loop_on: d.loop_on.clone(),
                loop_start: extra("loop_start_position"),
                loop_end: extra("loop_end_position"),
                hot_cues: std::array::from_fn(|n| {
                    let item = |what: &str| extra(&format!("hotcue_{}_{what}", n + 1));
                    (item("enabled"), item("position"))
                }),
            }
        };
        Monitor {
            decks: [deck(0), deck(1)],
            mixer: MixerHandles {
                crossfader: self.crossfader.clone(),
                fx_type: self.fx_type.clone(),
                fx_route: self.fx_route.clone(),
                fx_beats: self.fx_beats.clone(),
                fx_depth: self.fx_depth.clone(),
                fx_on: self.fx_on.clone(),
                head_mix: self.head_mix.clone(),
                head_level: self.head_level.clone(),
                level: registry.get("[Master]", "VuMeter"),
            },
            positions,
        }
    }

    /// Notes that a track of `length` seconds is on its way to a deck.
    pub(crate) fn loaded(&mut self, deck: usize, length: f64) {
        self.decks[deck].length = length;
    }

    /// Sets a control from a number. Loads and effect names are not numbers,
    /// see [`Controls::effect`] and [`crate::Player::apply`].
    pub(crate) fn number(&self, deck: Option<usize>, c: Control, v: f64) -> Result<(), Refusal> {
        // The engine treats numbers this tiny as 0, but only once it is
        // running, so they would mean different things at different times.
        let v = if v.is_subnormal() { 0.0 } else { v };
        // The log must never hold a value the engine would quietly change.
        let allowed = match c {
            Control::Seek => 0.0..=f64::MAX,
            Control::Jog | Control::Scratch => -1e6..=1e6,
            Control::Jump => -64.0..=64.0,
            Control::HotCue | Control::HotCueClear => 1.0..=HOT_CUES as f64,
            Control::Loop => 0.0..=64.0,
            Control::Tempo => 1.0 - TEMPO_RANGE..=1.0 + TEMPO_RANGE,
            Control::FxDeck => 0.0..=DECKS as f64,
            Control::FxBeats => 0.0625..=32.0,
            _ => 0.0..=1.0,
        };
        if !allowed.contains(&v) {
            return Err(Refusal::OutOfRange);
        }
        match c {
            Control::Load | Control::FxType => return Err(Refusal::WrongKind),
            Control::Crossfader => self.crossfader.set(v * 2.0 - 1.0),
            // openDJ's routes: 1 and 2 for a deck, 5 for both.
            Control::FxDeck => match v {
                0.0 => self.fx_route.set(5.0),
                1.0 | 2.0 => self.fx_route.set(v),
                _ => return Err(Refusal::NoSuchDeck),
            },
            Control::FxBeats => self.fx_beats.set(v),
            Control::FxDepth => self.fx_depth.set(v),
            Control::FxOn => switch(&self.fx_on, v)?,
            Control::HeadMix => self.head_mix.set(v * 2.0 - 1.0),
            Control::HeadLevel => self.head_level.set(v),
            _ => {
                let d = &self.decks[deck.ok_or(Refusal::NeedsDeck)?];
                // openDJ would keep these and do them to the next track.
                let needs_track = matches!(
                    c,
                    Control::Seek
                        | Control::Jog
                        | Control::Scratch
                        | Control::Jump
                        | Control::Loop
                        | Control::LoopIn
                        | Control::LoopOut
                        | Control::Reloop
                        | Control::HotCue
                        | Control::HotCueClear
                );
                if d.length <= 0.0 && needs_track {
                    return Err(Refusal::EmptyDeck);
                }
                match c {
                    Control::Play => switch(&d.play, v)?,
                    Control::Cue => switch(&d.cue, v)?,
                    Control::HotCue => press(pad(&d.hot_cues, v)?),
                    Control::HotCueClear => press(pad(&d.hot_cue_clears, v)?),
                    Control::Jump => d.jump.set(v),
                    Control::LoopIn => press(&d.loop_in),
                    Control::LoopOut => press(&d.loop_out),
                    Control::Reloop => press(&d.reloop),
                    Control::Touch => switch(&d.touch, v)?,
                    Control::Scratch => d.scratch.set(d.scratch.get() + v),
                    Control::Listen => switch(&d.listen, v)?,
                    Control::Seek if v > d.length => return Err(Refusal::OutOfRange),
                    Control::Seek => d.playposition.set(v / d.length),
                    // The engine empties this each step, so turns that arrive
                    // together add up.
                    Control::Jog => d.jog.set(d.jog.get() + v),
                    Control::Loop if v == 0.0 => {
                        if d.loop_on.get_bool() {
                            press(&d.loop_exit);
                        }
                    }
                    Control::Loop => {
                        let i = LOOP_SIZES
                            .iter()
                            .position(|&s| s == v)
                            .ok_or(Refusal::UnknownLoop)?;
                        // The engine compares pads with the last one pressed,
                        // which isn't the loop's length if it was marked by
                        // hand.
                        if d.loop_on.get_bool() {
                            let same = (d.loop_beats() - v).abs() < v * 0.02;
                            d.loop_size.set(if same { v } else { NO_PAD });
                        }
                        press(&d.loops[i]);
                    }
                    Control::Tempo => d.rate.set((v - 1.0) / TEMPO_RANGE),
                    Control::Sync => switch(&d.sync, v)?,
                    Control::KeyLock => switch(&d.key_lock, v)?,
                    Control::Quantize => switch(&d.quantize, v)?,
                    Control::Trim => d.trim.set_parameter(v),
                    Control::EqHigh => d.high.set_parameter(v),
                    Control::EqMid => d.mid.set_parameter(v),
                    Control::EqLow => d.low.set_parameter(v),
                    Control::Filter => d.filter.set(v),
                    Control::Volume => d.volume.set(v),
                    _ => unreachable!("handled above"),
                }
            }
        }
        Ok(())
    }

    /// Picks the beat effect by Segue's name for it.
    pub(crate) fn effect(&self, name: &str) -> Result<(), Refusal> {
        let number = EFFECTS
            .iter()
            .find(|(ours, _)| *ours == name)
            .and_then(|(_, theirs)| AVAILABLE_EFFECTS.iter().position(|e| e == theirs))
            .ok_or(Refusal::UnknownEffect)?;
        // 0 is an empty slot.
        self.fx_type.set(number as f64 + 1.0);
        Ok(())
    }
}

impl Deck {
    /// How long the loop is, in beats.
    fn loop_beats(&self) -> f64 {
        let tempo = 1.0 + self.rate.get() * TEMPO_RANGE;
        (self.loop_end.get() - self.loop_start.get()) * self.bpm.get() / tempo / 60.0
    }
}

/// The pad with this number, counting from 1.
fn pad(pads: &[ControlHandle], number: f64) -> Result<&ControlHandle, Refusal> {
    if number.fract() != 0.0 {
        return Err(Refusal::OutOfRange);
    }
    pads.get(number as usize - 1).ok_or(Refusal::OutOfRange)
}

/// Turns something on with 1 or off with 0.
fn switch(c: &ControlHandle, v: f64) -> Result<(), Refusal> {
    if v != 0.0 && v != 1.0 {
        return Err(Refusal::OutOfRange);
    }
    c.set(v);
    Ok(())
}

/// Presses and lets go. The engine counts presses, so it sees both even
/// between two steps.
fn press(c: &ControlHandle) {
    c.set(1.0);
    c.set(0.0);
}
