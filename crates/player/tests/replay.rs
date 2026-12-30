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
        Volume, Crossfader, FxType, FxDeck, FxBeats, FxDepth, Quantize, Cue, HotCue, Jump, Touch,
        Scratch,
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

/// openDJ's sync treats a track as new by its place in memory, which must not
/// differ between the mix and its replay.
#[test]
fn loading_the_same_track_again_on_a_synced_deck_replays_exactly() {
    use Control::{Load, Play, Sync, Tempo};
    let (tracks, ids) = demo::tracks().unwrap();
    let (header, mut hands, mut live, mut recorded) =
        segue_player::record(48_000, tracks.clone()).unwrap();
    let mut saved = Vec::new();
    segue_mixlog::write_line(&mut saved, &header).unwrap();
    let mut sound = vec![0.0f32; 48_000 * 2 * 4];
    for (part, out) in sound.chunks_mut(48_000 * 2).enumerate() {
        let mut deck =
            |deck, c, v: segue_mixlog::Value| hands.send(Action::deck(deck, c, v)).unwrap();
        match part {
            0 => {
                deck(1, Load, ids[0].as_str().into());
                deck(2, Load, ids[1].as_str().into());
                deck(1, Play, 1.0.into());
                deck(2, Play, 1.0.into());
                deck(2, Sync, 1.0.into());
            }
            2 => {
                deck(2, Load, ids[1].as_str().into());
                deck(2, Play, 1.0.into());
            }
            // Far enough apart that sync would now pick half the tempo.
            1 => deck(1, Tempo, 1.5.into()),
            _ => {}
        }
        live.render(out);
        recorded.write(&mut saved).unwrap();
    }
    let mut replay = Replay::new(Mix::read(saved.as_slice()).unwrap(), &tracks).unwrap();
    let mut again = vec![0.0f32; sound.len()];
    replay.render(&mut again).unwrap();
    assert!(sound
        .iter()
        .zip(&again)
        .all(|(a, b)| a.to_bits() == b.to_bits()));
}

#[test]
fn hot_cues_a_track_came_with_are_in_the_mix() {
    use Control::{HotCue, Load, Play};
    let (demo, ids) = demo::tracks().unwrap();
    let mut track = Track::clone(demo.get(&ids[0]).unwrap());
    let cue = |number, seconds, end| opendj_engine::Hotcue {
        number,
        seconds,
        end,
        ..Default::default()
    };
    track.info.hotcues = vec![
        cue(2, 20.0, None),
        cue(4, 30.0, Some(32.0)),
        cue(12, 5.0, None),
    ];
    let mut tracks = Tracks::default();
    let id = tracks.add(track).unwrap();
    assert_eq!(id, ids[0]);
    let (header, mut hands, mut live, mut recorded) = segue_player::record(48_000, tracks).unwrap();
    let mut saved = Vec::new();
    segue_mixlog::write_line(&mut saved, &header).unwrap();
    for (c, v) in [
        (Load, segue_mixlog::Value::from(id.as_str())),
        (HotCue, 3.0.into()),
        (Play, 1.0.into()),
    ] {
        hands.send(Action::deck(1, c, v)).unwrap();
    }
    let mut sound = vec![0.0f32; 48_000];
    live.render(&mut sound);
    recorded.write(&mut saved).unwrap();
    // Only pad 3's is a plain hot cue on one of the eight pads.
    let cues = live.monitor().deck(1).hot_cues;
    assert_eq!(cues[2], Some(20.0));
    assert_eq!(cues.iter().flatten().count(), 1);
    assert!(live.monitor().deck(1).seconds > 20.0);

    // The replay's library has the track without them.
    let mut replay = Replay::new(Mix::read(saved.as_slice()).unwrap(), &demo).unwrap();
    let mut again = vec![0.0f32; sound.len()];
    replay.render(&mut again).unwrap();
    assert!(sound
        .iter()
        .zip(&again)
        .all(|(a, b)| a.to_bits() == b.to_bits()));
}
