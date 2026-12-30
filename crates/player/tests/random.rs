//! Mixes no one would play, made at random, to look for a move or a moment
//! that doesn't replay exactly.
//!
//! `SEEDS=400 cargo test --release --test random` tries more of them.

use std::sync::atomic::{AtomicU64, Ordering};

use opendj_engine::{synth, Audio, BeatGrid, GridMarker, Source, Track};
use segue_mixlog::{write_line, Action, Control::*, Mix};
use segue_player::{proof::first_difference, record, Replay, State, Tracks};

struct Dice(u64);

impl Dice {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }

    fn between(&mut self, a: f64, b: f64) -> f64 {
        a + (b - a) * self.unit()
    }

    fn below(&mut self, n: usize) -> usize {
        ((self.next() >> 20) % n as u64) as usize
    }

    fn pick<T: Copy>(&mut self, from: &[T]) -> T {
        from[self.below(from.len())]
    }
}

fn library(dice: &mut Dice) -> (Tracks, Vec<String>) {
    let mut tracks = Tracks::default();
    let ids = (0..4)
        .map(|id| {
            let bpm = dice.between(80.0, 175.0);
            let sound = synth::render_with(bpm, 0.1, dice.pick(&[3.0, 6.0, 20.0]), dice.next());
            // The same sound at another rate, so the engine has to resample.
            let rate = dice.pick(&[22_050, 44_100, 48_000, 96_000]);
            let frames = (0..sound.len()).map(|i| sound.frame(i)).collect();
            let mut track = Track {
                id,
                artist: "Random".into(),
                title: format!("Track {id}"),
                album: String::new(),
                genre: String::new(),
                rating: 0,
                bpm,
                key: dice.pick(&["", "Am", "8A", "C"]).into(),
                duration: 0.0,
                first_beat: 0.1,
                grid: Default::default(),
                source: Source::Synth { seed: 1 },
                waveform: Default::default(),
                audio: Some(Audio::from_frames(rate, frames).into()),
                cover: None,
                info: Default::default(),
            };
            if dice.below(3) == 0 {
                // A tempo that changes half way.
                let at = |seconds, bpm| GridMarker { seconds, bpm };
                track.set_grid(BeatGrid::new(vec![at(0.1, bpm), at(3.0, bpm * 1.04)]));
            }
            tracks.add(track).unwrap()
        })
        .collect();
    (tracks, ids)
}

fn action(dice: &mut Dice, ids: &[String]) -> Action {
    let deck = 1 + dice.below(2) as u8;
    let on = f64::from(u8::from(dice.below(4) > 0));
    let knob = match dice.below(10) {
        0 => dice.pick(&[0.0, 1.0, 1e-310, -0.0]),
        _ => dice.unit(),
    };
    let jog = match dice.below(10) {
        0 => dice.pick(&[1e6, -1e6, 1e-310]),
        _ => dice.between(-60.0, 60.0),
    };
    let sizes = [0.0, 0.25, 0.5, 1.0, 2.0, 4.0, 8.0, 16.0, 32.0, 64.0];
    let effects = [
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
    match dice.below(36) {
        0 => Action::deck(deck, Load, ids[dice.below(ids.len())].as_str()),
        1..=4 => Action::deck(deck, Play, on),
        5 => Action::deck(deck, Seek, dice.between(-1.0, 25.0)),
        6 | 7 => Action::deck(deck, Jog, jog),
        8 | 9 => Action::deck(deck, Loop, dice.pick(&sizes)),
        10 => Action::deck(deck, Tempo, dice.between(0.45, 1.55)),
        11 => Action::deck(deck, Sync, on),
        12 => Action::deck(deck, KeyLock, on),
        13 => Action::deck(deck, Trim, knob),
        14 => Action::deck(deck, EqHigh, knob),
        15 => Action::deck(deck, EqMid, knob),
        16 => Action::deck(deck, EqLow, knob),
        17 => Action::deck(deck, Filter, knob),
        18 => Action::deck(deck, Volume, knob),
        19 => Action::shared(Crossfader, knob),
        20 => Action::shared(FxType, dice.pick(&effects)),
        21 => Action::shared(FxDeck, dice.pick(&[0.0, 1.0, 2.0])),
        22 => Action::shared(FxBeats, dice.pick(&sizes[1..9])),
        23 => Action::shared(FxDepth, knob),
        24 => Action::deck(deck, Quantize, on),
        25 => Action::deck(deck, Cue, on),
        26 => Action::deck(deck, HotCue, 1.0 + dice.below(8) as f64),
        27 => Action::deck(deck, HotCueClear, 1.0 + dice.below(8) as f64),
        28 => Action::deck(deck, Jump, dice.pick(&[-8.0, -1.0, 0.5, 4.0])),
        29 => Action::deck(deck, Touch, f64::from(u8::from(dice.below(2) > 0))),
        30 => Action::deck(deck, Scratch, dice.between(-90.0, 90.0)),
        31 => Action::deck(deck, Listen, on),
        32 => Action::deck(deck, LoopIn, 1.0),
        33 => Action::deck(deck, LoopOut, 1.0),
        34 => Action::deck(deck, Reloop, 1.0),
        _ => Action::shared(FxOn, on),
    }
}

/// Renders in random amounts, looking at the engine ten times a second.
fn run(
    dice: &mut Dice,
    frames: usize,
    mut render: impl FnMut(&mut Dice, &mut [f32]) -> Option<State>,
) -> (Vec<f32>, Vec<State>) {
    let mut sound = vec![0.0; frames * 2];
    let (mut states, mut at) = (Vec::new(), 0);
    while at < frames {
        let n = (1 + dice.below(2000))
            .min(frames - at)
            .min(4800 - at % 4800);
        let state = render(dice, &mut sound[at * 2..(at + n) * 2]);
        at += n;
        if at.is_multiple_of(4800) {
            states.extend(state);
        }
    }
    (sound, states)
}

/// Plays one random mix, replays it on another thread, and returns how many
/// moves it had.
fn try_seed(seed: u64) -> Result<usize, String> {
    let mut dice = Dice(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    let (tracks, ids) = library(&mut dice);
    let rate = dice.pick(&[32_000, 44_100, 48_000, 96_000]);
    let frames = 6 * rate as usize;
    let busy = dice.pick(&[0.05, 0.25, 0.5, 0.8]);

    let (header, mut hands, mut live, mut recorded) = record(rate, tracks.clone())?;
    let mut saved = Vec::new();
    write_line(&mut saved, &header).unwrap();
    for deck in [1, 2] {
        let id = ids[usize::from(deck)].as_str();
        hands.send(Action::deck(deck, Load, id)).unwrap();
        hands.send(Action::deck(deck, Play, 1.0)).unwrap();
    }
    let (sound, states) = run(&mut dice, frames, |dice, out| {
        while dice.unit() < busy {
            hands.send(action(dice, &ids)).unwrap();
        }
        live.render(out);
        recorded.write(&mut saved).unwrap();
        Some(live.player().state())
    });

    let mix = Mix::read(saved.as_slice()).map_err(|e| e.to_string())?;
    let moves = mix.moves.len();
    let (again, then) = std::thread::scope(|s| {
        s.spawn(|| {
            let mut replay = Replay::new(mix, &tracks)?;
            Ok::<_, String>(run(&mut dice, frames, |_, out| {
                replay.render(out).unwrap();
                Some(replay.player().state())
            }))
        })
        .join()
        .map_err(|_| "the replay panicked")?
    })?;
    if let Some(f) = first_difference(&sound, &again) {
        return Err(format!("the sound differs from frame {f}"));
    }
    for (a, b) in states.iter().zip(&then) {
        let d = a.differences(b);
        if !d.is_empty() {
            return Err(format!("frame {}: {:?}", a.frame, &d[..d.len().min(4)]));
        }
    }
    if !sound.iter().any(|v| v.abs() > 0.001) {
        return Err("it was silent, so it proves nothing".into());
    }
    Ok(moves)
}

#[test]
fn random_mixes_replay_identically() {
    let seeds = std::env::var("SEEDS").map_or(24, |s| s.parse().unwrap());
    let next = AtomicU64::new(1);
    let moves = AtomicU64::new(0);
    let failures = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| loop {
                let seed = next.fetch_add(1, Ordering::Relaxed);
                if seed > seeds {
                    break;
                }
                match try_seed(seed) {
                    Ok(n) => _ = moves.fetch_add(n as u64, Ordering::Relaxed),
                    Err(e) => failures.lock().unwrap().push(format!("seed {seed}: {e}")),
                }
            });
        }
    });
    let failures = failures.into_inner().unwrap();
    assert!(failures.is_empty(), "{failures:#?}");
    println!("{seeds} mixes, {} moves", moves.into_inner());
}
