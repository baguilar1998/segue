use std::sync::Arc;

use opendj_control::ControlHandle;
use opendj_engine::effect_name;

use crate::controls::{DECKS, EFFECTS, HOT_CUES, TEMPO_RANGE};

/// Where a deck is now, in track seconds, and its speed. openDJ keeps its type
/// for this private.
pub(crate) type Positions = Arc<dyn Fn(usize) -> (f64, f64) + Send + Sync>;

/// What the decks and mixer are doing, for the screen and the controller's
/// lights. Reading it never holds up the sound. Knobs use the same values as
/// the log: 0 to 1, with 0.5 at the centre.
#[derive(Clone)]
pub struct Monitor {
    pub(crate) decks: [DeckHandles; DECKS],
    pub(crate) mixer: MixerHandles,
    pub(crate) positions: Positions,
}

#[derive(Clone)]
pub(crate) struct DeckHandles {
    pub loaded: Option<ControlHandle>,
    pub play: ControlHandle,
    pub bpm: Option<ControlHandle>,
    pub rate: ControlHandle,
    pub sync: ControlHandle,
    pub key_lock: ControlHandle,
    pub quantize: ControlHandle,
    pub listen: ControlHandle,
    pub touch: ControlHandle,
    pub trim: ControlHandle,
    pub high: ControlHandle,
    pub mid: ControlHandle,
    pub low: ControlHandle,
    pub filter: ControlHandle,
    pub volume: ControlHandle,
    pub level: Option<ControlHandle>,
    pub cue: Option<ControlHandle>,
    pub loop_on: ControlHandle,
    pub loop_start: Option<ControlHandle>,
    pub loop_end: Option<ControlHandle>,
    pub hot_cues: [(Option<ControlHandle>, Option<ControlHandle>); HOT_CUES],
}

#[derive(Clone)]
pub(crate) struct MixerHandles {
    pub crossfader: ControlHandle,
    pub fx_type: ControlHandle,
    pub fx_route: ControlHandle,
    pub fx_beats: ControlHandle,
    pub fx_depth: ControlHandle,
    pub fx_on: ControlHandle,
    pub head_mix: ControlHandle,
    pub head_level: ControlHandle,
    pub level: Option<ControlHandle>,
}

/// One deck at one moment.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DeckView {
    pub loaded: bool,
    pub playing: bool,
    /// Where the deck is in its track.
    pub seconds: f64,
    /// Track seconds per second: 1 is normal speed, below 0 is backwards.
    pub speed: f64,
    /// The tempo being heard.
    pub bpm: f64,
    /// 1 is the track's own tempo.
    pub tempo: f64,
    pub sync: bool,
    pub key_lock: bool,
    pub quantize: bool,
    pub listening: bool,
    pub touched: bool,
    pub trim: f64,
    pub high: f64,
    pub mid: f64,
    pub low: f64,
    pub filter: f64,
    pub volume: f64,
    /// How loud it is before the channel fader, 0 to 1.
    pub level: f64,
    pub cue: f64,
    /// Where the loop starts and ends, in seconds, while one is on.
    pub looping: Option<(f64, f64)>,
    pub hot_cues: [Option<f64>; HOT_CUES],
}

/// The mixer at one moment.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MixerView {
    pub crossfader: f64,
    /// The beat effect by the log's name for it.
    pub fx_type: &'static str,
    /// 0 is both decks.
    pub fx_deck: u8,
    pub fx_beats: f64,
    pub fx_depth: f64,
    pub fx_on: bool,
    pub head_mix: f64,
    pub head_level: f64,
    pub level: f64,
}

/// Faders below this can't be heard.
const SILENT: f64 = 0.03;

impl MixerView {
    /// How far the crossfader is from a deck's side, counting decks from 0: 1
    /// is all the way over to the other deck.
    pub fn away(&self, deck: usize) -> f64 {
        if deck == 0 {
            self.crossfader
        } else {
            1.0 - self.crossfader
        }
    }

    /// Whether a deck can be heard, counting from 0.
    pub fn hears(&self, deck: usize, view: &DeckView) -> bool {
        view.playing && view.volume > SILENT && self.away(deck) < 1.0 - SILENT
    }
}

fn get(c: &Option<ControlHandle>) -> f64 {
    c.as_ref().map_or(0.0, ControlHandle::get)
}

impl Monitor {
    /// Looks at a deck, counting from 1. A deck that isn't there is empty.
    pub fn deck(&self, deck: u8) -> DeckView {
        let i = usize::from(deck).wrapping_sub(1);
        let Some(d) = self.decks.get(i) else {
            return DeckView::default();
        };
        let (seconds, speed) = (self.positions)(i);
        DeckView {
            loaded: get(&d.loaded) > 0.0,
            playing: d.play.get_bool(),
            seconds,
            speed,
            bpm: get(&d.bpm),
            tempo: 1.0 + d.rate.get() * TEMPO_RANGE,
            sync: d.sync.get_bool(),
            key_lock: d.key_lock.get_bool(),
            quantize: d.quantize.get_bool(),
            listening: d.listen.get_bool(),
            touched: d.touch.get_bool(),
            trim: d.trim.get_parameter(),
            high: d.high.get_parameter(),
            mid: d.mid.get_parameter(),
            low: d.low.get_parameter(),
            filter: d.filter.get(),
            volume: d.volume.get(),
            level: get(&d.level),
            cue: get(&d.cue),
            looping: d
                .loop_on
                .get_bool()
                .then(|| (get(&d.loop_start), get(&d.loop_end))),
            hot_cues: std::array::from_fn(|n| {
                let (on, at) = &d.hot_cues[n];
                (get(on) > 0.0).then(|| get(at))
            }),
        }
    }

    pub fn mixer(&self) -> MixerView {
        let m = &self.mixer;
        let loaded = effect_name(m.fx_type.get());
        MixerView {
            crossfader: (m.crossfader.get() + 1.0) / 2.0,
            fx_type: EFFECTS
                .iter()
                .find(|(_, theirs)| *theirs == loaded)
                .map_or("", |(ours, _)| ours),
            fx_deck: match m.fx_route.get() {
                r if r == 1.0 || r == 2.0 => r as u8,
                _ => 0,
            },
            fx_beats: m.fx_beats.get(),
            fx_depth: m.fx_depth.get(),
            fx_on: m.fx_on.get_bool(),
            head_mix: (m.head_mix.get() + 1.0) / 2.0,
            head_level: m.head_level.get(),
            level: get(&m.level),
        }
    }
}
