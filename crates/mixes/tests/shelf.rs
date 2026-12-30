use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use segue_mixes::{Session, Shelf};
use segue_mixlog::{write_line, Action, Beats, Control, Header, Move, TrackRef, FORMAT};

/// A folder of its own for each test, deleted afterwards.
struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("segue-mixes-{}-{n}", std::process::id()));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn files(&self, kind: &str) -> usize {
        fs::read_dir(self.0.join(kind)).unwrap().count()
    }

    fn only(&self, kind: &str) -> PathBuf {
        let mut all = fs::read_dir(self.0.join(kind)).unwrap();
        all.next().unwrap().unwrap().path()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        _ = fs::remove_dir_all(&self.0);
    }
}

fn header() -> Header {
    Header {
        segue_mix: FORMAT,
        engine: "test".into(),
        sample_rate: 48_000,
        step: 64,
    }
}

fn volume(session: &mut Session, n: u64, f: u64) {
    write_line(
        session,
        &Move::new(n, f, Action::deck(1, Control::Volume, 0.5)),
    )
    .unwrap();
}

fn load(session: &mut Session, n: u64, f: u64, deck: u8, title: &str) {
    let mut m = Move::new(n, f, Action::deck(deck, Control::Load, "b3:00"));
    m.track = Some(TrackRef {
        audio: "b3:00".into(),
        title: title.into(),
        artist: "Mara Voss".into(),
        beats: Beats {
            bpm: 124.0,
            first: 0.0,
            parts: vec![],
            key: String::new(),
        },
        hot_cues: vec![],
    });
    write_line(session, &m).unwrap();
}

#[test]
fn a_mix_is_a_part_of_its_session() {
    let folder = Folder::new();
    let shelf = Shelf::open(&folder.0).unwrap();
    let mut session = shelf.begin(&header()).unwrap();
    load(&mut session, 0, 0, 1, "Replaced");
    load(&mut session, 1, 64, 1, "Night Bus");
    load(&mut session, 2, 64, 2, "Glass Floor");
    volume(&mut session, 3, 6400);
    session.start(6400, "First go").unwrap();
    assert!(session.start(6400, "Again").is_err());
    load(&mut session, 4, 64_000, 1, "Low Tide");
    load(&mut session, 5, 70_400, 1, "Glass Floor");
    let saved = session.stop(96_000 + 6400).unwrap();
    assert!(session.stop(0).is_err());
    volume(&mut session, 6, 200_000 / 64 * 64);
    session.close().unwrap();

    assert!(Shelf::open(&folder.0).is_err(), "it is open already");
    drop(shelf);
    let shelf = Shelf::open(&folder.0).unwrap();
    let (mixes, problems) = shelf.mixes().unwrap();
    assert_eq!(
        (mixes.as_slice(), problems.len()),
        ([saved.clone()].as_slice(), 0)
    );
    assert_eq!(saved.seconds(), Some(2.0));
    // In the order they came, once each, without the one replaced before.
    assert_eq!(
        saved.tracks,
        ["Night Bus", "Glass Floor", "Low Tide"].map(|t| format!("Mara Voss - {t}"))
    );
    // Everything before the start is needed, and nothing after the end.
    assert_eq!(shelf.load(&saved).unwrap().moves.len(), 6);
}

#[test]
fn a_crash_while_recording_keeps_what_was_played() {
    let folder = Folder::new();
    let shelf = Shelf::open(&folder.0).unwrap();
    let mut session = shelf.begin(&header()).unwrap();
    volume(&mut session, 0, 0);
    session.start(64, "Interrupted").unwrap();
    volume(&mut session, 1, 128);
    session.write_all(b"{\"n\":2,\"f\":1").unwrap();
    drop(session);

    // Another session, which recorded nothing, crashed too.
    drop(shelf.begin(&header()).unwrap());
    assert_eq!(folder.files("sessions"), 2);
    drop(shelf);

    let shelf = Shelf::open(&folder.0).unwrap();
    let (mixes, _) = shelf.mixes().unwrap();
    assert_eq!(mixes[0].end, Some(128 + 48_000));
    assert_eq!(shelf.load(&mixes[0]).unwrap().moves.len(), 2);
    assert_eq!(folder.files("sessions"), 1);
}

#[test]
fn logs_go_when_nothing_needs_them() {
    let folder = Folder::new();
    let shelf = Shelf::open(&folder.0).unwrap();
    shelf.begin(&header()).unwrap().close().unwrap();
    assert_eq!(folder.files("sessions"), 0);

    let mut session = shelf.begin(&header()).unwrap();
    session.start(0, "One").unwrap();
    let one = session.stop(64).unwrap();
    session.start(64, "Two").unwrap();
    let two = session.stop(128).unwrap();
    session.close().unwrap();
    assert_ne!(one.id, two.id);
    shelf.delete(&one).unwrap();
    assert_eq!((folder.files("mixes"), folder.files("sessions")), (1, 1));
    shelf.delete(&two).unwrap();
    assert_eq!((folder.files("mixes"), folder.files("sessions")), (0, 0));
}

#[test]
fn a_mix_that_cannot_be_read_protects_the_logs() {
    let folder = Folder::new();
    let shelf = Shelf::open(&folder.0).unwrap();
    let mut session = shelf.begin(&header()).unwrap();
    session.start(0, "Damaged").unwrap();
    session.stop(64).unwrap();
    session.close().unwrap();
    fs::write(folder.only("mixes"), "{ not json").unwrap();
    shelf.begin(&header()).unwrap().close().unwrap();
    drop(shelf);
    let shelf = Shelf::open(&folder.0).unwrap();
    assert_eq!(folder.files("sessions"), 2);
    let (mixes, problems) = shelf.mixes().unwrap();
    assert_eq!((mixes.len(), problems.len()), (0, 1));
}

#[test]
fn renaming_lasts() {
    let folder = Folder::new();
    let shelf = Shelf::open(&folder.0).unwrap();
    let mut session = shelf.begin(&header()).unwrap();
    session.start(0, "Untitled").unwrap();
    let mut saved = session.stop(64).unwrap();
    shelf.rename(&mut saved, "Café \"late\" 🎧").unwrap();
    assert_eq!(shelf.mixes().unwrap().0, [saved]);
    assert_eq!(folder.files("mixes"), 1);
}
