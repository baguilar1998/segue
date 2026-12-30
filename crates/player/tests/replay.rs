//! A saved mix must sound exactly the same when it is played back.

use std::sync::OnceLock;

use opendj_engine::{BeatGrid, GridMarker, Track};
use segue_mixlog::{Action, Control, Mix};
use segue_player::{
    demo::{self, Script},
    proof::{compare, first_difference, play, play_from_another_thread, replay, Take},
    Replay, Tracks,
};

const USUAL: &[usize] = &[512];
/// Sizes no sound card would mix, to show they make no difference.
const AWKWARD: &[usize] = &[441, 64, 1, 1024, 333, 4096, 63, 480, 65, 2048];

fn tracks() -> &'static (Tracks, [String; 3]) {
    static TRACKS: OnceLock<(Tracks, [String; 3])> = OnceLock::new();
    TRACKS.get_or_init(|| demo::tracks().unwrap())
}

fn live() -> &'static (Take, Vec<u8>) {
    static LIVE: OnceLock<(Take, Vec<u8>)> = OnceLock::new();
    LIVE.get_or_init(|| {
        let (tracks, ids) = tracks();
        play(&demo::performance(ids), tracks, demo::SECONDS, USUAL).unwrap()
    })
}

fn loudness(sound: &[f32]) -> f32 {
    (sound.iter().map(|v| v * v).sum::<f32>() / sound.len() as f32).sqrt()
}

#[test]
fn the_mix_is_worth_testing() {
    let (take, saved) = live();
    // There is music in every five seconds of it.
    for (i, part) in take.sound.chunks(5 * 2 * 48_000).enumerate() {
        assert!(loudness(part) > 0.01, "silent from {} s", i * 5);
    }
    let mix = Mix::read(saved.as_slice()).unwrap();
    assert!(mix.moves.len() > 2000, "{} moves", mix.moves.len());
    assert_eq!(take.states.len(), 12);
}

#[test]
fn a_replay_is_identical() {
    let (take, saved) = live();
    let again = replay(saved, &tracks().0, demo::SECONDS, USUAL).unwrap();
    compare(take, &again).unwrap();
}

#[test]
fn buffer_sizes_make_no_difference() {
    let (take, saved) = live();
    let again = replay(saved, &tracks().0, demo::SECONDS, AWKWARD).unwrap();
    compare(take, &again).unwrap();
}

#[test]
fn moves_from_another_thread_replay_identically() {
    let (tracks, ids) = tracks();
    let script = demo::performance(ids);
    let (take, saved) = play_from_another_thread(&script, tracks, demo::SECONDS, AWKWARD).unwrap();
    assert_eq!(
        Mix::read(saved.as_slice()).unwrap().moves.len(),
        script.len()
    );
    let again = replay(&saved, tracks, demo::SECONDS, USUAL).unwrap();
    compare(&take, &again).unwrap();
}

/// The check has to be able to fail: leaving out any one kind of move must
/// change the sound. This also shows that every control does something.
#[test]
fn leaving_out_any_kind_of_move_is_noticed() {
    use Control::*;
    let (take, saved) = live();
    let mix = Mix::read(saved.as_slice()).unwrap();
    let all = [
        Load, Play, Seek, Jog, Loop, Tempo, Sync, KeyLock, Trim, EqHigh, EqMid, EqLow, Filter,
        Volume, Crossfader, FxType, FxDeck, FxBeats, FxDepth, FxOn, Quantize,
    ];
    let unnoticed: Vec<Control> = std::thread::scope(|s| {
        let checks: Vec<_> = all
            .into_iter()
            .map(|c| {
                let mix = &mix;
                s.spawn(move || {
                    let mut without = mix.clone();
                    without.moves.retain(|m| m.c != c);
                    assert!(without.moves.len() < mix.moves.len(), "no {c:?} in the mix");
                    for (n, m) in without.moves.iter_mut().enumerate() {
                        m.n = n as u64;
                    }
                    let mut saved = Vec::new();
                    without.write(&mut saved).unwrap();
                    match replay(&saved, &tracks().0, demo::SECONDS, USUAL) {
                        // Without its track, a deck can't seek.
                        Err(_) => c != Load,
                        Ok(again) => first_difference(&take.sound, &again.sound).is_none(),
                    }
                })
            })
            .collect();
        all.into_iter()
            .zip(checks)
            .filter_map(|(c, check)| check.join().unwrap().then_some(c))
            .collect()
    });
    assert!(unnoticed.is_empty(), "no change without {unnoticed:?}");
}

/// The smallest possible mistake, one move one step late, must be noticed.
#[test]
fn one_move_one_step_late_is_noticed() {
    let (take, saved) = live();
    let mut mix = Mix::read(saved.as_slice()).unwrap();
    let last = mix
        .moves
        .iter()
        .rposition(|m| m.c == Control::Crossfader)
        .unwrap();
    let mut next = last;
    // Moves after it on the same step have to stay behind it.
    while next < mix.moves.len() && mix.moves[next].f == mix.moves[last].f {
        next += 1;
    }
    for m in &mut mix.moves[last..next] {
        m.f += 64;
    }
    let mut late = Vec::new();
    mix.write(&mut late).unwrap();
    let again = replay(&late, &tracks().0, demo::SECONDS, USUAL).unwrap();
    assert!(first_difference(&take.sound, &again.sound).is_some());
}

/// Key lock on a deck that is dragged, slowed and spun hard.
fn rough(ids: &[String; 3]) -> Vec<(f64, Action)> {
    use Control::*;
    let mut s = Script::default();
    s.load(0.0, 1, &ids[0]);
    s.shared(0.0, Crossfader, 0.0);
    s.deck(0.0, 1, KeyLock, 1.0);
    s.deck(0.1, 1, Play, 1.0);
    s.nudge(1, (1.0, 2.0), -600.0);
    s.nudge(1, (3.0, 4.0), 900.0);
    s.sweep(Some(1), Tempo, (5.0, 6.0), (1.0, 0.5));
    s.nudge(1, (7.0, 9.0), -900.0);
    s.sweep(Some(1), Tempo, (10.0, 11.0), (0.5, 1.5));
    s.finish()
}

#[test]
fn rough_handling_with_key_lock_replays_identically() {
    let (tracks, ids) = tracks();
    let (take, saved) = play(&rough(ids), tracks, 15, USUAL).unwrap();
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| compare(&take, &replay(&saved, tracks, 15, AWKWARD).unwrap()).unwrap());
        }
    });
}

#[test]
fn a_mix_with_a_missing_track_says_which() {
    let (_, saved) = live();
    let error = replay(saved, &Tracks::default(), 1, USUAL).err().unwrap();
    assert!(error.contains("Test Track"), "{error}");
}

#[test]
fn a_mix_from_another_engine_is_refused() {
    let (_, saved) = live();
    let mut mix = Mix::read(saved.as_slice()).unwrap();
    mix.header.engine = "opendj-0.9.7".into();
    let error = Replay::new(mix, &tracks().0).err().unwrap();
    assert!(error.contains("opendj-0.9.7"), "{error}");
}

/// Correcting a track's tempo, beat grid or gain in the library must leave its
/// old mixes as they were.
#[test]
fn editing_the_library_does_not_change_old_mixes() {
    let (take, saved) = live();
    let (old, ids) = tracks();
    let mut edited = Tracks::default();
    for (i, id) in ids.iter().enumerate() {
        let mut track = Track::clone(old.get(id).unwrap());
        track.title = format!("Renamed {i}");
        track.bpm += 0.02;
        track.first_beat += 0.005;
        track.key = "Am".into();
        track.info.gain_db = Some(-3.0);
        if i == 1 {
            let at = |seconds, bpm| GridMarker { seconds, bpm };
            track.set_grid(BeatGrid::new(vec![at(0.2, 125.0), at(30.0, 127.0)]));
        }
        assert_eq!(edited.add(track).unwrap(), *id);
    }
    let again = replay(saved, &edited, demo::SECONDS, USUAL).unwrap();
    compare(take, &again).unwrap();
}
