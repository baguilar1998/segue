//! Every control on the DDJ-FLX4, checked against the message numbers in
//! openDJ's device file. They are written out for both decks rather than
//! worked out, so that a mistake in the crate can't hide here too.

use segue_controllers::{Event, Flx4};
use segue_mixlog::{Action, Control, Control::*, Value};
use segue_player::{DeckView, MixerView};

/// Two decks as they are with a track on each, at 120 BPM.
fn decks() -> [DeckView; 2] {
    let deck = DeckView {
        loaded: true,
        seconds: 10.0,
        speed: 1.0,
        bpm: 120.0,
        tempo: 1.0,
        ..Default::default()
    };
    [deck.clone(), deck]
}

fn mixer() -> MixerView {
    MixerView {
        fx_type: "echo",
        fx_beats: 1.0,
        ..Default::default()
    }
}

/// An FLX4, and the decks and mixer it is playing.
struct Desk {
    flx4: Flx4,
    decks: [DeckView; 2],
    mixer: MixerView,
}

impl Desk {
    fn new() -> Self {
        Self {
            flx4: Flx4::new(),
            decks: decks(),
            mixer: mixer(),
        }
    }

    fn send(&mut self, bytes: &[u8]) -> Vec<Event> {
        let mut out = Vec::new();
        self.flx4.message(bytes, &self.decks, &self.mixer, &mut out);
        out
    }

    fn lights(&mut self) -> Vec<[u8; 3]> {
        self.flx4.lights(&self.decks, &self.mixer)
    }

    /// The last thing sent to a light, starting from all of them.
    fn light(&mut self, status: u8, number: u8) -> u8 {
        self.flx4.refresh_lights();
        let all = self.lights();
        let mut this = all.iter().filter(|m| m[..2] == [status, number]);
        let light = this.next().expect("a light with that number")[2];
        assert!(this.next().is_none(), "two lights share a number");
        light
    }
}

fn deck(deck: u8, c: Control, v: f64) -> Vec<Event> {
    vec![Event::Action(Action::deck(deck, c, v))]
}

fn shared(c: Control, v: impl Into<Value>) -> Vec<Event> {
    vec![Event::Action(Action::shared(c, v))]
}

const DOWN: u8 = 0x7F;
const UP: u8 = 0x00;

/// Buttons that do one thing when pressed and nothing when let go: the
/// message on each deck, then the move.
#[rustfmt::skip]
const BUTTONS: [([u8; 2], [u8; 2], Control, f64); 44] = [
    ([0x90, 0x0B], [0x91, 0x0B], Play, 1.0),
    ([0x90, 0x48], [0x91, 0x48], Seek, 0.0),
    ([0x90, 0x58], [0x91, 0x58], Sync, 1.0),
    ([0x90, 0x5C], [0x91, 0x5C], Sync, 1.0),
    ([0x90, 0x54], [0x91, 0x54], Listen, 1.0),
    ([0x90, 0x68], [0x91, 0x68], Quantize, 1.0),
    ([0x90, 0x10], [0x91, 0x10], LoopIn, 1.0),
    ([0x90, 0x11], [0x91, 0x11], LoopOut, 1.0),
    ([0x90, 0x4D], [0x91, 0x4D], Loop, 4.0),
    ([0x90, 0x50], [0x91, 0x50], Reloop, 1.0),
    ([0x90, 0x3E], [0x91, 0x3E], Jump, -32.0),
    ([0x90, 0x3D], [0x91, 0x3D], Jump, 32.0),
    ([0x97, 0x00], [0x99, 0x00], HotCue, 1.0),
    ([0x97, 0x01], [0x99, 0x01], HotCue, 2.0),
    ([0x97, 0x02], [0x99, 0x02], HotCue, 3.0),
    ([0x97, 0x03], [0x99, 0x03], HotCue, 4.0),
    ([0x97, 0x04], [0x99, 0x04], HotCue, 5.0),
    ([0x97, 0x05], [0x99, 0x05], HotCue, 6.0),
    ([0x97, 0x06], [0x99, 0x06], HotCue, 7.0),
    ([0x97, 0x07], [0x99, 0x07], HotCue, 8.0),
    ([0x98, 0x00], [0x9A, 0x00], HotCueClear, 1.0),
    ([0x98, 0x01], [0x9A, 0x01], HotCueClear, 2.0),
    ([0x98, 0x02], [0x9A, 0x02], HotCueClear, 3.0),
    ([0x98, 0x03], [0x9A, 0x03], HotCueClear, 4.0),
    ([0x98, 0x04], [0x9A, 0x04], HotCueClear, 5.0),
    ([0x98, 0x05], [0x9A, 0x05], HotCueClear, 6.0),
    ([0x98, 0x06], [0x9A, 0x06], HotCueClear, 7.0),
    ([0x98, 0x07], [0x9A, 0x07], HotCueClear, 8.0),
    ([0x97, 0x20], [0x99, 0x20], Jump, -1.0),
    ([0x97, 0x21], [0x99, 0x21], Jump, 1.0),
    ([0x97, 0x22], [0x99, 0x22], Jump, -2.0),
    ([0x97, 0x23], [0x99, 0x23], Jump, 2.0),
    ([0x97, 0x24], [0x99, 0x24], Jump, -4.0),
    ([0x97, 0x25], [0x99, 0x25], Jump, 4.0),
    ([0x97, 0x26], [0x99, 0x26], Jump, -8.0),
    ([0x97, 0x27], [0x99, 0x27], Jump, 8.0),
    ([0x97, 0x60], [0x99, 0x60], Loop, 0.25),
    ([0x97, 0x61], [0x99, 0x61], Loop, 0.5),
    ([0x97, 0x62], [0x99, 0x62], Loop, 1.0),
    ([0x97, 0x63], [0x99, 0x63], Loop, 2.0),
    ([0x97, 0x64], [0x99, 0x64], Loop, 4.0),
    ([0x97, 0x65], [0x99, 0x65], Loop, 8.0),
    ([0x97, 0x66], [0x99, 0x66], Loop, 16.0),
    ([0x97, 0x67], [0x99, 0x67], Loop, 32.0),
];

#[test]
fn every_button_does_its_move_on_its_own_deck() {
    for (one, two, control, value) in BUTTONS {
        for (n, [status, number]) in [(1, one), (2, two)] {
            let at = format!("{status:02X} {number:02X}");
            let mut desk = Desk::new();
            assert_eq!(
                desk.send(&[status, number, DOWN]),
                deck(n, control, value),
                "{at}"
            );
            assert_eq!(desk.send(&[status, number, UP]), [], "{at} let go");
            assert_eq!(desk.send(&[status - 0x10, number, 64]), [], "{at} note off");
            assert_eq!(
                desk.send(&[status, number, 1]),
                deck(n, control, value),
                "{at} pressed softly"
            );
        }
    }
}

/// Every knob and fader: the rough half, the fine half, and what it is.
#[rustfmt::skip]
const KNOBS: [([u8; 2], [u8; 2], u8, Control); 17] = [
    ([0xB0, 0x04], [0xB0, 0x24], 1, Trim),
    ([0xB1, 0x04], [0xB1, 0x24], 2, Trim),
    ([0xB0, 0x07], [0xB0, 0x27], 1, EqHigh),
    ([0xB1, 0x07], [0xB1, 0x27], 2, EqHigh),
    ([0xB0, 0x0B], [0xB0, 0x2B], 1, EqMid),
    ([0xB1, 0x0B], [0xB1, 0x2B], 2, EqMid),
    ([0xB0, 0x0F], [0xB0, 0x2F], 1, EqLow),
    ([0xB1, 0x0F], [0xB1, 0x2F], 2, EqLow),
    ([0xB6, 0x17], [0xB6, 0x37], 1, Filter),
    ([0xB6, 0x18], [0xB6, 0x38], 2, Filter),
    ([0xB0, 0x13], [0xB0, 0x33], 1, Volume),
    ([0xB1, 0x13], [0xB1, 0x33], 2, Volume),
    ([0xB6, 0x1F], [0xB6, 0x3F], 0, Crossfader),
    ([0xB6, 0x0C], [0xB6, 0x2C], 0, HeadMix),
    ([0xB6, 0x0D], [0xB6, 0x2D], 0, HeadLevel),
    ([0xB4, 0x02], [0xB4, 0x22], 0, FxDepth),
    ([0xB5, 0x02], [0xB5, 0x22], 0, FxDepth),
];

fn number(events: &[Event]) -> f64 {
    match events {
        [Event::Action(Action {
            value: Value::Number(v),
            ..
        })] => *v,
        other => panic!("not one number: {other:?}"),
    }
}

#[test]
fn every_knob_reaches_both_ends_and_the_middle_exactly() {
    for (rough, fine, n, control) in KNOBS {
        let mut desk = Desk::new();
        for (high, low, value) in [(0, 0, 0.0), (64, 0, 0.5), (127, 127, 1.0)] {
            assert_eq!(desk.send(&[rough[0], rough[1], high]), []);
            let expected = match n {
                0 => shared(control, value),
                n => deck(n, control, value),
            };
            assert_eq!(desk.send(&[fine[0], fine[1], low]), expected, "{rough:X?}");
        }
    }
}

#[test]
fn a_knob_rises_evenly_through_all_16384_places() {
    let mut desk = Desk::new();
    let mut last = -1.0;
    for place in 0..16384u16 {
        desk.send(&[0xB0, 0x13, (place >> 7) as u8]);
        let v = number(&desk.send(&[0xB0, 0x33, (place & 0x7F) as u8]));
        assert!(v > last && (v - f64::from(place) / 16383.0).abs() < 1e-4);
        last = v;
    }
    assert_eq!(last, 1.0);
}

#[test]
fn half_a_knob_message_never_makes_a_jump() {
    let mut desk = Desk::new();
    // A fine half with no rough one yet says nothing.
    assert_eq!(desk.send(&[0xB0, 0x33, 5]), []);
    // From just below a rough step to just above it.
    desk.send(&[0xB0, 0x13, 31]);
    let before = number(&desk.send(&[0xB0, 0x33, 127]));
    assert_eq!(desk.send(&[0xB0, 0x13, 32]), []);
    let after = number(&desk.send(&[0xB0, 0x33, 0]));
    assert!(after > before && after - before < 1e-4);
    // The fine half alone is enough when the rough one is the same.
    assert!(number(&desk.send(&[0xB0, 0x33, 1])) > after);
    // Two knobs' halves can mix without harm.
    desk.send(&[0xB0, 0x13, 0]);
    desk.send(&[0xB1, 0x13, 127]);
    assert_eq!(desk.send(&[0xB0, 0x33, 0]), deck(1, Volume, 0.0));
    assert_eq!(desk.send(&[0xB1, 0x33, 127]), deck(2, Volume, 1.0));
}

#[test]
fn a_knob_that_says_where_it_already_is_makes_no_move() {
    let mut desk = Desk::new();
    desk.send(&[0xB6, 0x1F, 64]);
    assert_eq!(desk.send(&[0xB6, 0x3F, 0]), shared(Crossfader, 0.5));
    desk.send(&[0xB6, 0x1F, 64]);
    assert_eq!(desk.send(&[0xB6, 0x3F, 0]), []);
    // Unless the unit has been away in between.
    desk.flx4.unplugged(&mut Vec::new());
    desk.send(&[0xB6, 0x1F, 64]);
    assert_eq!(desk.send(&[0xB6, 0x3F, 0]), shared(Crossfader, 0.5));
}

#[test]
fn down_is_faster_on_the_tempo_slider_and_shift_sync_changes_its_range() {
    for (n, d) in [(1, 0), (2, 1)] {
        let (cc, note) = (0xB0 + d, 0x90 + d);
        let mut desk = Desk::new();
        let slide = |desk: &mut Desk, high, low| {
            desk.send(&[cc, 0x00, high]);
            number(&desk.send(&[cc, 0x20, low]))
        };
        for range in [0.06, 0.10, 0.16, 0.50, 0.06] {
            // The top of the slider sends 0.
            assert_eq!(slide(&mut desk, 0, 0), 1.0 - range);
            assert_eq!(slide(&mut desk, 64, 0), 1.0);
            assert_eq!(slide(&mut desk, 127, 127), 1.0 + range);
            // The slider stays put, so the tempo goes with the range.
            let next = match range {
                0.06 => 0.10,
                0.10 => 0.16,
                0.16 => 0.50,
                _ => 0.06,
            };
            assert_eq!(
                desk.send(&[note, 0x60, DOWN]),
                deck(n, Tempo, 1.0 + next),
                "from {range}"
            );
            assert_eq!(desk.send(&[note, 0x60, UP]), []);
        }
    }
    // Before the slider has said where it is, there is no tempo to send, and
    // the other deck keeps its own range.
    let mut desk = Desk::new();
    assert_eq!(desk.send(&[0x90, 0x60, DOWN]), []);
    for (cc, tempo) in [(0xB0, 1.10), (0xB1, 1.06)] {
        desk.send(&[cc, 0x00, 127]);
        assert_eq!(number(&desk.send(&[cc, 0x20, 127])), tempo);
    }
}

#[test]
fn switches_flip_what_the_decks_say() {
    let mut desk = Desk::new();
    for d in &mut desk.decks {
        (d.playing, d.sync, d.listening, d.quantize) = (true, true, true, true);
        d.looping = Some((10.0, 12.0));
    }
    desk.mixer.fx_on = true;
    for (n, note) in [(1, 0x90), (2, 0x91)] {
        for (number, control) in [(0x0B, Play), (0x58, Sync), (0x54, Listen), (0x68, Quantize)] {
            // Twice, as nothing is remembered from the first press.
            for _ in 0..2 {
                assert_eq!(desk.send(&[note, number, DOWN]), deck(n, control, 0.0));
            }
        }
        // Holding SYNC always means on.
        assert_eq!(desk.send(&[note, 0x5C, DOWN]), deck(n, Sync, 1.0));
        assert_eq!(desk.send(&[note, 0x4D, DOWN]), deck(n, Loop, 0.0));
    }
    assert_eq!(desk.send(&[0x94, 0x47, DOWN]), shared(FxOn, 0.0));
    // Each deck answers for itself.
    desk.decks[0].playing = false;
    assert_eq!(desk.send(&[0x90, 0x0B, DOWN]), deck(1, Play, 1.0));
    assert_eq!(desk.send(&[0x91, 0x0B, DOWN]), deck(2, Play, 0.0));
}

#[test]
fn cue_and_the_wheels_top_are_held() {
    for (n, note) in [(1, 0x90), (2, 0x91)] {
        for (number, shifted, control) in [(0x0C, 0x48, Cue), (0x36, 0x67, Touch)] {
            let mut desk = Desk::new();
            assert_eq!(desk.send(&[note, number, DOWN]), deck(n, control, 1.0));
            assert_eq!(desk.send(&[note, number, UP]), deck(n, control, 0.0));
            // Let go with SHIFT down, when the release has another number.
            desk.send(&[note, number, DOWN]);
            assert_eq!(desk.send(&[note, 0x3F, DOWN]), []);
            assert_eq!(desk.send(&[note, shifted, UP]), deck(n, control, 0.0));
            assert_eq!(desk.send(&[note, number, UP]), [], "only once");
        }
        // Touching with SHIFT holds the record too.
        let mut desk = Desk::new();
        assert_eq!(desk.send(&[note, 0x67, DOWN]), deck(n, Touch, 1.0));
        assert_eq!(desk.send(&[note, 0x36, UP]), deck(n, Touch, 0.0));
    }
}

#[test]
fn unplugging_lets_go_of_what_was_held() {
    let mut desk = Desk::new();
    desk.send(&[0x91, 0x36, DOWN]);
    desk.send(&[0x90, 0x0C, DOWN]);
    let mut out = Vec::new();
    desk.flx4.unplugged(&mut out);
    assert_eq!(out, [deck(1, Cue, 0.0), deck(2, Touch, 0.0)].concat());
    out.clear();
    desk.flx4.unplugged(&mut out);
    assert_eq!(out, []);
}

#[test]
fn the_wheel_bends_scratches_and_searches() {
    let near = |got: &[Event], n: u8, c: Control, v: f64| {
        let [Event::Action(a)] = got else {
            panic!("{c:?}: {got:?}")
        };
        assert_eq!((a.deck, a.control), (Some(n), c));
        assert!((number(got) - v).abs() < 1e-9, "{c:?} {v}: {got:?}");
    };
    for (n, note, cc) in [(1, 0x90, 0xB0), (2, 0x91, 0xB1)] {
        let mut desk = Desk::new();
        // 64 is still.
        for number in [0x21, 0x22, 0x23, 0x29] {
            assert_eq!(desk.send(&[cc, number, 64]), []);
        }
        for number in [0x21, 0x23] {
            near(&desk.send(&[cc, number, 74]), n, Jog, 1.4);
            near(&desk.send(&[cc, number, 63]), n, Jog, -0.14);
        }
        // The top only scratches under a hand.
        assert_eq!(desk.send(&[cc, 0x22, 74]), []);
        desk.send(&[note, 0x36, DOWN]);
        // 720 steps are one turn.
        near(&desk.send(&[cc, 0x22, 65]), n, Scratch, 0.5);
        near(&desk.send(&[cc, 0x22, 0]), n, Scratch, -32.0);
        // A search goes as far however the deck is: a jog unit is 1 ms for a
        // held or playing deck and 18 ms for a paused one.
        near(&desk.send(&[cc, 0x29, 65]), n, Jog, 750.0);
        desk.send(&[note, 0x36, UP]);
        near(&desk.send(&[cc, 0x29, 63]), n, Jog, -750.0 / 18.0);
        desk.decks[usize::from(n) - 1].playing = true;
        near(&desk.send(&[cc, 0x29, 66]), n, Jog, 1500.0);
    }
}

#[test]
fn cue_loop_call_halves_and_doubles_the_loop() {
    let mut desk = Desk::new();
    // Nothing to halve without a loop.
    for number in [0x51, 0x53] {
        assert_eq!(desk.send(&[0x90, number, DOWN]), []);
    }
    // The length, half of it and twice it, in beats.
    for (beats, half, double) in [
        (4.0, Some(2.0), Some(8.0)),
        (0.5, Some(0.25), Some(1.0)),
        (0.25, None, Some(0.5)),
        (32.0, Some(16.0), Some(64.0)),
        (64.0, Some(32.0), None),
        // Marked by hand, a little out or an odd length.
        (4.03, Some(2.0), Some(8.0)),
        (3.0, Some(2.0), Some(8.0)),
    ] {
        // The track is at 120 BPM however fast it plays.
        for (n, note, tempo) in [(1, 0x90, 1.0), (2, 0x91, 0.9), (1, 0x90, 1.5)] {
            let view = &mut desk.decks[usize::from(n) - 1];
            (view.tempo, view.bpm) = (tempo, 120.0 * tempo);
            view.looping = Some((30.0, 30.0 + beats * 0.5));
            for (number, expected) in [(0x51, half), (0x53, double)] {
                let expected = expected.map_or(vec![], |b| deck(n, Loop, b));
                assert_eq!(desk.send(&[note, number, DOWN]), expected, "{beats}");
                assert_eq!(desk.send(&[note, number, UP]), []);
            }
        }
    }
    // A track without a tempo has no beats to count.
    desk.decks[0].bpm = 0.0;
    assert_eq!(desk.send(&[0x90, 0x51, DOWN]), []);
}

#[test]
fn beat_fx() {
    let mut desk = Desk::new();
    let names = [
        "echo",
        "reverb",
        "trans",
        "ping_pong",
        "flanger",
        "phaser",
        "roll",
        "brake",
        "noise",
    ];
    for (i, name) in names.iter().enumerate() {
        desk.mixer.fx_type = name;
        let (next, before) = (names[(i + 1) % 9], names[(i + 8) % 9]);
        assert_eq!(desk.send(&[0x94, 0x63, DOWN]), shared(FxType, next));
        assert_eq!(desk.send(&[0x94, 0x64, DOWN]), shared(FxType, before));
        assert_eq!(desk.send(&[0x94, 0x63, UP]), []);
    }
    desk.mixer.fx_type = "";
    assert_eq!(desk.send(&[0x94, 0x63, DOWN]), shared(FxType, "echo"));

    for (beats, half, double) in [
        (1.0, Some(0.5), Some(2.0)),
        (0.0625, None, Some(0.125)),
        (32.0, Some(16.0), None),
    ] {
        desk.mixer.fx_beats = beats;
        for (number, expected) in [(0x4A, half), (0x4B, double)] {
            let expected = expected.map_or(vec![], |b| shared(FxBeats, b));
            assert_eq!(desk.send(&[0x94, number, DOWN]), expected);
            assert_eq!(desk.send(&[0x94, number, UP]), []);
        }
    }
    // With SHIFT on either deck the arrows mean something Segue doesn't have.
    desk.mixer.fx_beats = 1.0;
    for shift in [0x90, 0x91] {
        desk.send(&[shift, 0x3F, DOWN]);
        assert_eq!(desk.send(&[0x94, 0x4A, DOWN]), []);
        desk.send(&[shift, 0x3F, UP]);
        assert_eq!(desk.send(&[0x94, 0x4A, DOWN]), shared(FxBeats, 0.5));
    }

    // The button is on the channel of the deck the effect is on.
    for status in [0x94, 0x95] {
        assert_eq!(desk.send(&[status, 0x47, DOWN]), shared(FxOn, 1.0));
        assert_eq!(desk.send(&[status, 0x47, UP]), []);
    }
}

#[test]
fn the_fx_channel_switch_goes_to_one_deck_or_both() {
    let mut desk = Desk::new();
    assert_eq!(desk.send(&[0x94, 0x10, DOWN]), shared(FxDeck, 1.0));
    assert_eq!(desk.send(&[0x95, 0x11, DOWN]), shared(FxDeck, 0.0));
    assert_eq!(desk.send(&[0x94, 0x10, UP]), shared(FxDeck, 2.0));
    // Straight across: off first, then on.
    assert_eq!(desk.send(&[0x95, 0x11, UP]), []);
    assert_eq!(desk.send(&[0x94, 0x10, DOWN]), shared(FxDeck, 1.0));
}

#[test]
fn browsing_and_loading() {
    let mut desk = Desk::new();
    for (value, steps) in [(1, 1), (3, 3), (127, -1), (125, -3)] {
        assert_eq!(desk.send(&[0xB6, 0x40, value]), [Event::Browse(steps)]);
    }
    assert_eq!(desk.send(&[0xB6, 0x40, 0]), []);
    for (number, event) in [
        (0x41, Event::BrowsePress),
        (0x46, Event::Load(1)),
        (0x47, Event::Load(2)),
    ] {
        assert_eq!(desk.send(&[0x96, number, DOWN]), [event]);
        assert_eq!(desk.send(&[0x96, number, UP]), []);
    }
}

#[test]
fn controls_segue_has_no_move_for_do_nothing() {
    let mut desk = Desk::new();
    let mut unused: Vec<[u8; 2]> = vec![
        [0x96, 0x42], // SHIFT + browse press
        [0x96, 0x58], // SHIFT + load
        [0x96, 0x59],
        [0x96, 0x00], // SMART CFX
        [0x96, 0x08],
        [0x96, 0x01], // SMART FADER
        [0x96, 0x09],
        [0x94, 0x43], // SHIFT + Beat FX on: let the tail ring out
        [0x95, 0x43],
        [0xB6, 0x64], // SHIFT + browse
        [0xB6, 0x08], // main level, both halves
        [0xB6, 0x28],
    ];
    for note in [0x90, 0x91] {
        // SHIFT + PLAY, and SHIFT + LOOP IN and OUT.
        unused.extend([[note, 0x0E], [note, 0x4C], [note, 0x4E]]);
        // The pad mode buttons change only the pads and the lights.
        unused.extend([0x1B, 0x1E, 0x20, 0x22, 0x69, 0x6B, 0x6D, 0x6F].map(|n| [note, n]));
    }
    for pads in [0x97, 0x98, 0x99, 0x9A] {
        // Pad FX 1, sampler, keyboard, pad FX 2, key shift.
        for mode in [0x10, 0x30, 0x40, 0x50, 0x70] {
            unused.extend((0..8).map(|n| [pads, mode + n]));
        }
    }
    // Jumps and loops have no SHIFT layer.
    for pads in [0x98, 0x9A] {
        unused.extend((0x20..0x28).chain(0x60..0x68).map(|n| [pads, n]));
    }
    for [status, number] in unused {
        for value in [DOWN, UP] {
            let got = desk.send(&[status, number, value]);
            assert_eq!(got, [], "{status:02X} {number:02X}");
        }
    }
}

#[test]
fn no_message_means_two_things_or_goes_unlisted() {
    // Every message there is, so that a number added by mistake shows up.
    let mut known: Vec<[u8; 2]> = BUTTONS.iter().flat_map(|b| [b.0, b.1]).collect();
    known.extend(KNOBS.iter().map(|k| k.1));
    known.extend([[0xB0, 0x20], [0xB1, 0x20], [0xB6, 0x40]]);
    known.extend([[0x96, 0x41], [0x96, 0x46], [0x96, 0x47]]);
    known.extend([0x10, 0x47, 0x4A, 0x4B, 0x63, 0x64].map(|n| [0x94, n]));
    known.extend([[0x95, 0x11], [0x95, 0x47]]);
    for d in 0..2 {
        known.extend([0x0C, 0x36, 0x67].map(|n| [0x90 + d, n]));
        known.extend([0x21, 0x23, 0x29].map(|n| [0xB0 + d, n]));
    }
    for status in 0x90..=0xFF {
        for number in 0..=0xFFu8 {
            let mut desk = Desk::new();
            // Give every fine half its rough one.
            desk.send(&[status, number.wrapping_sub(0x20), 1]);
            let does = !desk.send(&[status, number, 1]).is_empty();
            assert_eq!(
                does,
                known.contains(&[status, number]),
                "{status:02X} {number:02X}"
            );
        }
    }
}

#[test]
fn lights_show_the_decks() {
    for (d, note, pads) in [(0, 0x90, 0x97), (1, 0x91, 0x99)] {
        let mut desk = Desk::new();
        let mut check = |change: fn(&mut DeckView), lights: &[[u8; 2]]| {
            for &[status, number] in lights {
                desk.decks = decks();
                desk.decks[d].loaded = false;
                assert_eq!(desk.light(status, number), 0, "{status:02X} {number:02X}");
                change(&mut desk.decks[1 - d]);
                assert_eq!(desk.light(status, number), 0, "the other deck");
                change(&mut desk.decks[d]);
                assert_eq!(
                    desk.light(status, number),
                    0x7F,
                    "{status:02X} {number:02X}"
                );
            }
        };
        check(|v| v.playing = true, &[[note, 0x0B], [note, 0x47]]);
        check(|v| v.sync = true, &[[note, 0x58]]);
        check(|v| v.listening = true, &[[note, 0x54]]);
        check(
            |v| v.looping = Some((1.0, 2.0)),
            &[0x10, 0x4C, 0x11, 0x4E, 0x4D, 0x50].map(|n| [note, n]),
        );
        check(
            |v| v.hot_cues[0] = Some(3.0),
            &[[pads, 0x00], [pads + 1, 0]],
        );
        check(
            |v| v.hot_cues[7] = Some(3.0),
            &[[pads, 0x07], [pads + 1, 7]],
        );
        // A 4 beat loop is on the fifth pad.
        check(
            |v| v.looping = Some((1.0, 3.0)),
            &[[pads, 0x64], [pads + 1, 0x64]],
        );
        check(|v| v.loaded = true, &[[pads, 0x20], [0x9F, d as u8]]);
        // At the cue point, and paused.
        check(
            |v| (v.loaded, v.cue) = (true, v.seconds),
            &[[note, 0x0C], [note, 0x48]],
        );
        desk.decks = decks();
        desk.decks[d].cue = desk.decks[d].seconds;
        desk.decks[d].playing = true;
        assert_eq!(desk.light(note, 0x0C), 0, "not while playing past it");
        desk.send(&[note, 0x0C, DOWN]);
        assert_eq!(desk.light(note, 0x0C), 0x7F, "while held");
        // Only the pad of the loop's own length.
        desk.decks[d].looping = Some((1.0, 3.0));
        let lit: Vec<u8> = (0x60..0x68).filter(|&n| desk.light(pads, n) > 0).collect();
        assert_eq!(lit, [0x64]);
    }
    let mut desk = Desk::new();
    for (status, number) in [(0x94, 0x47), (0x94, 0x43), (0x95, 0x47)] {
        desk.mixer.fx_on = false;
        assert_eq!(desk.light(status, number), 0);
        desk.mixer.fx_on = true;
        assert_eq!(desk.light(status, number), 0x7F);
    }
}

#[test]
fn the_meters_follow_each_deck() {
    let mut desk = Desk::new();
    for (level, value) in [(0.0, 0), (0.5, 64), (1.0, 127), (3.0, 127), (f64::NAN, 0)] {
        desk.decks[0].level = level;
        assert_eq!(desk.light(0xB0, 0x02), value);
        assert_eq!(desk.light(0xB1, 0x02), 0);
    }
    desk.decks[1].level = 1.0;
    assert_eq!(desk.light(0xB1, 0x02), 127);
}

#[test]
fn only_the_pad_mode_in_use_is_lit() {
    const MODES: [u8; 8] = [0x1B, 0x1E, 0x20, 0x22, 0x69, 0x6B, 0x6D, 0x6F];
    for note in [0x90, 0x91] {
        let mut desk = Desk::new();
        // It starts with hot cues.
        assert_eq!(desk.light(note, 0x1B), 0x7F);
        for mode in MODES {
            desk.send(&[note, mode, DOWN]);
            desk.send(&[note, mode, UP]);
            for other in MODES {
                let lit = desk.light(note, other) > 0;
                assert_eq!(lit, other == mode);
            }
            assert_eq!(desk.light(note ^ 1, 0x1B), 0x7F, "the other deck");
        }
    }
}

#[test]
fn lights_are_sent_only_when_they_change() {
    let mut desk = Desk::new();
    let all = desk.lights();
    assert_eq!(desk.lights(), [[0; 3]; 0]);
    desk.decks[1].sync = true;
    assert_eq!(desk.lights(), [[0x91, 0x58, 0x7F]]);
    assert_eq!(desk.lights(), [[0; 3]; 0]);
    desk.decks[1].sync = false;
    assert_eq!(desk.lights(), [[0x91, 0x58, 0]]);

    desk.flx4.refresh_lights();
    assert_eq!(desk.lights(), all);
    desk.flx4.unplugged(&mut Vec::new());
    assert_eq!(desk.lights(), all, "a unit that comes back is dark");

    let off = desk.flx4.lights_off();
    assert_eq!(off.len(), all.len());
    assert!(off
        .iter()
        .zip(&all)
        .all(|(o, a)| o[..2] == a[..2] && o[2] == 0));
    // Afterwards, whatever is lit has to be lit again.
    let lit: Vec<_> = all.into_iter().filter(|m| m[2] > 0).collect();
    assert_eq!(desk.lights(), lit);
}

#[test]
fn damaged_messages_do_nothing() {
    let mut desk = Desk::new();
    desk.send(&[0xB0, 0x13, 1]);
    for bytes in [
        &[][..],
        &[0x90],
        &[0x90, 0x0B],
        &[0x90, 0x0B, DOWN, 0],
        // Only the first byte of a message can be this high.
        &[0x90, 0x0B, 0x80],
        &[0xB0, 0x33, 0xFF],
        &[0xB0, 0xB3, 1],
    ] {
        assert_eq!(desk.send(bytes), [], "{bytes:X?}");
    }
}

#[test]
fn any_bytes_at_all_are_survived() {
    let mut x = 0x2545_f491_4f6c_dd1du64;
    let mut next = move || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    };
    const KINDS: [u8; 13] = [
        0x90, 0x91, 0x94, 0x95, 0x97, 0x98, 0x99, 0x9A, 0xB0, 0xB1, 0xB4, 0xB5, 0xB6,
    ];
    let odd = [0.0, -1.0, 1e300, f64::NAN, f64::INFINITY, 0.5, 120.0];
    let mut desk = Desk::new();
    let mut events = 0;
    for _ in 0..300_000 {
        let r = next();
        let mut bytes = next().to_le_bytes();
        if r & 1 == 0 {
            // Half of them are messages the unit could send.
            bytes[0] = KINDS[usize::from(bytes[0]) % KINDS.len()];
            bytes[1] &= 0x7F;
            bytes[2] &= 0x7F;
        }
        let long = if r & 6 == 0 { (r >> 61) as usize } else { 3 };
        let mut some = || odd[(next() % 7) as usize];
        for d in &mut desk.decks {
            (d.bpm, d.tempo, d.level, d.seconds) = (some(), some(), some(), some());
            d.looping = (r & 8 == 0).then(|| (some(), some()));
        }
        desk.mixer.fx_beats = some();
        for event in desk.send(&bytes[..long]) {
            events += 1;
            if let Event::Action(Action {
                value: Value::Number(v),
                ..
            }) = event
            {
                assert!(v.is_finite(), "{bytes:X?} gave {v}");
            }
        }
        for m in desk.lights() {
            assert!(m[0] >= 0x80 && m[1] < 0x80 && m[2] < 0x80, "{m:X?}");
        }
    }
    assert!(events > 5_000, "{events}");
}
