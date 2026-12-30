use std::fmt;
use std::sync::Arc;

use opendj_engine::Track;
use segue_mixlog::Mix;

use crate::live::{play_on, Hands, Live, OnDeck, Recorded};
use crate::{Monitor, Player, Refusal, Stepper, Tracks, ENGINE, STEP};

/// Plays a saved mix again through the same engine.
pub struct Replay {
    player: Box<Player>,
    stepper: Stepper,
    mix: Mix,
    /// The track each move loads, if it is a load.
    tracks: Vec<Option<Arc<Track>>>,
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
        let tracks = mix
            .moves
            .iter()
            .map(|m| m.track.as_ref().map(|t| tracks.as_played(t)).transpose())
            .collect::<Result<_, _>>()?;
        Ok(Self {
            player: Player::new(h.sample_rate)?,
            tracks,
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
        self.render_channels(out, 2)
    }

    /// The same for a sound card, see [`crate::Live::render_channels`].
    pub fn render_channels(&mut self, out: &mut [f32], channels: usize) -> Result<(), ReplayError> {
        let Self {
            player,
            stepper,
            mix,
            tracks,
            next,
            error,
        } = self;
        stepper.fill(out, channels, |step| {
            while let Some(m) = mix.moves.get(*next).filter(|m| m.f <= player.frame()) {
                if let Err(why) = player.apply(m.deck, m.c, &m.v, tracks[*next].as_ref()) {
                    error.get_or_insert(ReplayError { n: m.n, why });
                }
                *next += 1;
            }
            player.step(step);
        });
        self.error.map_or(Ok(()), Err)
    }

    /// Runs on to this frame without playing the sound, about thirty times
    /// faster than playing it. It can only go forwards.
    pub fn skip_to(&mut self, frame: u64) -> Result<(), ReplayError> {
        let mut part = [0.0; STEP * 2];
        loop {
            let left = frame.saturating_sub(self.position()).min(STEP as u64) as usize;
            if left == 0 {
                return self.error.map_or(Ok(()), Err);
            }
            self.render(&mut part[..left * 2])?;
        }
    }

    /// The track on a deck, counting from 1.
    pub fn deck(&self, deck: u8) -> Option<OnDeck> {
        self.loads()
            .filter(|(f, d, _)| *f < self.player.frame() && *d == deck)
            .last()
            .map(|(_, _, on)| on)
    }

    /// Every track the mix loads: when, on which deck, and what.
    pub fn loads(&self) -> impl Iterator<Item = (u64, u8, OnDeck)> + '_ {
        self.mix
            .moves
            .iter()
            .zip(&self.tracks)
            .filter_map(|(m, t)| {
                let audio = m.track.as_ref()?.audio.clone();
                let track = t.clone()?;
                Some((m.f, m.deck?, OnDeck { audio, track }))
            })
    }

    /// The frame that will be heard next.
    pub fn position(&self) -> u64 {
        self.player.frame() - self.stepper.waiting() as u64
    }

    /// Stops following the mix and lets the DJ play on from here. The mix that
    /// comes back has the moves so far. The new ones carry on from it, so with
    /// them added it is a whole mix again.
    pub fn take_over(mut self, tracks: Tracks) -> (Mix, Hands, Live, Recorded) {
        let decks = [self.deck(1), self.deck(2)];
        self.mix.moves.truncate(self.next);
        self.tracks.truncate(self.next);
        let held = self.tracks.into_iter().flatten().collect();
        let (hands, live, recorded) = play_on(
            self.player,
            self.stepper,
            self.next as u64,
            tracks,
            held,
            decks,
        );
        (self.mix, hands, live, recorded)
    }

    /// Shows what the decks are doing, from any thread.
    pub fn monitor(&self) -> Monitor {
        self.player.monitor()
    }

    pub fn player(&self) -> &Player {
        &self.player
    }

    /// Whether every move has been played.
    pub fn finished(&self) -> bool {
        self.next == self.mix.moves.len()
    }
}
