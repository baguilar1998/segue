//! The controller playing the real engine, so that what it sends is what the
//! engine takes, and what the engine does is what the lights show.

use segue_controllers::{Event, Flx4};
use segue_mixlog::{Action, Control};
use segue_player::{demo, record, Hands, Live, Monitor, Recorded};

struct Desk {
    flx4: Flx4,
    hands: Hands,
    live: Live,
    recorded: Recorded,
    monitor: Monitor,
}

impl Desk {
    /// With a track on both decks.
    fn new() -> Self {
        let (tracks, ids) = demo::tracks().unwrap();
        let (_, hands, live, recorded) = record(48_000, tracks).unwrap();
        let mut desk = Self {
            flx4: Flx4::new(),
            hands,
            monitor: live.monitor(),
            live,
            recorded,
        };
        for (deck, id) in (1..).zip(&ids[..2]) {
            let load = Action::deck(deck, Control::Load, id.as_str());
            desk.hands.send(load).unwrap();
        }
        desk.play(0.1);
        desk
    }

    fn play(&mut self, seconds: f64) {
        let mut sound = vec![0.0; (seconds * 48_000.0) as usize * 2];
        self.live.render(&mut sound);
        self.recorded.write(&mut std::io::sink()).unwrap();
    }

    fn send(&mut self, bytes: [u8; 3]) {
        let decks = [self.monitor.deck(1), self.monitor.deck(2)];
        let mut out = Vec::new();
        self.flx4
            .message(&bytes, &decks, &self.monitor.mixer(), &mut out);
        for event in out {
            if let Event::Action(action) = event {
                self.hands.send(action).unwrap();
            }
        }
    }

    fn press(&mut self, status: u8, number: u8) {
        self.send([status, number, 0x7F]);
        self.play(0.02);
        self.send([status, number, 0]);
        self.play(0.02);
    }

    fn lit(&mut self, status: u8, number: u8) -> bool {
        self.flx4.refresh_lights();
        let decks = [self.monitor.deck(1), self.monitor.deck(2)];
        self.flx4
            .lights(&decks, &self.monitor.mixer())
            .contains(&[status, number, 0x7F])
    }

    /// The loop on deck 1, in beats.
    fn beats(&self) -> Option<f64> {
        let (from, to) = self.monitor.deck(1).looping?;
        Some((to - from) * 124.0 / 60.0)
    }

    #[track_caller]
    fn loops(&self, beats: f64) {
        let got = self.beats().expect("a loop");
        assert!((got - beats).abs() < 0.02, "{got} beats, not {beats}");
    }
}

#[test]
fn buttons_work_the_decks_and_the_lights_follow() {
    let mut desk = Desk::new();
    assert!(desk.lit(0x90, 0x0C), "paused at the cue point");
    for number in [0x0B, 0x54, 0x58] {
        assert!(!desk.lit(0x91, number));
        desk.press(0x91, number);
        assert!(desk.lit(0x91, number), "{number:02X} on");
        desk.press(0x91, number);
        assert!(!desk.lit(0x91, number), "{number:02X} off");
    }
    desk.press(0x99, 0x02);
    assert!(desk.lit(0x99, 0x02));
    desk.press(0x9A, 0x02);
    assert!(!desk.lit(0x99, 0x02));
}

#[test]
fn loops_start_halve_double_and_end() {
    let mut desk = Desk::new();
    // Away from its own tempo, which must not change how beats are counted.
    desk.send([0xB0, 0x00, 0]);
    desk.send([0xB0, 0x20, 0]);
    desk.press(0x90, 0x0B);
    assert!((desk.monitor.deck(1).tempo - 0.94).abs() < 1e-9);
    desk.press(0x90, 0x4D);
    desk.loops(4.0);
    assert!(desk.lit(0x97, 0x64));
    desk.press(0x90, 0x51);
    desk.loops(2.0);
    desk.press(0x90, 0x53);
    desk.press(0x90, 0x53);
    desk.loops(8.0);
    assert!(desk.lit(0x97, 0x65) && !desk.lit(0x97, 0x64));
    desk.press(0x90, 0x4D);
    assert_eq!(desk.beats(), None);
    desk.press(0x90, 0x50);
    desk.loops(8.0);
    // A loop pad again leaves it.
    desk.press(0x97, 0x65);
    assert_eq!(desk.beats(), None);
}

#[test]
fn every_effect_can_be_reached() {
    let mut desk = Desk::new();
    let first = desk.monitor.mixer().fx_type;
    let mut seen = vec![];
    for _ in 0..9 {
        desk.press(0x94, 0x63);
        seen.push(desk.monitor.mixer().fx_type);
    }
    seen.sort();
    seen.dedup();
    assert_eq!(seen.len(), 9, "{seen:?}");
    desk.press(0x94, 0x64);
    assert_ne!(desk.monitor.mixer().fx_type, first);
    let beats = desk.monitor.mixer().fx_beats;
    desk.press(0x94, 0x4A);
    assert_eq!(desk.monitor.mixer().fx_beats, beats / 2.0);
    desk.press(0x94, 0x47);
    assert!(desk.monitor.mixer().fx_on && desk.lit(0x94, 0x47));
    assert_eq!(desk.recorded.refused(), 0);
}

#[test]
fn a_full_turn_scratches_a_turn_of_a_record() {
    let mut desk = Desk::new();
    desk.press(0x90, 0x3D);
    let from = desk.monitor.deck(1).seconds;
    desk.send([0x90, 0x36, 0x7F]);
    for _ in 0..72 {
        desk.send([0xB0, 0x22, 74]);
        desk.play(0.01);
    }
    desk.play(0.5);
    let turned = desk.monitor.deck(1).seconds - from;
    // A 33 rpm record takes 1.8 s to go round.
    assert!((turned - 1.8).abs() < 0.01, "{turned}");
    desk.send([0x90, 0x36, 0]);

    // SHIFT and the wheel search as far on a paused deck as a playing one.
    for playing in [false, true] {
        if playing {
            desk.press(0x90, 0x0B);
        }
        let from = desk.monitor.deck(1).seconds;
        for _ in 0..10 {
            desk.send([0xB0, 0x29, 65]);
        }
        desk.play(2.0);
        let moved = desk.monitor.deck(1).seconds - from - if playing { 2.0 } else { 0.0 };
        assert!((moved - 7.5).abs() < 0.05, "playing {playing}: {moved}");
    }
}

#[test]
fn the_player_takes_every_move_the_controller_can_make() {
    let mut desk = Desk::new();
    let mut x = 0x9E37_79B9_7F4A_7C15u64;
    // Every sort of message, with any number and value.
    let kinds = [
        0x90, 0x91, 0x94, 0x95, 0x97, 0x98, 0x99, 0x9A, 0xB0, 0xB1, 0xB4, 0xB5, 0xB6,
    ];
    for i in 0..20_000 {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        let [a, b, c, ..] = x.to_le_bytes();
        desk.send([kinds[usize::from(a) % kinds.len()], b & 0x7F, c & 0x7F]);
        if i % 20 == 0 {
            desk.play(0.005);
        }
    }
    desk.play(1.0);
    assert_eq!(
        desk.recorded.refused(),
        0,
        "{:?}",
        desk.recorded.last_refused()
    );
}
