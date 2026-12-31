//! The library against real files: sounds made here, in a temporary folder.

use std::collections::BTreeMap;
use std::f64::consts::TAU;
use std::fs::{self, File};
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime};

use lofty::config::WriteOptions;
use lofty::prelude::*;
use lofty::tag::{Tag, TagType};
use opendj_engine::Track;
use rusqlite::Connection;
use segue_library::{
    measured_sections, Column, Entry, Error, Library, Section, Sort, Summary, HOT_CUES,
};
use segue_player::{fingerprint, wav};
use tempfile::TempDir;

const RATE: u32 = 44_100;

/// A folder of music and a library, both temporary.
struct Setup {
    dir: TempDir,
    lib: Library,
}

impl Setup {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("music")).unwrap();
        let lib = Library::open(&dir.path().join("library")).unwrap();
        lib.add_folder(&dir.path().join("music")).unwrap();
        Self { dir, lib }
    }

    /// A path in the music folder.
    fn at(&self, name: &str) -> PathBuf {
        let path = self.dir.path().join("music").join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        path
    }

    fn scan(&self) -> Summary {
        self.lib.scan(|_| {}, &AtomicBool::new(false)).unwrap()
    }

    fn all(&self) -> Vec<Entry> {
        self.lib.tracks("", Sort::default()).unwrap()
    }

    fn titles(&self, search: &str, by: Column, descending: bool) -> Vec<String> {
        let found = self.lib.tracks(search, Sort { by, descending }).unwrap();
        found.into_iter().map(|e| e.title).collect()
    }

    fn named(&self, title: &str) -> Entry {
        let all = self.all();
        let found = all.iter().find(|e| e.title == title);
        found
            .unwrap_or_else(|| panic!("no {title} in {all:?}"))
            .clone()
    }

    /// The database, behind the library's back.
    fn database(&self) -> Connection {
        Connection::open(self.dir.path().join("library/library.db")).unwrap()
    }
}

fn save(path: &Path, sound: &[f32]) {
    let mut out = BufWriter::new(File::create(path).unwrap());
    wav::write(&mut out, RATE, sound).unwrap();
}

/// A kick on every beat, the first of four louder, from 0.1 s in.
fn clicks(path: &Path, bpm: f64, seconds: f64) {
    let sound: Vec<f32> = (0..(seconds * f64::from(RATE)) as usize)
        .flat_map(|i| {
            let beat = (i as f64 / f64::from(RATE) - 0.1) * bpm / 60.0;
            let t = beat.rem_euclid(1.0) * 60.0 / bpm;
            let loud = if beat.floor() as i64 % 4 == 0 {
                0.9
            } else {
                0.6
            };
            let on = f64::from(u8::from(beat >= 0.0));
            [(on * loud * (-t * 30.0).exp() * (TAU * 60.0 * t).sin()) as f32; 2]
        })
        .collect();
    save(path, &sound);
}

/// Two seconds of one note: quick to make, and different for each `hz`.
fn tone(path: &Path, hz: f64) {
    let sound: Vec<f32> = (0..RATE * 2)
        .flat_map(|i| [(0.5 * (TAU * hz * f64::from(i) / f64::from(RATE)).sin()) as f32; 2])
        .collect();
    save(path, &sound);
}

fn tag(path: &Path, items: &[(ItemKey, &str)]) {
    let mut tag = Tag::new(TagType::Id3v2);
    for (key, value) in items {
        assert!(tag.insert_text(*key, value.to_string()));
    }
    tag.save_to_path(path, WriteOptions::default()).unwrap();
}

/// What the engine would play and the screen would draw.
fn assert_same(a: &Track, b: &Track) {
    assert_eq!(a.bpm.to_bits(), b.bpm.to_bits());
    assert_eq!(a.first_beat.to_bits(), b.first_beat.to_bits());
    assert_eq!(a.duration.to_bits(), b.duration.to_bits());
    assert_eq!(a.grid, b.grid);
    assert_eq!(a.key, b.key);
    assert_eq!(a.info, b.info);
    assert_eq!(a.waveform.levels, b.waveform.levels);
    let sound = |t: &Track| fingerprint(t.audio.as_ref().unwrap());
    assert_eq!(sound(a), sound(b));
}

fn cues(at: &[(usize, f64)]) -> [Option<f64>; HOT_CUES] {
    let mut all = [None; HOT_CUES];
    for &(n, s) in at {
        all[n] = Some(s);
    }
    all
}

fn cues_of(t: &Track) -> Vec<(usize, f64)> {
    t.info
        .hotcues
        .iter()
        .map(|c| (c.number, c.seconds))
        .collect()
}

/// Every file under `dir`: its contents and when it was modified.
fn contents(dir: &Path) -> BTreeMap<PathBuf, (Vec<u8>, SystemTime)> {
    let mut all = BTreeMap::new();
    for item in fs::read_dir(dir).unwrap() {
        let path = item.unwrap().path();
        if path.is_dir() {
            all.append(&mut contents(&path));
        } else {
            let modified = path.metadata().unwrap().modified().unwrap();
            all.insert(path.clone(), (fs::read(&path).unwrap(), modified));
        }
    }
    all
}

#[test]
fn a_click_track_gets_its_tempo_and_beats() {
    let s = Setup::new();
    clicks(&s.at("clicks.wav"), 124.0, 90.0);
    s.scan();
    let before = s.named("clicks");
    assert!(!before.analysed && before.bpm.is_none());
    assert!((before.duration - 90.0).abs() < 0.01);

    let after = s.lib.analyse(before.id).unwrap();
    assert!(after.analysed);
    assert!((after.bpm.unwrap() - 124.0).abs() < 0.05, "{after:?}");
    assert_eq!(after, s.named("clicks"));

    let (_, t) = s.lib.load(before.id).unwrap();
    for beat in [0, 1, 50, 180] {
        let clicked = 0.1 + f64::from(beat) * 60.0 / 124.0;
        let off = t.beat_at(clicked) - t.beat_at(clicked).round();
        assert!(off.abs() < 0.05, "beat {beat} is off by {off}");
    }
}

#[test]
fn a_second_load_is_the_same_and_uses_what_was_kept() {
    let s = Setup::new();
    // openDJ's own test song has a break and a drop, so it has phrases.
    let song = opendj_engine::synth::render_with(126.0, 0.2, 150.0, 5);
    let sound: Vec<f32> = song.decoded_chunks().flatten().flatten().copied().collect();
    save(&s.at("song.wav"), &sound);
    s.scan();
    let id = s.named("song").id;
    let (name, first) = s.lib.load(id).unwrap();
    assert_eq!(name, fingerprint(first.audio.as_ref().unwrap()));
    assert!(!first.waveform.is_empty() && !first.key.is_empty());
    assert!(!first.info.markers.is_empty());
    assert_eq!(first.info.markers.last().unwrap().end, Some(first.duration));

    let (again, second) = s.lib.load(id).unwrap();
    assert_eq!(name, again);
    assert_same(&first, &second);

    // Only what was kept can know this.
    let db = s.database();
    db.execute("UPDATE analyses SET bpm = 99, grid = ''", [])
        .unwrap();
    assert_eq!(s.lib.load(id).unwrap().1.bpm, 99.0);
    // An older analysis isn't used.
    db.execute("UPDATE analyses SET version = 0", []).unwrap();
    assert!(!s.named("song").analysed);
    assert!(s.lib.analyse(id).unwrap().analysed);
    assert_same(&first, &s.lib.load(id).unwrap().1);
}

#[test]
fn tags_are_read_and_help_with_the_tempo() {
    let s = Setup::new();
    let path = s.at("a.wav");
    clicks(&path, 87.3, 60.0);
    let named = [
        (ItemKey::TrackTitle, "Título"),
        (ItemKey::TrackArtist, "Zoë"),
        (ItemKey::AlbumTitle, "Al\"bum"),
        (ItemKey::Genre, "Jazz"),
        (ItemKey::InitialKey, "Am"),
    ];
    tag(&path, &named);
    s.scan();
    let e = s.named("Título");
    assert_eq!(
        (&*e.artist, &*e.album, &*e.genre),
        ("Zoë", "Al\"bum", "Jazz")
    );
    assert_eq!(e.key.as_deref(), Some("8A"));
    let e = s.lib.analyse(e.id).unwrap();
    assert!((e.bpm.unwrap() - 87.3).abs() < 0.05, "{e:?}");
    assert_eq!(e.key.as_deref(), Some("8A"));

    // A rounded tag doesn't replace the exact tempo, but one at twice the
    // tempo says how to count it.
    for (n, tagged, tempo) in [(1, "87", 87.3), (2, "174.6", 174.6)] {
        let path = s.at(&format!("{n}.wav"));
        clicks(&path, 87.3, 60.0 + f64::from(n));
        tag(&path, &[(ItemKey::IntegerBpm, tagged)]);
        s.scan();
        let e = s.named(&n.to_string());
        assert_eq!(e.bpm, Some(tagged.parse().unwrap()));
        let bpm = s.lib.analyse(e.id).unwrap().bpm.unwrap();
        assert!((bpm - tempo).abs() < 0.05, "{tagged}: {bpm}");
    }
}

#[test]
fn a_scan_finds_music_and_carries_on_past_bad_files() {
    let s = Setup::new();
    for (i, name) in [
        "plain.wav",
        "deep/er/LOUD.WAV",
        "Björk – 🔥 夜.wav",
        "it's \"100%\".wav",
        "-_%.wav",
    ]
    .iter()
    .enumerate()
    {
        tone(&s.at(name), 200.0 + i as f64);
    }
    for name in [
        "._plain.wav",
        ".hidden.wav",
        ".cache/x.wav",
        "notes.txt",
        "cover.jpg",
    ] {
        fs::write(s.at(name), "not for listing").unwrap();
    }
    fs::write(s.at("empty.mp3"), "").unwrap();
    fs::write(s.at("noise.flac"), [7u8; 5000]).unwrap();
    fs::write(s.at("text.ogg"), "hello").unwrap();
    fs::write(s.at("short.aiff"), b"FORM\0\0").unwrap();
    fs::write(s.at("half.m4a"), b"\0\0\0\x20ftypM4A ").unwrap();
    tone(&s.at("cut.wav"), 300.0);
    let whole = fs::read(s.at("cut.wav")).unwrap();
    fs::write(s.at("cut.wav"), &whole[..whole.len() / 2]).unwrap();
    fs::write(s.at("header.wav"), &whole[..44]).unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(s.dir.path().join("music"), s.at("deep/loop")).unwrap();
        std::os::unix::fs::symlink(s.at("plain.wav"), s.at("link.wav")).unwrap();
    }

    let sum = s.scan();
    assert_eq!(sum.added, 12, "{sum:?}");
    let failed: Vec<&str> = sum
        .failed
        .iter()
        .map(|(p, _)| p.file_name().unwrap().to_str().unwrap())
        .collect();
    for bad in [
        "empty.mp3",
        "noise.flac",
        "text.ogg",
        "short.aiff",
        "half.m4a",
    ] {
        assert!(failed.contains(&bad), "{bad}: {failed:?}");
    }
    assert!(s.named("empty").error.is_some());
    assert_eq!(s.named("Björk – 🔥 夜").error, None);

    // Loading them all: a reason or a track, never a crash.
    for e in s.all() {
        match s.lib.load(e.id) {
            Ok((_, t)) => assert!(t.duration > 0.0 && t.bpm.is_finite()),
            Err(Error::Unreadable(p, why)) => {
                assert_eq!(p, e.path);
                assert!(!why.contains(p.to_str().unwrap()), "{why}");
                assert_eq!(s.named(&e.title).error, Some(why));
            }
            Err(other) => panic!("{other}"),
        }
    }
    assert!(s.lib.load(s.named("header").id).is_err());
    // Half a file plays as far as it goes.
    assert!((s.lib.load(s.named("cut").id).unwrap().1.duration - 1.0).abs() < 0.01);
    // They aren't read again until they change.
    assert_eq!(s.scan(), Summary::default());
}

#[test]
fn odd_sounds_can_be_loaded() {
    let s = Setup::new();
    save(&s.at("silence.wav"), &vec![0.0; RATE as usize * 10]);
    save(&s.at("one.wav"), &[0.5, 0.5]);
    save(&s.at("broken.wav"), &vec![f32::NAN; RATE as usize * 10]);
    save(&s.at("huge.wav"), &vec![f32::INFINITY; RATE as usize]);
    // AIFF, mono, 16 bit: big-endian, with a 10-byte float for the rate.
    let sound: Vec<u8> = (0..RATE)
        .flat_map(|i| ((i * 700) as i16).to_be_bytes())
        .collect();
    let mut aiff = b"FORM".to_vec();
    aiff.extend((46 + sound.len() as u32).to_be_bytes());
    aiff.extend(b"AIFFCOMM\0\0\0\x12\0\x01");
    aiff.extend(RATE.to_be_bytes());
    aiff.extend(b"\0\x10\x40\x0e\xac\x44\0\0\0\0\0\0SSND");
    aiff.extend((8 + sound.len() as u32).to_be_bytes());
    aiff.extend([0; 8]);
    aiff.extend(sound);
    fs::write(s.at("mono.aif"), aiff).unwrap();

    assert_eq!(s.scan().failed, []);
    for e in s.all() {
        let (_, t) = s.lib.load(e.id).unwrap();
        assert_same(&t, &s.lib.load(e.id).unwrap().1);
        assert!(s.named(&e.title).bpm.is_none_or(|b| b > 0.0));
    }
    assert_eq!(s.named("silence").bpm, None);
    assert!((s.named("mono").duration - 1.0).abs() < 0.001);
}

#[test]
fn only_changed_files_are_read_again() {
    let s = Setup::new();
    tone(&s.at("a.wav"), 200.0);
    tone(&s.at("b.wav"), 210.0);
    assert_eq!(s.scan().added, 2);
    assert_eq!(s.scan(), Summary::default());
    tag(&s.at("a.wav"), &[(ItemKey::TrackTitle, "New title")]);
    let sum = s.scan();
    assert_eq!((sum.added, sum.changed), (0, 1));
    s.named("New title");
}

#[test]
fn a_missing_file_keeps_its_analysis_and_can_come_back() {
    let s = Setup::new();
    let (path, away) = (s.at("a.wav"), s.dir.path().join("away.wav"));
    tone(&path, 200.0);
    s.scan();
    let id = s.named("a").id;
    let (sound, _) = s.lib.load(id).unwrap();
    fs::rename(&path, &away).unwrap();
    // Noticed on loading, before any scan.
    assert!(
        matches!(s.lib.load(id), Err(Error::Missing(p)) if p == path.canonicalize().unwrap_or(s.named("a").path))
    );
    assert!(s.named("a").missing);
    fs::rename(&away, &path).unwrap();
    s.scan();
    assert!(!s.named("a").missing);

    fs::rename(&path, &away).unwrap();
    assert_eq!(s.scan().missing, 1);
    assert_eq!(s.scan().missing, 0);
    let gone = s.lib.find(&sound).unwrap().unwrap();
    assert!(gone.missing && gone.analysed && gone.id == id);
    fs::rename(&away, &path).unwrap();
    s.scan();
    let back = s.named("a");
    assert!(!back.missing && back.analysed && back.id == id);
}

#[test]
fn a_moved_file_is_the_same_track() {
    let s = Setup::new();
    tone(&s.at("a.wav"), 200.0);
    tone(&s.at("other.wav"), 210.0);
    s.scan();
    let id = s.named("a").id;
    let (sound, _) = s.lib.load(id).unwrap();
    s.lib
        .set_hot_cues(id, cues(&[(0, 0.5), (7, 1.25)]))
        .unwrap();
    fs::rename(s.at("a.wav"), s.at("new/ñame.wav")).unwrap();
    let sum = s.scan();
    assert_eq!((sum.added, sum.moved, sum.missing), (0, 1, 0));
    assert_eq!(s.all().len(), 2);
    let found = s.lib.find(&sound).unwrap().unwrap();
    assert!(found.id == id && found.analysed && !found.missing);
    assert!(found.path.ends_with("new/ñame.wav"));
    let (again, t) = s.lib.load(id).unwrap();
    assert_eq!(again, sound);
    assert_eq!(cues_of(&t), [(0, 0.5), (7, 1.25)]);
    assert!(s.lib.find("b3:nothing").unwrap().is_none());

    // Even a copy that was never loaded is known, and outlives the first.
    fs::copy(s.at("new/ñame.wav"), s.at("copy.wav")).unwrap();
    s.scan();
    assert!(s.named("copy").analysed);
    fs::remove_file(s.at("new/ñame.wav")).unwrap();
    s.scan();
    assert_eq!(s.lib.find(&sound).unwrap().unwrap().title, "copy");
    assert_eq!(s.all().len(), 2);
}

#[test]
fn files_that_swap_names_keep_their_own_cues() {
    let s = Setup::new();
    tone(&s.at("a.wav"), 200.0);
    tone(&s.at("b.wav"), 210.0);
    s.scan();
    s.lib
        .set_hot_cues(s.named("a").id, cues(&[(0, 0.1)]))
        .unwrap();
    s.lib
        .set_hot_cues(s.named("b").id, cues(&[(0, 0.2)]))
        .unwrap();
    let a = s.lib.load(s.named("a").id).unwrap().0;
    fs::rename(s.at("a.wav"), s.at("c")).unwrap();
    fs::rename(s.at("b.wav"), s.at("a.wav")).unwrap();
    fs::rename(s.at("c"), s.at("b.wav")).unwrap();
    // Different files of one size can have been written in the same instant.
    let later = SystemTime::now() + Duration::from_secs(5);
    for name in ["a.wav", "b.wav"] {
        File::options()
            .write(true)
            .open(s.at(name))
            .unwrap()
            .set_modified(later)
            .unwrap();
    }
    s.scan();
    assert_eq!(s.lib.find(&a).unwrap().unwrap().title, "b");
    assert_eq!(cues_of(&s.lib.load(s.named("a").id).unwrap().1), [(0, 0.2)]);
    assert_eq!(cues_of(&s.lib.load(s.named("b").id).unwrap().1), [(0, 0.1)]);
}

#[test]
fn new_tags_leave_the_sound_alone() {
    let s = Setup::new();
    let path = s.at("a.wav");
    clicks(&path, 120.0, 20.0);
    s.scan();
    let id = s.named("a").id;
    let (sound, _) = s.lib.load(id).unwrap();
    s.lib.set_hot_cues(id, cues(&[(3, 1.0)])).unwrap();
    s.database()
        .execute("UPDATE analyses SET bpm = 99, grid = ''", [])
        .unwrap();
    tag(&path, &[(ItemKey::TrackTitle, "Tagged")]);
    s.scan();
    // An old mix can still find it, though nobody has checked the sound.
    let e = s.lib.find(&sound).unwrap().unwrap();
    assert!(e.title == "Tagged" && !e.analysed);
    let e = s.lib.analyse(id).unwrap();
    assert!(e.analysed && e.bpm == Some(99.0), "analysed again: {e:?}");
    let (again, t) = s.lib.load(id).unwrap();
    assert_eq!((again, cues_of(&t)), (sound.clone(), vec![(3, 1.0)]));

    // Moved and tagged between scans: known once it has been heard.
    fs::rename(&path, s.at("b.wav")).unwrap();
    tag(&s.at("b.wav"), &[(ItemKey::TrackTitle, "Moved")]);
    s.scan();
    assert_eq!(s.all().len(), 2);
    let (again, t) = s.lib.load(s.named("Moved").id).unwrap();
    assert_eq!((&again, cues_of(&t)), (&sound, vec![(3, 1.0)]));
    assert_eq!(s.all().len(), 1);
    assert_eq!(s.lib.find(&sound).unwrap().unwrap().title, "Moved");

    // Loading notices new tags by itself.
    tag(&s.at("b.wav"), &[(ItemKey::TrackTitle, "Unscanned")]);
    let (again, t) = s.lib.load(s.named("Moved").id).unwrap();
    assert_eq!((again, &*t.title), (sound, "Unscanned"));
}

#[test]
fn a_file_with_another_sound_is_analysed_again() {
    let s = Setup::new();
    let path = s.at("a.wav");
    clicks(&path, 120.0, 30.0);
    s.scan();
    let id = s.named("a").id;
    let (old, _) = s.lib.load(id).unwrap();
    clicks(&path, 100.0, 31.0);
    // Without a scan in between.
    let (new, t) = s.lib.load(id).unwrap();
    assert_ne!(old, new);
    assert!((t.bpm - 100.0).abs() < 0.1, "{}", t.bpm);
    assert!((s.named("a").bpm.unwrap() - 100.0).abs() < 0.1);
    assert!(s.lib.find(&old).unwrap().is_none());

    clicks(&path, 110.0, 32.0);
    let e = s.lib.analyse(id).unwrap();
    assert!((e.bpm.unwrap() - 110.0).abs() < 0.1, "{e:?}");
}

#[test]
fn a_scan_can_be_stopped_and_taken_up_again() {
    let s = Setup::new();
    for i in 0..100 {
        tone(&s.at(&format!("{i}.wav")), 200.0 + f64::from(i));
    }
    let cancel = AtomicBool::new(false);
    let mut last = Default::default();
    let stop = |p: segue_library::Progress| {
        last = p;
        cancel.store(p.done >= 50, Ordering::Relaxed);
    };
    let sum = s.lib.scan(stop, &cancel).unwrap();
    assert!(sum.cancelled);
    assert_eq!((last.found, last.done), (100, 50));
    assert_eq!((sum.added, s.all().len()), (50, 50));
    // Stopped while still looking: nothing is taken to be missing.
    let sum = s.lib.scan(|_| {}, &AtomicBool::new(true)).unwrap();
    assert!(sum.cancelled && sum.missing == 0);
    assert!(s.all().iter().all(|e| !e.missing));
    let sum = s.scan();
    assert_eq!((sum.added, sum.changed, sum.cancelled), (50, 0, false));
    assert_eq!(s.all().len(), 100);
}

#[test]
fn tracks_can_be_listed_and_changed_during_a_scan() {
    let s = Setup::new();
    tone(&s.at("first.wav"), 150.0);
    s.scan();
    let id = s.named("first").id;
    s.lib.load(id).unwrap();
    for i in 0..200 {
        tone(&s.at(&format!("{i}.wav")), 200.0 + f64::from(i));
    }
    let done = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let listing = scope.spawn(|| {
            let (mut sizes, mut slowest) = (vec![], Duration::ZERO);
            while !done.load(Ordering::Relaxed) {
                let start = Instant::now();
                sizes.push(s.all().len());
                s.lib.set_hot_cues(id, cues(&[(0, 1.0)])).unwrap();
                slowest = slowest.max(start.elapsed());
            }
            (sizes, slowest)
        });
        // Listing from the scan's own thread would hang if it held the lock.
        let sum = s.lib.scan(|_| drop(s.all()), &AtomicBool::new(false));
        done.store(true, Ordering::Relaxed);
        assert_eq!(sum.unwrap().added, 200);
        let (sizes, slowest) = listing.join().unwrap();
        assert!(sizes.iter().any(|n| (2..201).contains(n)), "{sizes:?}");
        assert!(slowest < Duration::from_secs(1), "{slowest:?}");
    });
    assert_eq!(s.all().len(), 201);
}

#[test]
fn searching_and_sorting() {
    let s = Setup::new();
    let add = |file: &str, title: &str, artist: &str, album: &str, bpm: &str, key: &str| {
        tone(&s.at(file), 200.0 + title.len() as f64);
        let mut items = vec![(ItemKey::TrackTitle, title)];
        for (k, v) in [
            (ItemKey::TrackArtist, artist),
            (ItemKey::AlbumTitle, album),
            (ItemKey::IntegerBpm, bpm),
            (ItemKey::InitialKey, key),
        ] {
            if !v.is_empty() {
                items.push((k, v));
            }
        }
        tag(&s.at(file), &items);
    };
    add("1.wav", "Jóga", "Björk", "Homogenic", "90", "10A");
    add("2.wav", "Éple", "Röyksopp", "Melody A.M.", "128", "2B");
    add("3.wav", "50% \"Off\"", "DJ O'Neil", "a_b", "", "");
    add("4.wav", "🔥 fire 🔥", "", "", "110", "2A");
    s.scan();
    for (search, found) in [
        ("BJORK", vec!["Jóga"]),
        ("  björk   homog ", vec!["Jóga"]),
        ("röyksopp eple", vec!["Éple"]),
        ("%", vec!["50% \"Off\""]),
        ("_", vec!["50% \"Off\""]),
        ("o'neil", vec!["50% \"Off\""]),
        ("\"off\"", vec!["50% \"Off\""]),
        ("🔥", vec!["🔥 fire 🔥"]),
        ("' OR 1=1 --", vec![]),
        ("bjork eple", vec![]),
    ] {
        assert_eq!(s.titles(search, Column::Title, false), found, "{search}");
    }
    let (joga, eple, off, fire) = ("Jóga", "Éple", "50% \"Off\"", "🔥 fire 🔥");
    for (by, up, down) in [
        (
            Column::Title,
            [off, eple, joga, fire],
            [fire, joga, eple, off],
        ),
        (
            Column::Artist,
            [joga, off, eple, fire],
            [eple, off, joga, fire],
        ),
        (
            Column::Bpm,
            [joga, fire, eple, off],
            [eple, fire, joga, off],
        ),
        (
            Column::Key,
            [fire, eple, joga, off],
            [joga, eple, fire, off],
        ),
    ] {
        assert_eq!(s.titles("", by, false), up, "{by:?}");
        assert_eq!(s.titles("", by, true), down, "{by:?} down");
    }
}

#[test]
fn twenty_thousand_tracks_are_searched_quickly() {
    let s = Setup::new();
    let mut db = s.database();
    let tx = db.transaction().unwrap();
    for i in 0..20_000 {
        tx.execute(
            "INSERT INTO tracks (path, size, modified, sample, title, artist, album, genre,
                                 duration, search, fingerprint)
             VALUES (?1, 1, 1, x'00', ?2, ?3, 'Some Album', 'House', 300, ?4, ?1)",
            (
                format!("/music/{i}.mp3"),
                format!("Track Number {i}"),
                format!("Ärtist {}", i % 700),
                format!("track number {i}\nartist {}\nsome album", i % 700),
            ),
        )
        .unwrap();
        tx.execute(
            "INSERT INTO analyses VALUES (?1, 1, ?2, 0.1, '0.1:124', '8A', '0:Intro 60:Drop')",
            (format!("/music/{i}.mp3"), 100.0 + f64::from(i % 400) / 10.0),
        )
        .unwrap();
    }
    tx.commit().unwrap();
    let timed = |search: &str, by| {
        let mut best = Duration::MAX;
        let mut found = 0;
        for _ in 0..3 {
            let start = Instant::now();
            found = s
                .lib
                .tracks(
                    search,
                    Sort {
                        by,
                        descending: false,
                    },
                )
                .unwrap()
                .len();
            best = best.min(start.elapsed());
        }
        println!("{search:?} by {by:?}: {found} tracks in {best:?}");
        assert!(best < Duration::from_millis(250), "{search:?}: {best:?}");
        found
    };
    assert_eq!(timed("", Column::Title), 20_000);
    assert_eq!(timed("", Column::Bpm), 20_000);
    assert_eq!(timed("ÁRTIST number 1999", Column::Artist), 12);
    assert_eq!(timed("nothing like it", Column::Title), 0);
}

#[test]
fn a_library_can_be_opened_again_but_not_a_newer_one() {
    let mut s = Setup::new();
    tone(&s.at("a.wav"), 200.0);
    s.scan();
    let id = s.named("a").id;
    s.lib.load(id).unwrap();
    s.lib.set_hot_cues(id, cues(&[(2, 0.75)])).unwrap();
    let (before, loaded) = (s.all(), s.lib.load(id).unwrap());
    let folder = s.dir.path().join("library");
    s.lib = Library::open(&folder).unwrap();
    assert_eq!(s.all(), before);
    assert_eq!(s.lib.folders().unwrap().len(), 1);
    let again = s.lib.load(id).unwrap();
    assert_eq!(loaded.0, again.0);
    assert_same(&loaded.1, &again.1);

    s.database()
        .pragma_update(None, "user_version", 999)
        .unwrap();
    s.lib = Library::open(&s.dir.path().join("another")).unwrap();
    let file = fs::read(folder.join("library.db")).unwrap();
    assert!(matches!(Library::open(&folder), Err(Error::Newer)));
    assert_eq!(fs::read(folder.join("library.db")).unwrap(), file);
}

#[test]
fn removing_a_folder_forgets_its_tracks_but_not_their_cues() {
    let s = Setup::new();
    tone(&s.at("a.wav"), 200.0);
    tone(&s.at("inner/b.wav"), 210.0);
    let (music, inner) = (s.dir.path().join("music"), s.dir.path().join("music/inner"));
    let before = contents(&music);
    s.lib.add_folder(&inner).unwrap();
    s.lib.add_folder(&inner).unwrap();
    assert_eq!(s.lib.folders().unwrap().len(), 2);
    assert_eq!(s.scan().added, 2);
    let id = s.named("b").id;
    let (sound, _) = s.lib.load(id).unwrap();
    s.lib.set_hot_cues(id, cues(&[(1, 0.5)])).unwrap();

    // Still in the outer folder.
    s.lib.remove_folder(&inner).unwrap();
    assert_eq!(s.all().len(), 2);
    s.lib.remove_folder(&music).unwrap();
    assert!(s.all().is_empty() && s.lib.folders().unwrap().is_empty());
    assert!(s.lib.find(&sound).unwrap().is_none());
    assert!(matches!(s.lib.load(id), Err(Error::NoSuchTrack)));

    s.lib.add_folder(&music).unwrap();
    s.scan();
    let b = s.named("b");
    assert!(b.analysed);
    assert_eq!(cues_of(&s.lib.load(b.id).unwrap().1), [(1, 0.5)]);
    assert_eq!(contents(&music), before, "the music was changed");

    // Removed while it is being scanned.
    tone(&s.at("c.wav"), 220.0);
    let remove = |p: segue_library::Progress| {
        if p.done == 3 {
            s.lib.remove_folder(&music).unwrap();
        }
    };
    s.lib.scan(remove, &AtomicBool::new(false)).unwrap();
    assert!(s.all().is_empty());

    assert!(s.lib.add_folder(&s.at("nowhere")).is_err());
    assert!(s.lib.add_folder(&s.at("a.wav")).is_err());
}

#[test]
fn hot_cues_must_be_times() {
    let s = Setup::new();
    tone(&s.at("a.wav"), 200.0);
    s.scan();
    let id = s.named("a").id;
    for bad in [-1.0, f64::NAN, f64::INFINITY] {
        assert!(matches!(
            s.lib.set_hot_cues(id, cues(&[(0, bad)])),
            Err(Error::BadCue)
        ));
    }
    // Works before the track was ever loaded, and replaces them all.
    s.lib.set_hot_cues(id, cues(&[(0, 0.0), (1, 1.0)])).unwrap();
    s.lib.set_hot_cues(id, cues(&[(1, 1.5)])).unwrap();
    assert_eq!(cues_of(&s.lib.load(id).unwrap().1), [(1, 1.5)]);
    assert!(matches!(
        s.lib.set_hot_cues(99, cues(&[])),
        Err(Error::NoSuchTrack)
    ));
}

#[cfg(unix)]
#[test]
fn a_locked_folder_does_not_make_its_tracks_missing() {
    use std::os::unix::fs::PermissionsExt;
    let s = Setup::new();
    tone(&s.at("locked/a.wav"), 200.0);
    s.scan();
    let folder = s.dir.path().join("music/locked");
    let lock = |mode| fs::set_permissions(&folder, fs::Permissions::from_mode(mode)).unwrap();
    lock(0);
    let sum = s.scan();
    lock(0o755);
    assert_eq!((sum.missing, sum.failed.len()), (0, 1), "{sum:?}");
    assert!(!s.named("a").missing);
}

/// Four beats to the bar at 120 BPM, with the parts asked for in every 16.
fn song_of(parts: &[[bool; 3]]) -> Vec<f32> {
    let rate = f64::from(RATE);
    let tone = |t: f64, hz: f64| (t * hz * std::f64::consts::TAU).sin();
    (0..(parts.len() as f64 * 32.0 * rate) as usize)
        .flat_map(|i| {
            let t = i as f64 / rate;
            let [drums, bass, melody] = parts[((t / 32.0) as usize).min(parts.len() - 1)];
            let (beat, half) = (t % 0.5, (t + 0.25) % 0.5);
            let mut sound = 0.0;
            if drums {
                sound += 0.6 * tone(beat, 55.0) * (-beat * 25.0).exp();
                let noise = tone(t * t * 1e4, 7919.0);
                sound += 0.15 * noise * (-half * 60.0).exp();
            }
            if bass {
                // A note on every eighth, with a gap before the next.
                let note = t % 0.25;
                sound += 0.3 * tone(t, 82.0) * if note < 0.2 { 1.0 } else { 0.0 };
            }
            if melody {
                let hz = [440.0, 523.0, 659.0, 587.0][(t * 2.0) as usize % 4];
                sound += 0.2 * tone(t, hz);
            }
            [sound as f32; 2]
        })
        .collect()
}

#[test]
fn it_hears_what_plays_in_each_section() {
    let s = Setup::new();
    let parts = [
        [true, false, false],
        [true, true, false],
        [true, true, true],
        [false, false, true],
        [false, true, false],
        [false, true, true],
        [true, false, true],
        [true, false, false],
    ];
    save(&s.at("parts.wav"), &song_of(&parts));
    s.scan();
    let (_, mut track) = s.lib.load(s.named("parts").id).unwrap();
    assert!((track.bpm - 120.0).abs() < 0.1, "{}", track.bpm);
    // Where the sections are is openDJ's guess, so use the real ones here.
    let marker = track.info.markers[0].clone();
    track.info.markers = (0..parts.len())
        .map(|n| {
            let mut m = marker.clone();
            m.seconds = n as f64 * 32.0;
            m.end = Some(m.seconds + 32.0);
            m
        })
        .collect();
    let heard: Vec<_> = measured_sections(&track)
        .iter()
        .map(|s| [s.drums, s.bass, s.melody])
        .collect();
    assert_eq!(heard, parts);

    // One long phrase is cut where something comes in or drops out.
    track.info.markers.truncate(1);
    track.info.markers[0].end = Some(track.duration);
    let cut = measured_sections(&track);
    assert_eq!(cut.len(), parts.len());
    for (n, (s, plays)) in cut.iter().zip(parts).enumerate() {
        assert_eq!([s.drums, s.bass, s.melody], plays);
        assert!((s.start - n as f64 * 32.0).abs() < 0.2, "{}", s.start);
    }

    track.info.markers.clear();
    let unnamed = measured_sections(&track);
    assert_eq!(unnamed.len(), parts.len());
    assert!(unnamed.iter().all(|s| s.name.is_empty()));

    // Without beats there are no bars to listen to.
    track.bpm = 0.0;
    assert!(measured_sections(&track).is_empty());
}

fn labels(sections: &[Section]) -> Vec<(&str, [bool; 3], bool)> {
    let label = |s: &Section| [s.drums, s.bass, s.melody];
    let all = sections.iter();
    all.map(|s| (s.name.as_str(), label(s), s.corrected))
        .collect()
}

#[test]
fn a_corrected_section_wins_over_the_measurement() {
    const DRUMS: [bool; 3] = [true, false, false];
    const BASS: [bool; 3] = [true, true, false];
    let mut s = Setup::new();
    save(&s.at("one.wav"), &song_of(&[DRUMS, BASS, DRUMS]));
    s.scan();
    let id = s.named("one").id;
    s.lib.load(id).unwrap();
    let phrases = |text: &str| {
        let changed = s
            .database()
            .execute("UPDATE analyses SET phrases = ?1", [text]);
        assert_eq!(changed.unwrap(), 1);
    };
    phrases("0:Intro 32:Drop 64:Outro");
    let (audio, track) = s.lib.load(id).unwrap();
    let measured = measured_sections(&track);
    assert_eq!(s.lib.sections(&audio, &track).unwrap(), measured);
    let plain = [
        ("Intro", DRUMS, false),
        ("Drop", BASS, false),
        ("Outro", DRUMS, false),
    ];
    assert_eq!(labels(&measured), plain);

    // The bass was only a deep kick.
    let mine = Section {
        name: "Build".into(),
        bass: false,
        ..measured[1].clone()
    };
    s.lib.correct(&audio, &track, &mine).unwrap();
    let corrected = [
        ("Intro", DRUMS, false),
        ("Build", DRUMS, true),
        ("Outro", DRUMS, false),
    ];
    let now = s.lib.sections(&audio, &track).unwrap();
    assert_eq!(labels(&now), corrected);
    assert_eq!(
        (now[1].start, now[1].end),
        (measured[1].start, measured[1].end)
    );

    // Another analysis puts the edges elsewhere and calls it something else.
    phrases("0:Verse 40:Chorus 64.5:Outro");
    let (_, again) = s.lib.load(id).unwrap();
    let now = s.lib.sections(&audio, &again).unwrap();
    let edges: Vec<_> = now.iter().map(|s| (s.start, s.end)).collect();
    let names: Vec<_> = now.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["Verse", "Build", "Outro"], "{now:?}");
    // The half second left of the old edge isn't a section of its own.
    let end = again.duration;
    assert_eq!(edges, [(0.0, 32.0), (32.0, 64.5), (64.5, end)]);
    phrases("0:Intro 32:Drop 64:Outro");
    // So does one that starts from nothing.
    s.database().execute("DELETE FROM analyses", []).unwrap();
    let (_, fresh) = s.lib.load(id).unwrap();
    let now = s.lib.sections(&audio, &fresh).unwrap();
    let there = now
        .iter()
        .find(|s| s.start <= 40.0 && 40.0 < s.end)
        .unwrap();
    assert_eq!(labels(std::slice::from_ref(there)), corrected[1..2]);

    // The same music under another name, in a library opened again.
    let folder = s.dir.path().join("library");
    s.lib = Library::open(&folder).unwrap();
    fs::copy(s.at("one.wav"), s.at("two.wav")).unwrap();
    s.scan();
    let (same, copy) = s.lib.load(s.named("two").id).unwrap();
    assert_eq!(same, audio);
    let copied = s.lib.sections(&same, &copy).unwrap();
    assert!(copied.iter().any(|s| s.corrected && s.name == "Build"));
    assert_eq!(labels(&s.lib.sections(&same, &track).unwrap()), corrected);

    s.lib.undo_correction(&audio, mine.start, mine.end).unwrap();
    assert_eq!(s.lib.sections(&audio, &track).unwrap(), measured);

    // Setting it back by hand leaves nothing to undo.
    s.lib.correct(&audio, &track, &mine).unwrap();
    let back = Section {
        corrected: true,
        ..measured[1].clone()
    };
    s.lib.correct(&audio, &track, &back).unwrap();
    assert_eq!(s.lib.sections(&audio, &track).unwrap(), measured);

    for (start, end) in [(5.0, 5.0), (-1.0, 5.0), (0.0, f64::NAN)] {
        let bad = Section {
            start,
            end,
            ..mine.clone()
        };
        let refused = s.lib.correct(&audio, &track, &bad);
        assert!(matches!(refused, Err(Error::BadSection)), "{start} {end}");
    }
}

#[test]
fn a_library_from_before_corrections_keeps_what_it_has() {
    let mut s = Setup::new();
    tone(&s.at("a.wav"), 200.0);
    s.scan();
    let id = s.named("a").id;
    s.lib.set_hot_cues(id, cues(&[(2, 0.75)])).unwrap();
    let before = s.all();
    // As the first version left it.
    let db = s.database();
    db.execute("DROP TABLE corrections", []).unwrap();
    db.pragma_update(None, "user_version", 1).unwrap();
    drop(db);
    s.lib = Library::open(&s.dir.path().join("library")).unwrap();
    assert_eq!(s.all(), before);
    let (audio, track) = s.lib.load(id).unwrap();
    assert_eq!(cues_of(&track), [(2, 0.75)]);
    let mine = Section {
        end: 1.5,
        name: "Drop".into(),
        ..Section::default()
    };
    s.lib.correct(&audio, &track, &mine).unwrap();
    let kept = s.lib.sections(&audio, &track).unwrap();
    assert!(kept.iter().any(|s| s.corrected && s.name == "Drop"));
}
