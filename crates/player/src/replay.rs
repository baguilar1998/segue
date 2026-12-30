use std::fmt;

use segue_mixlog::Mix;

use crate::{Player, Refusal, Stepper, Tracks, ENGINE, STEP};

/// Plays a saved mix again through the same engine.
pub struct Replay {
    player: Box<Player>,
    stepper: Stepper,
    mix: Mix,
    next: usize,
    error: Option<ReplayError>,
}

/// A move in a mix that could not be made again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReplayError {
    /// The move's number.
    pub n: u64,
    pub why: Refusal,
}

impl fmt::Display for ReplayError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "move {}: {}", self.n, self.why)
    }
}

impl std::error::Error for ReplayError {}

impl Replay {
    /// Gets a mix ready to play. Fails if a track is missing, or if the mix
    /// was made on an engine that may sound different.
    pub fn new(mix: Mix, tracks: &Tracks) -> Result<Self, String> {
        let h = &mix.header;
        if h.engine != ENGINE {
            return Err(format!(
                "this mix was played on {}, and this is {ENGINE}: it could sound different",
                h.engine
            ));
        }
        if h.step as usize != STEP {
            return Err(format!("this mix uses an engine step of {}", h.step));
        }
        Ok(Self {
            player: Player::new(h.sample_rate, tracks.as_played(&h.tracks)?)?,
            stepper: Stepper::default(),
            mix,
            next: 0,
            error: None,
        })
    }

    /// Fills `out`, of any length, with the next part of the mix. If a move
    /// can't be made, the sound carries on without it, and this and every
    /// later call says which was the first.
    pub fn render(&mut self, out: &mut [f32]) -> Result<(), ReplayError> {
        let Self {
            player,
            stepper,
            mix,
            next,
            error,
        } = self;
        stepper.fill(out, |step| {
            while let Some(m) = mix.moves.get(*next).filter(|m| m.f <= player.frame()) {
                if let Err(why) = player.apply(m.deck, m.c, &m.v) {
                    error.get_or_insert(ReplayError { n: m.n, why });
                }
                *next += 1;
            }
            player.step(step);
        });
        self.error.map_or(Ok(()), Err)
    }

    pub fn player(&self) -> &Player {
        &self.player
    }

    /// Whether every move has been played.
    pub fn finished(&self) -> bool {
        self.next == self.mix.moves.len()
    }
}
