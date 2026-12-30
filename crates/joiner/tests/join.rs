//! Joins made-up mixes and compares the result with the mixes it came from.

use std::sync::atomic::AtomicBool;

use segue_joiner::{join, Joined, Take};
use segue_mixlog::{write_line, Control::*, Mix};
use segue_player::demo::{self, Script};
use segue_player::{record, DeckView, Replay, Tracks};

const RATE: u32 = 48_000;

struct Made {
    mix: Mix,
    start: u64,
    end: u64,
}

impl Made {
    fn take(&self) -> Take<'_> {
        Take {
            mix: &self.mix,
            start: self.start,
            end: self.end,
        }
    }
}

impl From<Joined> for Made {
    fn from(j: Joined) -> Self {
        Self {
            mix: j.mix,
            start: j.start,
            end: j.end,
        }
    }
}

fn frames(seconds: f64) -> u64 {
    (seconds * f64::from(RATE)) as u64
}

/// Plays a script, recorded between these seconds.
fn play(tracks: &Tracks, script: Script, from: f64, to: f64) -> Made {
    let (header, mut hands, mut live, mut recorded) = record(RATE, tracks.clone()).unwrap();
    let mut saved = Vec::new();
    write_line(&mut saved, &header).unwrap();
    let mut out = [0.0; 960];
    let mut script = script.finish().into_iter().peekable();
    for part in 0..(to * 100.0) as u32 {
        while let Some((_, action)) = script.next_if(|(at, _)| *at <= f64::from(part) / 100.0) {
            hands.send(action).unwrap();
        }
        live.render(&mut out);
        recorded.write(&mut saved).unwrap();
    }
    assert_eq!(recorded.refused(), 0, "{:?}", recorded.last_refused());
    Made {
        mix: Mix::read(saved.as_slice()).unwrap(),
        // Not on an engine step, as real ones aren't.
        start: frames(from) + 17,
        end: frames(to) - 5,
    }
}

/// From the first track on deck 1 to the second on deck 2, which plays alone
/// from 14 seconds in, 10 seconds into it, until the mix ends.
fn one_to_two(ids: &[String; 3]) -> Script {
    let mut s = Script::default();
    s.load(0.0, 1, &ids[0]);
    s.load(0.0, 2, &ids[1]);
    s.shared(0.01, Crossfader, 0.5);
    s.deck(0.02, 1, Play, 1.0);
    s.deck(0.02, 2, Volume, 0.0);
    s.deck(0.02, 2, EqLow, 0.0);
    s.deck(4.0, 2, Sync, 1.0);
    s.deck(4.1, 2, Play, 1.0);
    s.sweep(Some(2), Volume, (6.0, 9.0), (0.0, 1.0));
    s.sweep(Some(1), EqLow, (10.0, 10.2), (0.5, 0.0));
    s.sweep(Some(2), EqLow, (10.0, 10.2), (0.0, 0.5));
    s.sweep(Some(1), Volume, (11.0, 14.0), (1.0, 0.0));
    s
}

/// From the second track to the third. The second is on this deck, and plays
/// alone from 25 to 40 seconds into it.
fn two_to_three(ids: &[String; 3], deck: u8, tempo: f64) -> Script {
    let next = 3 - deck;
    let mut s = Script::default();
    s.load(0.0, deck, &ids[1]);
    s.load(0.0, next, &ids[2]);
    s.shared(0.01, Crossfader, 0.5);
    s.deck(0.02, deck, Tempo, tempo);
    s.deck(0.02, deck, EqHigh, 0.4);
    s.deck(0.03, deck, Seek, 25.0);
    s.deck(0.02, next, Volume, 0.0);
    s.deck(0.03, next, Seek, 8.0);
    s.deck(0.05, next, Cue, 1.0);
    s.deck(0.07, next, Cue, 0.0);
    s.deck(1.0, deck, Play, 1.0);
    s.deck(12.0, next, Sync, 1.0);
    s.deck(12.5, next, Play, 1.0);
    s.sweep(Some(next), Volume, (16.0, 19.0), (0.0, 1.0));
    s.sweep(Some(deck), Volume, (21.0, 24.0), (1.0, 0.0));
    s
}

/// Both decks and the sound of the last `seconds` of a mix.
fn ending(made: &Made, tracks: &Tracks, seconds: f64) -> Vec<([DeckView; 2], f64)> {
    let mut replay = Replay::new(made.mix.clone(), tracks).unwrap();
    let monitor = replay.player().exact_monitor();
    // The same distance from the end of either.
    let end = made.end.next_multiple_of(64);
    replay.skip_to(end - frames(seconds) / 6400 * 6400).unwrap();
    let mut all = Vec::new();
    let mut sound = vec![0.0; 6400 * 2];
    while replay.position() < end {
        replay.render(&mut sound).unwrap();
        let power: f32 = sound.iter().map(|v| v * v).sum();
        let loud = f64::from(power / sound.len() as f32).sqrt();
        all.push(([monitor.deck(1), monitor.deck(2)], loud));
    }
    all
}

/// Checks that the joined mix ends as the second did.
fn ends_the_same(joined: &Made, second: &Made, tracks: &Tracks, seconds: f64, swap: bool) {
    let (a, b) = (
        ending(joined, tracks, seconds),
        ending(second, tracks, seconds),
    );
    assert_eq!(a.len(), b.len());
    for (i, ((is, loud), (mut was, before))) in a.into_iter().zip(b).enumerate() {
        if swap {
            was.swap(0, 1);
        }
        for (is, was) in is.iter().zip(&was) {
            assert_eq!(is.playing, was.playing, "{i}");
            if is.playing && is.volume > 0.0 {
                let off = (is.seconds - was.seconds).abs();
                assert!(off < 0.001, "{i}: {} {}", is.seconds, was.seconds);
            }
            for (is, was) in [
                (is.tempo, was.tempo),
                (is.volume, was.volume),
                (is.low, was.low),
                (is.high, was.high),
                (is.trim, was.trim),
            ] {
                assert!((is - was).abs() < 1e-9, "{i}: {is} {was}");
            }
        }
        assert!(
            (loud - before).abs() < 0.02 + before * 0.1,
            "{i}: {loud} {before}"
        );
    }
}

/// The shared track never stops, jumps or falls silent on the way across.
fn no_seam(joined: &Joined, tracks: &Tracks, deck: u8) {
    let mut replay = Replay::new(joined.mix.clone(), tracks).unwrap();
    let monitor = replay.player().exact_monitor();
    replay.skip_to(joined.seam.0 - 6400).unwrap();
    let mut last: Option<f64> = None;
    let mut sound = [0.0; 128];
    let (mut loud, mut quiet) = (0.0f32, 0);
    while replay.position() < joined.seam.1 + 6400 {
        replay.render(&mut sound).unwrap();
        let now = monitor.deck(deck);
        let ahead = last.map_or(64.0 / 48_000.0, |l| now.seconds - l);
        assert!((0.0009..0.0018).contains(&ahead), "{ahead}");
        last = Some(now.seconds);
        let peak = sound.iter().fold(0.0f32, |a, v| a.max(v.abs()));
        loud = loud.max(peak);
        quiet = if peak < 1e-4 { quiet + 1 } else { 0 };
        assert!(quiet < 400, "half a second of silence");
    }
    assert!(loud < 1.5, "{loud}");
}

fn joined(a: &Made, b: &Made, tracks: &Tracks) -> Result<Joined, String> {
    join(a.take(), b.take(), tracks, &AtomicBool::new(false))
}

#[test]
fn mixes_join_on_the_track_they_share() {
    let (tracks, ids) = demo::tracks().unwrap();
    let a = play(&tracks, one_to_two(&ids), 1.0, 20.0);
    // The first leaves it synced to 124 BPM, and it is on the other deck here.
    let b = play(&tracks, two_to_three(&ids, 1, 124.0 / 126.0), 0.5, 30.0);
    let j = joined(&a, &b, &tracks).unwrap();
    assert_eq!(j.start, a.start);
    assert!(
        j.seam.0 > frames(14.0) && j.seam.0 < j.seam.1,
        "{:?}",
        j.seam
    );
    no_seam(&j, &tracks, 2);
    // Its own first part is untouched.
    let kept = a.mix.moves.iter().take_while(|m| m.f < j.seam.0).count();
    assert_eq!(j.mix.moves[..kept], a.mix.moves[..kept]);
    let j = Made::from(j);
    ends_the_same(&j, &b, &tracks, 25.0, true);

    // A joined mix is a mix like any other, so another can follow it.
    let mut s = Script::default();
    s.load(0.0, 2, &ids[2]);
    s.load(0.0, 1, &ids[0]);
    s.shared(0.01, Crossfader, 0.5);
    s.deck(0.02, 2, Tempo, 124.0 / 122.0);
    s.deck(0.03, 2, Seek, 40.0);
    s.deck(0.1, 2, Play, 1.0);
    s.deck(10.0, 1, Play, 1.0);
    s.deck(12.0, 2, Play, 0.0);
    let c = play(&tracks, s, 0.0, 15.0);
    let all = Made::from(joined(&j, &c, &tracks).unwrap());
    ends_the_same(&all, &c, &tracks, 10.0, true);
}

#[test]
fn tempo_is_eased_and_decks_can_stay() {
    let (tracks, ids) = demo::tracks().unwrap();
    let a = play(&tracks, one_to_two(&ids), 1.0, 20.0);
    let b = play(&tracks, two_to_three(&ids, 2, 1.0), 0.0, 30.0);
    let j = joined(&a, &b, &tracks).unwrap();
    // 1.6% at half a percent a bar is over three bars, of 1.9 seconds.
    assert!(j.seam.1 - j.seam.0 > frames(6.0), "{:?}", j.seam);
    no_seam(&j, &tracks, 2);
    ends_the_same(&Made::from(j), &b, &tracks, 25.0, false);
}

#[test]
fn a_next_track_already_playing_is_in_the_right_place() {
    let (tracks, ids) = demo::tracks().unwrap();
    let a = play(&tracks, one_to_two(&ids), 1.0, 20.0);
    let mut s = Script::default();
    s.load(0.0, 1, &ids[1]);
    s.load(0.0, 2, &ids[2]);
    s.shared(0.01, Crossfader, 0.0);
    s.deck(0.03, 1, Seek, 16.0);
    s.deck(0.03, 2, Seek, 5.0);
    s.deck(0.02, 2, Tempo, 1.02);
    // Matched by ear, unheard, from before the first can reach it.
    s.deck(0.5, 1, Play, 1.0);
    s.deck(0.9, 2, Play, 1.0);
    s.sweep(None, Crossfader, (18.0, 20.0), (0.0, 0.5));
    s.sweep(None, Crossfader, (23.0, 25.0), (0.5, 1.0));
    let b = play(&tracks, s, 0.0, 28.0);
    let j = joined(&a, &b, &tracks).unwrap();
    no_seam(&j, &tracks, 2);
    ends_the_same(&Made::from(j), &b, &tracks, 11.0, true);
}

#[test]
fn an_effect_left_on_and_a_stopped_track_are_put_right() {
    let (tracks, ids) = demo::tracks().unwrap();
    let mut s = one_to_two(&ids);
    s.effect(15.0, "echo");
    s.shared(15.1, FxDeck, 0.0);
    s.shared(15.2, FxOn, 1.0);
    s.sweep(Some(2), Filter, (15.0, 17.0), (0.5, 0.8));
    // The DJ stops the track before stopping the recording.
    s.deck(18.0, 2, Play, 0.0);
    let a = play(&tracks, s, 1.0, 20.0);
    let b = play(&tracks, two_to_three(&ids, 1, 1.0), 0.0, 30.0);
    let j = joined(&a, &b, &tracks).unwrap();
    assert!(j.seam.0 < frames(18.0));
    no_seam(&j, &tracks, 2);
    ends_the_same(&Made::from(j), &b, &tracks, 25.0, true);
}

#[test]
fn mixes_that_do_not_fit_say_why() {
    let (tracks, ids) = demo::tracks().unwrap();
    let a = play(&tracks, one_to_two(&ids), 1.0, 20.0);
    let why = |a: &Made, b: &Made| joined(a, b, &tracks).unwrap_err();
    assert_eq!(
        why(&a, &a),
        "The first mix ends with Test Track Two, but the second starts with Test Track One. \
         They need to share that track"
    );
    // The next track comes in before the first mix is done with this one.
    let mut s = Script::default();
    s.load(0.0, 1, &ids[1]);
    s.load(0.0, 2, &ids[2]);
    s.deck(0.1, 1, Play, 1.0);
    s.deck(5.0, 2, Play, 1.0);
    let early = play(&tracks, s, 0.0, 10.0);
    let told = why(&a, &early);
    assert!(
        told.starts_with("The first mix is still blending at 0:0"),
        "{told}"
    );
    // A long way to go in a short time.
    let mut s = Script::default();
    s.load(0.0, 1, &ids[1]);
    s.load(0.0, 2, &ids[2]);
    s.deck(0.02, 1, Tempo, 1.1);
    s.deck(0.1, 1, Play, 1.0);
    s.deck(16.0, 2, Play, 1.0);
    let fast = play(&tracks, s, 0.0, 20.0);
    let told = why(&a, &fast);
    assert!(told.ends_with("its tempo needs 24 to change"), "{told}");
    // Both still playing, and nothing at all.
    let cut = Made {
        mix: a.mix.clone(),
        start: a.start,
        end: frames(12.0),
    };
    assert!(why(&cut, &a).contains("both tracks still playing"));
    let none = play(&tracks, Script::default(), 0.0, 2.0);
    assert!(why(&none, &a).contains("no sound"));
    assert_eq!(
        join(a.take(), a.take(), &tracks, &AtomicBool::new(true)).unwrap_err(),
        "Stopped"
    );
}
