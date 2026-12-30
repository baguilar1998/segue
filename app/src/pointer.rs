//! What a mouse movement means.

/// How close to the middle a knob settles on it.
const DETENT: f64 = 0.015;

/// Where a knob or fader ends up after a drag. `moved` is how far the mouse
/// went in the control's own direction, and `travel` is the distance from one
/// end to the other. A control with a middle settles there when close.
pub fn dragged(start: f64, moved: f64, travel: f64, middle: bool) -> f64 {
    if travel <= 0.0 || !moved.is_finite() {
        return start;
    }
    let v = (start + moved / travel).clamp(0.0, 1.0);
    if middle && (v - 0.5).abs() < DETENT {
        0.5
    } else {
        v
    }
}

/// The furthest the on-screen tempo fader reaches either way. The engine and
/// a controller can go further; the fader then rests at its end.
pub const TEMPO_REACH: f64 = 0.10;

/// A tempo as a place on the fader. Down is faster, as on DJ decks.
pub fn tempo_to_fader(tempo: f64) -> f64 {
    (0.5 - (tempo - 1.0) / (2.0 * TEMPO_REACH)).clamp(0.0, 1.0)
}

pub fn fader_to_tempo(fader: f64) -> f64 {
    1.0 + (0.5 - fader.clamp(0.0, 1.0)) * 2.0 * TEMPO_REACH
}

/// A hand on a jog wheel. The middle holds the record; the rim nudges it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct JogHold {
    pub holding: bool,
    angle: f64,
}

/// Rim units for each degree, about what a controller's wheel sends.
const NUDGE: f64 = 2.0;

impl JogHold {
    /// Places are measured from the wheel's centre, where 1 is its edge.
    /// Outside the wheel is nothing.
    pub fn press(x: f64, y: f64) -> Option<Self> {
        let r = x.hypot(y);
        (r <= 1.0).then(|| Self {
            holding: r < 0.66,
            angle: angle(x, y),
        })
    }

    /// The turn since the last call: degrees while holding, otherwise units.
    pub fn turn(&mut self, x: f64, y: f64) -> f64 {
        // Next to the centre a tiny movement would be a huge turn.
        if x.hypot(y) < 0.08 {
            return 0.0;
        }
        let now = angle(x, y);
        let mut by = now - self.angle;
        if by > 180.0 {
            by -= 360.0;
        } else if by < -180.0 {
            by += 360.0;
        }
        self.angle = now;
        if self.holding {
            by
        } else {
            by * NUDGE
        }
    }
}

/// Clockwise from the right, as the screen's y points down.
fn angle(x: f64, y: f64) -> f64 {
    y.atan2(x).to_degrees()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drag_moves_by_its_share_of_the_travel() {
        assert_eq!(dragged(0.25, 50.0, 200.0, false), 0.5);
        assert_eq!(dragged(0.25, -100.0, 200.0, false), 0.0);
        assert_eq!(dragged(0.9, 100.0, 200.0, false), 1.0);
        assert_eq!(dragged(0.4, 10.0, 0.0, false), 0.4);
        assert_eq!(dragged(0.4, f64::NAN, 100.0, false), 0.4);
    }

    #[test]
    fn a_middle_holds_only_close_by() {
        assert_eq!(dragged(0.4, 11.0, 100.0, true), 0.5);
        assert_eq!(dragged(0.4, 11.0, 100.0, false), 0.51);
        assert!((dragged(0.4, 13.0, 100.0, true) - 0.53).abs() < 1e-9);
    }

    #[test]
    fn the_tempo_fader_runs_down_for_faster() {
        assert_eq!(tempo_to_fader(1.0), 0.5);
        assert_eq!(tempo_to_fader(1.10), 0.0);
        assert_eq!(tempo_to_fader(1.5), 0.0);
        assert_eq!(tempo_to_fader(0.5), 1.0);
        for t in [0.92, 0.99, 1.0, 1.043] {
            assert!((fader_to_tempo(tempo_to_fader(t)) - t).abs() < 1e-12);
        }
    }

    #[test]
    fn the_jog_holds_inside_and_nudges_at_the_rim() {
        assert!(JogHold::press(0.3, 0.3).unwrap().holding);
        assert!(!JogHold::press(0.0, 0.9).unwrap().holding);
        assert_eq!(JogHold::press(0.8, 0.8), None);

        let mut hold = JogHold::press(0.5, 0.0).unwrap();
        assert!((hold.turn(0.0, 0.5) - 90.0).abs() < 1e-9);
        assert!((hold.turn(0.5, 0.0) + 90.0).abs() < 1e-9);
        assert_eq!(hold.turn(0.01, 0.01), 0.0);
    }

    #[test]
    fn a_turn_past_the_back_goes_the_short_way() {
        let at = |deg: f64| (0.5 * deg.to_radians().cos(), 0.5 * deg.to_radians().sin());
        let (x, y) = at(179.0);
        let mut hold = JogHold::press(x, y).unwrap();
        let (x, y) = at(181.0);
        assert!((hold.turn(x, y) - 2.0).abs() < 1e-9);
    }
}
