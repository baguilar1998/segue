//! A made-up mix for testing: generated tracks, and a DJ who uses every
//! control. No real music is involved.

use opendj_engine::{synth, Source, Track};
use segue_mixlog::{Action, Control};

use crate::Tracks;

/// How long [`performance`] lasts, in seconds.
pub const SECONDS: u64 = 60;

/// Three generated tracks and their fingerprints.
pub fn tracks() -> Result<(Tracks, [String; 3]), String> {
    let mut all = Tracks::default();
    let mut add = |id: usize, title: &str, bpm: f64, seed: u64| {
        let (first_beat, duration) = (0.12, 100.0);
        all.add(Track {
            id,
            artist: "Segue".into(),
            title: title.into(),
            album: String::new(),
            genre: String::new(),
            rating: 0,
            bpm,
            key: String::new(),
            duration,
            first_beat,
            grid: Default::default(),
            source: Source::Synth { seed },
            waveform: Default::default(),
            audio: Some(synth::render_with(bpm, first_beat, duration, seed).into()),
            cover: None,
            info: Default::default(),
        })
    };
    let ids = [
        add(0, "Test Track One", 124.0, 0x51)?,
        add(1, "Test Track Two", 126.0, 0x1a2)?,
        add(2, "Test Track Three", 122.0, 0x2c7)?,
    ];
    Ok((all, ids))
}

/// Moves with the time each is made, in seconds.
#[derive(Default)]
pub struct Script(Vec<(f64, Action)>);

impl Script {
    pub fn deck(&mut self, at: f64, deck: u8, c: Control, v: f64) {
        self.0.push((at, Action::deck(deck, c, v)));
    }

    pub fn shared(&mut self, at: f64, c: Control, v: f64) {
        self.0.push((at, Action::shared(c, v)));
    }

    pub fn load(&mut self, at: f64, deck: u8, track: &str) {
        self.0.push((at, Action::deck(deck, Control::Load, track)));
    }

    pub fn effect(&mut self, at: f64, name: &str) {
        self.0.push((at, Action::shared(Control::FxType, name)));
    }

    /// Moves a knob or fader by hand: a message about every 8 ms, unevenly, as
    /// a real controller sends them.
    pub fn sweep(&mut self, deck: Option<u8>, c: Control, time: (f64, f64), value: (f64, f64)) {
        let n = ((time.1 - time.0) / 0.008).ceil().max(1.0) as usize;
        for i in 0..=n {
            let x = i as f64 / n as f64;
            let late = 0.003 * ((i * 7919) % 11) as f64 / 11.0;
            // Eases in and out, in the 16,384 steps a FLX4 fader has.
            let y = (x * x * (3.0 - 2.0 * x) * 16383.0).round() / 16383.0;
            let v = value.0 + (value.1 - value.0) * y;
            let action = match deck {
                Some(d) => Action::deck(d, c, v),
                None => Action::shared(c, v),
            };
            self.0.push((time.0 + (time.1 - time.0) * x + late, action));
        }
    }

    /// Turns the wheel: `units` in all, forwards or backwards.
    pub fn nudge(&mut self, deck: u8, time: (f64, f64), units: f64) {
        let n = ((time.1 - time.0) / 0.01).ceil() as usize;
        for i in 0..n {
            let at = time.0 + (time.1 - time.0) * i as f64 / n as f64;
            self.deck(at, deck, Control::Jog, units / n as f64);
        }
    }

    /// The moves in the order they are made.
    pub fn finish(mut self) -> Vec<(f64, Action)> {
        self.0.sort_by(|a, b| a.0.total_cmp(&b.0));
        self.0
    }
}

/// A minute of mixing that uses every control in the log.
pub fn performance(ids: &[String; 3]) -> Vec<(f64, Action)> {
    use Control::*;
    let mut s = Script::default();
    // Set up both decks.
    s.load(0.0, 1, &ids[0]);
    s.load(0.0, 2, &ids[1]);
    s.shared(0.01, Crossfader, 0.0);
    for d in [1, 2] {
        s.deck(0.01, d, KeyLock, 1.0);
        s.deck(0.01, d, Trim, 0.45);
    }
    s.effect(0.02, "echo");
    s.shared(0.02, FxDeck, 1.0);
    s.shared(0.02, FxBeats, 0.5);
    s.shared(0.02, FxDepth, 0.6);
    // Track one, on its own.
    s.deck(0.1, 1, Play, 1.0);
    s.sweep(Some(1), EqHigh, (3.0, 4.0), (0.5, 0.3));
    s.sweep(Some(1), EqMid, (4.5, 5.5), (0.5, 0.62));
    s.sweep(Some(1), EqHigh, (6.0, 7.0), (0.3, 0.5));
    // Cue track two and match it by hand, then by sync.
    s.deck(8.0, 2, Volume, 0.0);
    s.deck(8.1, 2, EqLow, 0.0);
    s.deck(8.2, 2, Seek, 7.74);
    s.sweep(Some(2), Tempo, (8.5, 9.5), (1.0, 0.9841));
    s.deck(10.0, 2, Play, 1.0);
    s.nudge(2, (11.0, 11.4), 60.0);
    s.nudge(2, (12.0, 12.4), -80.0);
    s.deck(13.0, 2, Sync, 1.0);
    // Bring it in and swap the bass.
    s.sweep(Some(2), Volume, (15.0, 19.0), (0.0, 1.0));
    s.sweep(None, Crossfader, (15.0, 20.0), (0.0, 0.5));
    s.sweep(Some(1), EqLow, (23.0, 23.3), (0.5, 0.0));
    s.sweep(Some(2), EqLow, (23.0, 23.3), (0.0, 0.5));
    // Loop track one, with an echo on it, and filter it out.
    s.deck(24.5, 1, Quantize, 1.0);
    s.deck(25.0, 1, Loop, 4.0);
    s.shared(26.0, FxOn, 1.0);
    s.sweep(None, FxDepth, (26.0, 28.0), (0.6, 0.9));
    s.sweep(Some(1), Filter, (28.0, 33.0), (0.5, 0.85));
    s.deck(31.0, 1, Loop, 0.0);
    s.sweep(None, Crossfader, (32.0, 35.0), (0.5, 1.0));
    s.shared(35.5, FxOn, 0.0);
    s.deck(37.0, 1, Play, 0.0);
    // Reverb, then trans, on track two.
    s.effect(38.0, "reverb");
    s.shared(38.0, FxDeck, 2.0);
    s.shared(38.1, FxOn, 1.0);
    s.sweep(None, FxDepth, (39.0, 41.0), (0.9, 0.4));
    s.shared(42.0, FxOn, 0.0);
    s.effect(43.0, "trans");
    s.shared(43.0, FxBeats, 0.25);
    s.shared(43.1, FxOn, 1.0);
    s.shared(46.0, FxOn, 0.0);
    // Track three on deck one, cut in.
    s.load(47.0, 1, &ids[2]);
    s.deck(47.1, 1, Filter, 0.5);
    s.deck(47.1, 1, EqLow, 0.5);
    s.deck(47.1, 1, Tempo, 1.03);
    s.sweep(Some(1), Trim, (47.2, 47.8), (0.45, 0.52));
    s.deck(50.0, 1, Play, 1.0);
    s.sweep(None, Crossfader, (50.0, 50.1), (1.0, 0.0));
    // Hot cue, jump, scratch, then stop it with CUE.
    s.deck(51.0, 1, HotCue, 1.0);
    s.deck(53.0, 1, HotCue, 1.0);
    s.deck(54.0, 1, Jump, 4.0);
    s.deck(55.0, 1, Touch, 1.0);
    s.sweep(Some(1), Scratch, (55.0, 55.3), (0.0, 4.0));
    s.sweep(Some(1), Scratch, (55.3, 55.6), (0.0, -4.0));
    s.deck(55.7, 1, Touch, 0.0);
    s.deck(58.5, 1, Cue, 1.0);
    s.deck(58.6, 1, Cue, 0.0);
    s.sweep(Some(1), Volume, (57.0, 59.5), (1.0, 0.0));
    s.finish()
}
