use std::collections::HashMap;

use segue_mixlog::{Action, Control, Value};
use segue_player::Monitor;

type Knob = (Option<u8>, Control);

/// Stops knobs from making the sound jump. A controller's knobs stay where the
/// DJ left them when a mix is taken over or something is moved on the screen.
/// Such a knob does nothing until it is turned to where the sound is.
#[derive(Default)]
pub struct Pickup {
    knobs: HashMap<Knob, State>,
    /// Counts times that every knob was let go.
    round: u32,
}

struct State {
    /// Where the real knob is.
    at: Option<f64>,
    /// The round it was last picked up in.
    held: Option<u32>,
}

impl Pickup {
    /// Whether a move from the controller should be made.
    pub fn allow(&mut self, action: &Action, monitor: &Monitor) -> bool {
        let Value::Number(to) = action.value else {
            return true;
        };
        let Some((now, near)) = current(action, monitor) else {
            return true;
        };
        let round = self.round;
        let knob = self.knob(action);
        let from = knob.at.replace(to);
        let crossed = from.is_some_and(|from| (from <= now) == (now <= to));
        if knob.held == Some(round) || (to - now).abs() <= near || crossed {
            knob.held = Some(round);
            return true;
        }
        false
    }

    /// Something else moved this control, so its knob has to catch up.
    pub fn let_go(&mut self, action: &Action) {
        self.knob(action).held = None;
    }

    /// The same for every knob.
    pub fn let_go_all(&mut self) {
        self.round += 1;
        for knob in self.knobs.values_mut() {
            knob.held = None;
        }
    }

    /// Lets every knob go, and forgets where they were: they may have been
    /// turned while the controller was unplugged.
    pub fn forget(&mut self) {
        self.let_go_all();
        for knob in self.knobs.values_mut() {
            knob.at = None;
        }
    }

    fn knob(&mut self, action: &Action) -> &mut State {
        let round = self.round;
        self.knobs
            .entry((action.deck, action.control))
            // At first the knobs are right and the screen is wrong.
            .or_insert(State {
                at: None,
                held: (round == 0).then_some(0),
            })
    }
}

/// Where a knob is in the sound, and how close counts as there. `None` for
/// anything that isn't a knob with a place of its own.
fn current(action: &Action, monitor: &Monitor) -> Option<(f64, f64)> {
    use Control::*;
    let near = 0.02;
    if let Some(deck) = action.deck {
        let d = monitor.deck(deck);
        return Some(match action.control {
            // Its whole range is often just a few percent.
            Tempo => (d.tempo, 0.001),
            Trim => (d.trim, near),
            EqHigh => (d.high, near),
            EqMid => (d.mid, near),
            EqLow => (d.low, near),
            Filter => (d.filter, near),
            Volume => (d.volume, near),
            _ => return None,
        });
    }
    let m = monitor.mixer();
    Some(match action.control {
        Crossfader => (m.crossfader, near),
        FxDepth => (m.fx_depth, near),
        HeadMix => (m.head_mix, near),
        HeadLevel => (m.head_level, near),
        _ => return None,
    })
}
