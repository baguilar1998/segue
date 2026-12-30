//! Each control must do what the log says it does. Live playing and replay
//! share their code, so comparing the two can't show that a knob is wired to
//! the wrong thing.

use std::sync::OnceLock;

use opendj_engine::{effect_name, Audio, Source, Track};
use segue_mixlog::{Control, Control::*, Value};
use segue_player::{demo, Player, Refusal, Tracks, STEP};

fn tracks() -> &'static (Tracks, [String; 3]) {
    static TRACKS: OnceLock<(Tracks, [String; 3])> = OnceLock::new();
    TRACKS.get_or_init(|| demo::tracks().unwrap())
}

struct Desk(Box<Player>);

impl Desk {
    fn new() -> Self {
        Desk(Player::new(48_000, tracks().0.clone()).unwrap())
    }

    /// With a track on both decks.
    fn loaded() -> Self {
        let mut desk = Self::new();
        desk.set(1, Load, tracks().1[0].as_str());
        desk.set(2, Load, tracks().1[1].as_str());
        desk
    }

    fn try_set(&mut self, deck: u8, c: Control, v: impl Into<Value>) -> Result<(), Refusal> {
        let result = self.0.apply((deck > 0).then_some(deck), c, &v.into());
        self.play(STEP);
        result
    }

    fn set(&mut self, deck: u8, c: Control, v: impl Into<Value>) {
        self.try_set(deck, c, v).unwrap();
    }

    fn play(&mut self, frames: usize) -> Vec<f32> {
        let mut sound = Vec::new();
        for _ in 0..frames.div_ceil(STEP) {
            let mut step = [0.0; STEP * 2];
            self.0.step(&mut step);
            sound.extend(step);
        }
        sound
    }

    #[track_caller]
    fn get(&self, name: &str) -> f64 {
        *self
            .0
            .state()
            .controls
            .get(name)
            .unwrap_or_else(|| panic!("the state has no {name}"))
    }

    fn seconds(&self, deck: u8) -> f64 {
        self.get(&format!("[Channel{deck}],playposition")) * 100.0
    }
}

#[test]
fn knobs_and_switches_reach_the_right_control() {
    // The move, then openDJ's control and the value it should have.
    let checks = [
        (1, Play, 1.0, "[Channel1],play", 1.0),
        (2, Play, 1.0, "[Channel2],play", 1.0),
        (1, KeyLock, 1.0, "[Channel1],keylock", 1.0),
        (1, Quantize, 1.0, "[Channel1],quantize", 1.0),
        (2, Tempo, 1.1, "[Channel2],rate", 0.2),
        (2, Tempo, 0.5, "[Channel2],rate", -1.0),
        (1, Trim, 0.25, "[Channel1],pregain", 0.5),
        (1, Volume, 0.7, "[Channel1],volume", 0.7),
        (1, Filter, 0.8, "[QuickEffectRack1_[Channel1]],super1", 0.8),
        (0, Crossfader, 0.0, "[Master],crossfader", -1.0),
        (0, Crossfader, 0.75, "[Master],crossfader", 0.5),
        (0, FxDeck, 1.0, "[EffectRack1_EffectUnit5],route", 1.0),
        (0, FxDeck, 2.0, "[EffectRack1_EffectUnit5],route", 2.0),
        (0, FxDeck, 0.0, "[EffectRack1_EffectUnit5],route", 5.0),
        (
            0,
            FxDepth,
            0.3,
            "[EffectRack1_EffectUnit5_Effect1],meta",
            0.3,
        ),
        (
            0,
            FxBeats,
            0.5,
            "[EffectRack1_EffectUnit5_Effect1],beats",
            0.5,
        ),
        (
            0,
            FxOn,
            1.0,
            "[EffectRack1_EffectUnit5_Effect1],enabled",
            1.0,
        ),
    ];
    let mut desk = Desk::loaded();
    for (deck, c, v, name, expected) in checks {
        desk.set(deck, c, v);
        let got = desk.get(name);
        assert!((got - expected).abs() < 1e-9, "{c:?} {v}: {name} is {got}");
    }
    desk.set(2, Sync, 1.0);
    assert_eq!(desk.get("[Channel2],sync_enabled"), 1.0);
}

#[test]
fn every_effect_is_the_one_it_is_called() {
    let mut desk = Desk::loaded();
    for (ours, theirs) in [
        ("echo", "Echo"),
        ("reverb", "Reverb"),
        ("trans", "Gate"),
        ("ping_pong", "Multi Tap"),
        ("flanger", "Flanger"),
        ("phaser", "Phaser"),
        ("roll", "Roll"),
        ("brake", "Brake"),
        ("noise", "Noise"),
    ] {
        desk.set(0, FxType, ours);
        let loaded = desk.get("[EffectRack1_EffectUnit5_Effect1],loaded_effect");
        assert_eq!(effect_name(loaded), theirs);
    }
}

#[test]
fn seek_goes_where_it_says() {
    let mut desk = Desk::loaded();
    desk.set(1, Seek, 30.0);
    desk.play(480);
    assert!((desk.seconds(1) - 30.0).abs() < 0.01, "{}", desk.seconds(1));
    // With the other deck playing too, when openDJ would snap to its beat.
    desk.set(2, Play, 1.0);
    desk.set(1, Play, 1.0);
    desk.set(1, Seek, 10.0);
    assert!((desk.seconds(1) - 10.0).abs() < 0.01, "{}", desk.seconds(1));
}

#[test]
fn seek_works_in_tracks_over_an_hour() {
    let seconds = 90 * 60;
    let mut tracks = Tracks::default();
    let id = tracks
        .add(Track {
            id: 0,
            artist: String::new(),
            title: "Long".into(),
            album: String::new(),
            genre: String::new(),
            rating: 0,
            bpm: 120.0,
            key: String::new(),
            duration: 0.0,
            first_beat: 0.0,
            grid: Default::default(),
            source: Source::Synth { seed: 0 },
            waveform: Default::default(),
            // A low rate keeps an hour and a half of silence small.
            audio: Some(Audio::from_frames(1000, vec![[0.0; 2]; seconds * 1000]).into()),
            cover: None,
            info: Default::default(),
        })
        .unwrap();
    let mut desk = Desk(Player::new(48_000, tracks).unwrap());
    desk.set(1, Load, id.as_str());
    desk.set(1, Seek, 1800.0);
    desk.play(480);
    let at = desk.get("[Channel1],playposition") * seconds as f64;
    assert!((at - 1800.0).abs() < 0.1, "landed at {at}");
}

#[test]
fn loop_pads_loop_the_right_length() {
    let beat = 60.0 / 124.0;
    for beats in [0.25, 0.5, 1.0, 2.0, 4.0, 8.0, 16.0, 32.0, 64.0] {
        let mut desk = Desk::loaded();
        desk.set(1, Play, 1.0);
        desk.set(1, Seek, 20.0);
        desk.set(1, Loop, beats);
        assert_eq!(
            desk.get(&format!("[Channel1],beatloop_{beats}_enabled")),
            1.0
        );
        if beats <= 4.0 {
            // It is still inside the loop after going round.
            desk.play((beats * beat * 48_000.0 * 2.5) as usize);
            let at = desk.seconds(1) - 20.0;
            assert!((-0.01..beats * beat + 0.02).contains(&at), "{beats}: {at}");
        }
        desk.set(1, Loop, 0.0);
        assert_eq!(desk.get("[Channel1],loop_enabled"), 0.0);
    }
}

#[test]
fn the_wheel_moves_the_track_and_turns_add_up() {
    let after = |turns: &[f64]| {
        let mut desk = Desk::loaded();
        desk.set(1, Seek, 20.0);
        for &t in turns {
            desk.0.apply(Some(1), Jog, &t.into()).unwrap();
        }
        desk.play(48_000);
        desk.seconds(1)
    };
    let still = after(&[]);
    assert!(after(&[200.0]) > still);
    assert!(after(&[-200.0]) < still);
    assert_eq!(after(&[120.0, 80.0]), after(&[200.0]));
}

/// One gentle filter used three times, for a steeper edge.
struct Edge(f32, [f32; 3]);

impl Edge {
    fn at(hz: f32) -> Self {
        let k = 1.0 - (-std::f32::consts::TAU * hz / 48_000.0).exp();
        Edge(k, [0.0; 3])
    }

    fn below(&mut self, mut x: f32) -> f32 {
        for low in &mut self.1 {
            *low += self.0 * (x - *low);
            x = *low;
        }
        x
    }

    fn above(&mut self, mut x: f32) -> f32 {
        for low in &mut self.1 {
            *low += self.0 * (x - *low);
            x -= *low;
        }
        x
    }
}

/// Energy below 150 Hz, from 600 to 2000 Hz, and above 6 kHz.
fn bands(sound: &[f32]) -> [f32; 3] {
    let (mut low, mut high) = (Edge::at(150.0), Edge::at(6000.0));
    let (mut from, mut to) = (Edge::at(600.0), Edge::at(2000.0));
    let mut energy = [0.0; 3];
    for frame in sound.chunks(2) {
        let x = frame[0];
        let parts = [low.below(x), to.below(from.above(x)), high.above(x)];
        for (e, p) in energy.iter_mut().zip(parts) {
            *e += p * p;
        }
    }
    energy
}

#[test]
fn each_eq_knob_cuts_its_own_band() {
    let listen = |cut: Option<Control>| {
        let mut desk = Desk::loaded();
        desk.set(0, Crossfader, 0.0);
        if let Some(c) = cut {
            desk.set(1, c, 0.0);
        }
        desk.set(1, Seek, 40.0);
        desk.set(1, Play, 1.0);
        desk.play(48_000);
        bands(&desk.play(4 * 48_000))
    };
    let flat = listen(None);
    let left = |cut| {
        let e = listen(Some(cut));
        [0, 1, 2].map(|i| e[i] / flat[i])
    };
    let (low, mid, high) = (left(EqLow), left(EqMid), left(EqHigh));
    for (i, cut) in [low, mid, high].iter().enumerate() {
        for (j, other) in [low, mid, high].iter().enumerate() {
            assert!(
                i == j || cut[i] < other[i],
                "low {low:?} mid {mid:?} high {high:?}"
            );
        }
    }
    println!("low {low:?} mid {mid:?} high {high:?}");
}

#[test]
fn loading_a_track_leaves_the_knobs_alone() {
    let mut desk = Desk::loaded();
    for (c, v) in [
        (Trim, 0.3),
        (EqLow, 0.0),
        (Filter, 0.8),
        (Tempo, 1.2),
        (Volume, 0.4),
    ] {
        desk.set(1, c, v);
    }
    let knobs = [
        "[Channel1],pregain",
        "[EqualizerRack1_[Channel1]_Effect1],parameter1",
        "[QuickEffectRack1_[Channel1]],super1",
        "[Channel1],rate",
        "[Channel1],volume",
    ];
    let before = knobs.map(|k| desk.get(k));
    desk.set(1, Load, tracks().1[2].as_str());
    assert_eq!(knobs.map(|k| desk.get(k)), before);
}

#[test]
fn impossible_moves_are_refused_and_change_nothing() {
    let mut desk = Desk::new();
    let before = desk.0.state();
    let number = |v: f64| Value::Number(v);
    for (deck, c, v, why) in [
        // These would otherwise wait and happen to the next track.
        (1, Seek, number(3.0), Refusal::EmptyDeck),
        (1, Jog, number(50.0), Refusal::EmptyDeck),
        (1, Loop, number(4.0), Refusal::EmptyDeck),
        (3, Play, number(1.0), Refusal::NoSuchDeck),
        (0, Play, number(1.0), Refusal::NeedsDeck),
        (1, Play, number(0.5), Refusal::OutOfRange),
        (1, Tempo, number(1.6), Refusal::OutOfRange),
        (1, Volume, number(-0.1), Refusal::OutOfRange),
        (1, Volume, number(f64::NAN), Refusal::OutOfRange),
        (0, FxDeck, number(1.5), Refusal::NoSuchDeck),
        (1, Load, "b3:nope".into(), Refusal::UnknownTrack),
        (1, Load, number(1.0), Refusal::OutOfRange),
        (0, FxType, "wobble".into(), Refusal::UnknownEffect),
        (1, Volume, "loud".into(), Refusal::WrongKind),
    ] {
        let got = desk.0.apply((deck > 0).then_some(deck), c, &v);
        if c == Load && v == number(1.0) {
            assert!(got.is_err());
        } else {
            assert_eq!(got, Err(why), "{c:?} {v:?}");
        }
    }
    let changed = desk.0.state().differences(&before);
    assert!(changed.is_empty(), "{changed:?}");

    let mut desk = Desk::loaded();
    assert_eq!(desk.try_set(1, Seek, 101.0), Err(Refusal::OutOfRange));
    assert_eq!(desk.try_set(1, Loop, 3.0), Err(Refusal::UnknownLoop));
}

#[test]
fn odd_sample_rates_are_refused() {
    for rate in [0, 1, 7_999, 192_001, u32::MAX] {
        assert!(Player::new(rate, Tracks::default()).is_err(), "{rate}");
    }
}
