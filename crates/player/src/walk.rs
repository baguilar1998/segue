use std::sync::atomic::{AtomicBool, Ordering};

use segue_mixlog::Mix;

use crate::{DeckView, MixerView, Monitor, OnDeck, Replay, Tracks, STEP};

/// Goes through a saved mix step by step, about thirty times faster than it
/// sounds, to work something out about it.
pub struct Walk {
    replay: Replay,
    monitor: Monitor,
    loads: Vec<(u64, u8, OnDeck)>,
    at: u64,
    end: u64,
    begun: bool,
}

/// A mix at one moment.
#[derive(Clone, Debug)]
pub struct Moment {
    pub frame: u64,
    pub decks: [DeckView; 2],
    pub mixer: MixerView,
    /// The step that ends here, left and right by turns. The first is silent.
    pub sound: [f32; STEP * 2],
}

impl Walk {
    /// `start` and `end` are frames, counted from the start of the log.
    /// `tracks` needs every track in it.
    pub fn new(mix: &Mix, tracks: &Tracks, start: u64, end: u64) -> Result<Self, String> {
        let replay = Replay::new(mix.clone(), tracks)?;
        Ok(Self {
            monitor: replay.player().exact_monitor(),
            loads: replay.loads().collect(),
            replay,
            at: start.next_multiple_of(STEP as u64),
            end,
            begun: false,
        })
    }

    /// Every track the mix loads: when, on which deck, and what.
    pub fn loads(&self) -> &[(u64, u8, OnDeck)] {
        &self.loads
    }

    /// What is on a deck now, counting from 1, as a place in
    /// [`Walk::loads`].
    pub fn on(&self, deck: u8) -> Option<usize> {
        let before = |l: &(u64, u8, OnDeck)| l.0 < self.at && l.1 == deck;
        self.loads.iter().rposition(before)
    }

    /// The next moment, one [`STEP`] after the last, or `None` at the end.
    /// Set `stop` to give up.
    pub fn next(&mut self, stop: &AtomicBool) -> Result<Option<Moment>, String> {
        let mut sound = [0.0; STEP * 2];
        if self.begun {
            self.replay.render(&mut sound).map_err(|e| e.to_string())?;
            self.at += STEP as u64;
        }
        self.begun = true;
        while self.replay.position() < self.at {
            stopped(stop)?;
            let next = self.at.min(self.replay.position() + STEP as u64 * 1000);
            self.replay.skip_to(next).map_err(|e| e.to_string())?;
        }
        stopped(stop)?;
        Ok((self.at <= self.end).then(|| Moment {
            frame: self.at,
            decks: [self.monitor.deck(1), self.monitor.deck(2)],
            mixer: self.monitor.mixer(),
            sound,
        }))
    }
}

fn stopped(stop: &AtomicBool) -> Result<(), String> {
    if stop.load(Ordering::Relaxed) {
        return Err("Stopped".into());
    }
    Ok(())
}
