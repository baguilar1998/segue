use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use opendj_engine::Track;
use segue_booth::{Booth, Source};
use segue_mixes::Shelf;
use segue_mixlog::{Action, Control};
use segue_player::{demo, Tracks};

const RATE: u32 = 48_000;

struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        Self(std::env::temp_dir().join(format!("segue-booth-{}-{n}", std::process::id())))
    }

    fn shelf(&self) -> Shelf {
        Shelf::open(&self.0).unwrap()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        _ = std::fs::remove_dir_all(&self.0);
    }
}

fn files(folder: &Path, kind: &str) -> usize {
    std::fs::read_dir(folder.join(kind)).unwrap().count()
}

/// Plays this many seconds, as a sound card would.
fn hear(source: &Source, seconds: f64) -> Vec<f32> {
    let mut sound = vec![0.0; (seconds * f64::from(RATE)) as usize * 2];
    for part in sound.chunks_mut(256 * 2) {
        (source.lock().unwrap())(part, 2);
    }
    sound
}

fn track(tracks: &Tracks, id: &str) -> Track {
    Track::clone(tracks.get(id).unwrap())
}

fn same(a: &[f32], b: &[f32]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.to_bits() == b.to_bits())
}

#[test]
fn record_replay_take_over_and_replay_that() {
    let folder = Folder::new();
    let (tracks, ids) = demo::tracks().unwrap();
    let booth = Booth::open(RATE, folder.shelf()).unwrap();
    let source = booth.source();

    // Recording starts while a track is already playing.
    booth.load(1, track(&tracks, &ids[0])).unwrap();
    assert!(booth.send(Action::deck(1, Control::Play, 1.0)));
    hear(&source, 1.0);
    booth.record("First").unwrap();
    assert!(booth.record("Again").is_err());
    let mut first = hear(&source, 1.0);
    booth.load(2, track(&tracks, &ids[1])).unwrap();
    booth.send(Action::deck(2, Control::Play, 1.0));
    booth.send(Action::shared(Control::Crossfader, 0.5));
    first.extend(hear(&source, 2.0));
    assert!((booth.recording().unwrap().as_secs_f64() - 3.0).abs() < 0.01);
    let saved = booth.stop_recording().unwrap();
    assert!((saved.seconds().unwrap() - 3.0).abs() < 0.01);
    assert_eq!(saved.tracks.len(), 2);
    assert!(booth.stop_recording().is_err() && booth.recording().is_none());
    hear(&source, 0.5);

    // The replay is the same sound, from its start and from part way in.
    booth.replay(&saved, tracks.clone(), 0.0).unwrap();
    let again = hear(&source, 2.0);
    assert!(same(&again, &first[..again.len()]));
    assert!((booth.replaying().unwrap().1 - 2.0).abs() < 0.01);
    booth.replay(&saved, tracks.clone(), 1.5).unwrap();
    let later = hear(&source, 0.5);
    assert!(same(&later, &first[72_000 * 2..][..later.len()]));

    // The decks aren't the DJ's until they take over.
    assert!(!booth.send(Action::deck(1, Control::Play, 0.0)));
    assert!(booth.load(1, track(&tracks, &ids[2])).is_err());
    assert!(booth.record("No").is_err());
    let on = |deck| booth.deck(deck).map(|d| d.audio);
    assert_eq!((on(1), on(2)), (Some(ids[0].clone()), Some(ids[1].clone())));
    assert_eq!(booth.needs(&saved).unwrap().len(), 2);
    booth.take_over().unwrap();
    assert_eq!((on(1), on(2)), (Some(ids[0].clone()), Some(ids[1].clone())));
    assert!(booth.take_over().is_err() && booth.replaying().is_none());
    assert!(booth.monitor().deck(1).playing && booth.monitor().deck(2).playing);
    booth.record("Second").unwrap();
    booth.send(Action::deck(1, Control::Volume, 0.2));
    booth.load(1, track(&tracks, &ids[2])).unwrap();
    let second = hear(&source, 1.0);
    let new = booth.stop_recording().unwrap();
    assert_eq!((on(1), on(2)), (Some(ids[2].clone()), Some(ids[1].clone())));
    booth.replay(&new, tracks, 0.0).unwrap();
    let again = hear(&source, 0.9);
    assert!(same(&again, &second[..again.len()]));

    drop(booth);
    let (mixes, problems) = folder.shelf().mixes().unwrap();
    assert_eq!((mixes.len(), problems.len()), (2, 0));
    assert_eq!(files(&folder.0, "sessions"), 2);
}

#[test]
fn leaving_a_replay_finds_the_decks_as_they_were() {
    let folder = Folder::new();
    let (tracks, ids) = demo::tracks().unwrap();
    let booth = Booth::open(RATE, folder.shelf()).unwrap();
    let source = booth.source();
    booth.record("Short").unwrap();
    booth.load(1, track(&tracks, &ids[0])).unwrap();
    booth.send(Action::deck(1, Control::Play, 1.0));
    hear(&source, 1.0);
    let saved = booth.stop_recording().unwrap();
    booth.send(Action::deck(1, Control::Volume, 0.4));
    hear(&source, 1.0);
    let before = booth.monitor().deck(1);
    booth.replay(&saved, tracks, 0.0).unwrap();
    hear(&source, 0.5);
    assert!(booth.monitor().deck(1).seconds < 1.0);
    booth.stop_replay();
    let after = booth.monitor().deck(1);
    assert!((after.seconds - before.seconds).abs() < 0.15, "{after:?}");
    assert_eq!(after.volume, 0.4);
    hear(&source, 0.5);
    assert!(booth.monitor().deck(1).seconds > before.seconds + 0.4);
}

#[test]
fn closing_while_recording_saves_the_mix_and_nothing_else_is_left() {
    let folder = Folder::new();
    let booth = Booth::open(RATE, folder.shelf()).unwrap();
    booth.record("Cut short").unwrap();
    hear(&booth.source(), 0.5);
    drop(booth);
    let (mixes, _) = folder.shelf().mixes().unwrap();
    assert_eq!((mixes.len(), mixes[0].seconds()), (1, Some(0.5)));

    drop(Booth::open(RATE, folder.shelf()).unwrap());
    assert_eq!(files(&folder.0, "sessions"), 1);
}

/// The real thing has the sound card, the screen and the controller all going
/// at once.
#[test]
fn everything_at_once_still_replays_exactly() {
    let folder = Folder::new();
    let (tracks, ids) = demo::tracks().unwrap();
    let booth = Booth::open(RATE, folder.shelf()).unwrap();
    let source = booth.source();
    booth.record("Busy").unwrap();
    let sound = std::thread::scope(|s| {
        let sound = s.spawn(|| hear_slowly(&source, 1500));
        for deck in [1, 2] {
            booth
                .load(deck, track(&tracks, &ids[usize::from(deck)]))
                .unwrap();
            booth.send(Action::deck(deck, Control::Play, 1.0));
        }
        while !sound.is_finished() {
            for i in 0..50 {
                let v = f64::from(i) / 50.0;
                booth.send(Action::shared(Control::Crossfader, v));
                booth.send(Action::deck(1, Control::Jog, v - 0.5));
                booth.monitor().deck(1);
                booth.recording();
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        sound.join().unwrap()
    });
    let saved = booth.stop_recording().unwrap();
    assert_eq!(booth.problem(), None);
    booth.replay(&saved, tracks, 0.0).unwrap();
    let again = hear(&source, sound.len() as f64 / 2.0 / f64::from(RATE));
    assert!(sound.iter().any(|v| v.abs() > 0.05));
    assert!(same(&sound, &again));
}

fn hear_slowly(source: &Source, buffers: usize) -> Vec<f32> {
    let mut sound = Vec::new();
    for _ in 0..buffers {
        let mut part = [0.0; 256 * 2];
        (source.lock().unwrap())(&mut part, 2);
        sound.extend(part);
        std::thread::sleep(Duration::from_micros(700));
    }
    sound
}

#[test]
fn a_knob_in_the_wrong_place_waits_until_it_catches_up() {
    let folder = Folder::new();
    let booth = Booth::open(RATE, folder.shelf()).unwrap();
    let source = booth.source();
    let turn = |c, v| {
        let made = booth.send_from_controller(Action::deck(1, c, v));
        hear(&source, 0.01);
        made
    };
    // At first the knobs are right, wherever they are.
    assert!(turn(Control::Volume, 0.9) && turn(Control::Volume, 0.3));
    assert_eq!(booth.monitor().deck(1).volume, 0.3);

    // Moved on the screen: the fader has to come up to it.
    booth.send(Action::deck(1, Control::Volume, 0.7));
    hear(&source, 0.01);
    assert!(!turn(Control::Volume, 0.4) && !turn(Control::Volume, 0.6));
    assert_eq!(booth.monitor().deck(1).volume, 0.7);
    // It jumped past, as fast moves do.
    assert!(turn(Control::Volume, 0.8) && turn(Control::Volume, 0.1));
    // The other knobs and the buttons were never let go.
    assert!(turn(Control::EqLow, 0.0) && turn(Control::Play, 1.0));

    booth.controller_returned();
    assert!(!turn(Control::Volume, 0.5) && !turn(Control::Trim, 0.9));
    assert!(turn(Control::Volume, 0.11), "close enough");
    assert!(turn(Control::Play, 0.0));
    // A tempo a little way off is a long way off.
    assert!(!turn(Control::Tempo, 1.01));
    assert!(turn(Control::Tempo, 0.99) && turn(Control::Tempo, 1.05));
    // Sync moves the tempo and not the slider.
    assert!(turn(Control::Sync, 1.0) && turn(Control::Sync, 0.0));
    booth.send(Action::deck(1, Control::Tempo, 0.9));
    hear(&source, 0.01);
    assert!(!turn(Control::Tempo, 1.04));
}

#[test]
fn fast_turns_are_never_dropped() {
    let folder = Folder::new();
    let booth = Booth::open(RATE, folder.shelf()).unwrap();
    // The sound hasn't caught up with any of these when the next one comes.
    for i in 0..100 {
        let v = f64::from(i % 20) / 19.0;
        assert!(booth.send_from_controller(Action::shared(Control::Crossfader, v)));
    }
}
