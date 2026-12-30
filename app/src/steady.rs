//! A steady view of a deck's place.
//!
//! The engine moves in bursts, one for each buffer the sound card asks for,
//! and a frame can fall just before or just after one. Drawn as reported, a
//! waveform shakes by a pixel or two. This follows the deck's speed between
//! reports and leans towards them.

use std::time::{Duration, Instant};

/// Further off than this is a jump, not a burst.
const JUMP: f64 = 0.05;
/// How much of the difference each frame takes up.
const LEAN: f64 = 0.1;
/// After a pause this long, the last place says nothing.
const STALE: Duration = Duration::from_millis(200);

#[derive(Clone, Copy, Debug, Default)]
pub struct Steady(Option<(f64, Instant)>);

impl Steady {
    /// Where to draw a deck reported at `seconds`, moving at `speed`. A held
    /// record has no steady speed, so it is followed exactly.
    pub fn follow(&mut self, seconds: f64, speed: f64, held: bool, now: Instant) -> f64 {
        let at = match self.0 {
            Some((at, then)) if speed != 0.0 && !held => {
                let passed = now.saturating_duration_since(then);
                let guess = at + speed * passed.as_secs_f64();
                if passed > STALE || (seconds - guess).abs() > JUMP {
                    seconds
                } else {
                    guess + (seconds - guess) * LEAN
                }
            }
            _ => seconds,
        };
        self.0 = Some((at, now));
        at
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bursts_are_smoothed_out() {
        let start = Instant::now();
        let mut steady = Steady::default();
        let mut last = 0.0;
        for frame in 0..600 {
            let t = f64::from(frame) / 60.0;
            // Reports only move every 21 ms.
            let reported = (t / 0.021).floor() * 0.021;
            let at = steady.follow(reported, 1.0, false, start + Duration::from_secs_f64(t));
            if frame > 60 {
                let step = at - last;
                assert!((step - 1.0 / 60.0).abs() < 0.0025, "frame {frame}: {step}");
                assert!((at - t).abs() < 0.025);
            }
            last = at;
        }
    }

    #[test]
    fn jumps_pauses_and_held_records_are_exact() {
        let start = Instant::now();
        let ms = |n| start + Duration::from_millis(n);
        let mut steady = Steady::default();
        assert_eq!(steady.follow(10.0, 1.0, false, ms(0)), 10.0);
        assert_eq!(steady.follow(60.0, 1.0, false, ms(16)), 60.0);
        assert_eq!(steady.follow(60.03, 0.0, false, ms(32)), 60.03);
        assert_eq!(steady.follow(60.01, -0.7, true, ms(48)), 60.01);
        assert_eq!(steady.follow(60.02, 1.0, false, ms(900)), 60.02);
    }
}
