//! What each move means on openDJ's engine.

use opendj_control::{ControlHandle, ControlRegistry};
use opendj_engine::{
    deck_group, effect_group, effect_unit_group, eq_group, quick_effect_group, AVAILABLE_EFFECTS,
    BEAT_FX_UNIT,
};
use segue_mixlog::Control;

use crate::Refusal;

/// Segue has two decks.
pub(crate) const DECKS: usize = 2;
/// How far the tempo can move either way.
const TEMPO_RANGE: f64 = 0.5;
/// Loop lengths in beats.
const LOOP_SIZES: [f64; 9] = [0.25, 0.5, 1.0, 2.0, 4.0, 8.0, 16.0, 32.0, 64.0];

/// Segue's names for effects, and openDJ's.
const EFFECTS: [(&str, &str); 9] = [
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
    /// How long the track is, in seconds. 0 without one. openDJ's own control
    /// for this stops at an hour.
    length: f64,
    playposition: ControlHandle,
    jog: ControlHandle,
    loops: [ControlHandle; LOOP_SIZES.len()],
    loop_on: ControlHandle,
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
            let mut loops = Vec::new();
            for beats in LOOP_SIZES {
                loops.push(find(&g, &format!("beatloop_{beats}_activate"))?);
            }
            Ok(Deck {
                play: find(&g, "play")?,
                length: 0.0,
                playposition: find(&g, "playposition")?,
                jog: find(&g, "jog")?,
                loops: loops.try_into().map_err(|_| "loop sizes")?,
                loop_on: find(&g, "loop_enabled")?,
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
        for item in ["bpm_match_on_load", "sync_on_play", "key_match_on_load"] {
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
        })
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
            Control::Jog => -1e6..=1e6,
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
            _ => {
                let d = &self.decks[deck.ok_or(Refusal::NeedsDeck)?];
                // openDJ would keep these and do them to the next track.
                if d.length <= 0.0 && matches!(c, Control::Seek | Control::Jog | Control::Loop) {
                    return Err(Refusal::EmptyDeck);
                }
                match c {
                    Control::Play => switch(&d.play, v)?,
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
