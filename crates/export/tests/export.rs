//! Exports made-up mixes, reads the files back and compares them with what a
//! replay sounds like.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::OnceLock;

use segue_export::{export, Exported, Take};
use segue_mixlog::{write_line, Control::*, Mix};
use segue_player::demo::{self, Script};
use segue_player::{record, Replay, Tracks};

const RATE: u32 = 48_000;

fn frames(seconds: f64) -> u64 {
    (seconds * f64::from(RATE)) as u64
}

fn tracks() -> &'static (Tracks, [String; 3]) {
    static TRACKS: OnceLock<(Tracks, [String; 3])> = OnceLock::new();
    TRACKS.get_or_init(|| demo::tracks().unwrap())
}

struct Made {
    mix: Mix,
    start: u64,
    end: u64,
}

/// Plays a script, recorded between these seconds.
fn play(script: Script, from: f64, to: f64) -> Made {
    let tracks = tracks().0.clone();
    let (header, mut hands, mut live, mut recorded) = record(RATE, tracks).unwrap();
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

/// One track into another, with a loop, an effect and a hand on a knob.
fn blend() -> Script {
    let ids = &tracks().1;
    let mut s = Script::default();
    s.load(0.0, 1, &ids[0]);
    s.load(0.0, 2, &ids[1]);
    s.shared(0.01, Crossfader, 0.5);
    s.deck(0.02, 1, Play, 1.0);
    s.deck(0.02, 2, Volume, 0.0);
    s.deck(3.0, 2, Sync, 1.0);
    s.deck(3.1, 2, Play, 1.0);
    s.sweep(Some(2), Volume, (4.0, 7.0), (0.0, 1.0));
    s.deck(5.0, 1, Loop, 4.0);
    s.shared(6.0, FxOn, 1.0);
    s.sweep(Some(1), Volume, (8.0, 10.0), (1.0, 0.0));
    s
}

struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("segue-export-{}-{n}", std::process::id()));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn file(&self) -> PathBuf {
        self.0.join("mix.wav")
    }

    /// The names of everything in it.
    fn names(&self) -> Vec<String> {
        let entries = fs::read_dir(&self.0).unwrap();
        let mut names: Vec<_> = entries
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        _ = fs::remove_dir_all(&self.0);
    }
}

fn save(made: &Made, to: &Path) -> Result<Option<Exported>, String> {
    let Made { mix, start, end } = made;
    let (start, end) = (*start, *end);
    let stop = AtomicBool::new(false);
    export(Take { mix, start, end }, &tracks().0, to, &stop, |_| {})
}

/// The samples in a file, after checking what it says about itself.
fn read(path: &Path) -> Vec<i32> {
    let file = fs::read(path).unwrap();
    let (head, sound) = file.split_at(44);
    let four = |at: usize| u32::from_le_bytes(head[at..at + 4].try_into().unwrap());
    let two = |at: usize| u16::from_le_bytes(head[at..at + 2].try_into().unwrap());
    assert_eq!((&head[..4], &head[8..16]), (&b"RIFF"[..], &b"WAVEfmt "[..]));
    assert_eq!(&head[36..40], b"data");
    // Whole numbers, stereo, 24 bits.
    assert_eq!((two(20), two(22), two(34)), (1, 2, 24));
    assert_eq!((four(24), four(28), two(32)), (RATE, RATE * 6, 6));
    assert_eq!(four(4) as usize, file.len() - 8);
    assert_eq!(four(40) as usize, sound.len());
    let whole = |b: &[u8]| i32::from_le_bytes([0, b[0], b[1], b[2]]) >> 8;
    sound.chunks(3).map(whole).collect()
}

/// What the sound card is given in a replay: four channels.
fn replayed(made: &Made) -> Vec<f32> {
    let mut replay = Replay::new(made.mix.clone(), &tracks().0).unwrap();
    replay.skip_to(made.start).unwrap();
    let mut sound = vec![0.0; (made.end - made.start) as usize * 4];
    for part in sound.chunks_mut(512 * 4) {
        replay.render_channels(part, 4).unwrap();
    }
    sound
}

/// The main output of a replay, and the headphones.
fn outputs(sound: &[f32]) -> [Vec<f32>; 2] {
    [0, 2].map(|c| {
        let frames = sound.chunks(4);
        frames.flat_map(|f| [f[c], f[c + 1]]).collect()
    })
}

fn loudest(sound: &[f32]) -> f32 {
    sound.iter().fold(0.0, |a, v| a.max(v.abs()))
}

/// Checks that the file is the main output, rounded and nothing else.
fn same(file: &[i32], main: &[f32]) {
    assert_eq!(file.len(), main.len());
    for (i, (is, was)) in file.iter().zip(main).enumerate() {
        let off = f64::from(*is) - f64::from(*was) * 8_388_608.0;
        assert!(off.abs() <= 0.5, "sample {i}: {is} for {was}");
    }
}

#[test]
fn the_file_is_what_a_replay_sounds_like() {
    // It starts partway through a session, with both decks in use.
    let made = play(blend(), 4.5, 11.0);
    let folder = Folder::new();
    let exported = save(&made, &folder.file()).unwrap().unwrap();
    let length = frames(6.5) - 22;
    assert_eq!((exported.frames, exported.clipped), (length, 0));
    let file = read(&folder.file());
    assert_eq!(file.len() as u64, length * 2);
    let [main, _] = outputs(&replayed(&made));
    assert!(loudest(&main) > 0.1, "worth comparing");
    same(&file, &main);
    assert_eq!(folder.names(), ["mix.wav"]);
}

#[test]
fn headphones_stay_out_of_the_file() {
    let mut s = blend();
    s.shared(0.03, HeadMix, 0.0);
    s.shared(0.03, HeadLevel, 1.0);
    s.deck(0.03, 1, Listen, 1.0);
    // Only heard in the headphones.
    s.deck(0.03, 1, Volume, 0.0);
    let made = play(s, 1.0, 2.5);
    let [main, headphones] = outputs(&replayed(&made));
    assert!(loudest(&headphones) > 0.1, "{}", loudest(&headphones));
    let folder = Folder::new();
    save(&made, &folder.file()).unwrap().unwrap();
    let file = read(&folder.file());
    same(&file, &main);
    assert!(file.iter().all(|v| v.abs() < 100), "something was heard");
}

fn for_joining(made: &Made) -> segue_joiner::Take<'_> {
    segue_joiner::Take {
        mix: &made.mix,
        start: made.start,
        end: made.end,
    }
}

#[test]
fn a_joined_set_is_exported_whole() {
    let ids = &tracks().1;
    let mut second = Script::default();
    second.load(0.0, 1, &ids[1]);
    second.load(0.0, 2, &ids[2]);
    second.shared(0.01, Crossfader, 0.5);
    second.deck(0.02, 1, Tempo, 124.0 / 126.0);
    second.deck(0.03, 1, Seek, 25.0);
    second.deck(0.02, 2, Volume, 0.0);
    second.deck(1.0, 1, Play, 1.0);
    second.deck(12.0, 2, Sync, 1.0);
    second.deck(12.5, 2, Play, 1.0);
    second.sweep(Some(2), Volume, (13.0, 15.0), (0.0, 1.0));
    second.sweep(Some(1), Volume, (16.0, 18.0), (1.0, 0.0));
    // Both tracks have to be out of their loops where they are joined.
    let mut first = blend();
    first.deck(9.0, 1, Loop, 0.0);
    let (a, b) = (play(first, 1.0, 20.0), play(second, 0.5, 21.0));
    let stop = AtomicBool::new(false);
    let joined = segue_joiner::join(for_joining(&a), for_joining(&b), &tracks().0, &stop).unwrap();
    let set = Made {
        mix: joined.mix,
        start: joined.start,
        end: joined.end,
    };
    let folder = Folder::new();
    let exported = save(&set, &folder.file()).unwrap().unwrap();
    assert!(exported.frames > frames(20.0), "{exported:?}");
    same(&read(&folder.file()), &outputs(&replayed(&set))[0]);
}

#[test]
fn a_loud_mix_is_not_wrapped_or_clipped() {
    let mut s = blend();
    for deck in [1, 2] {
        for knob in [Trim, EqLow, EqMid, EqHigh] {
            s.deck(0.03, deck, knob, 1.0);
        }
    }
    let made = play(s, 5.0, 9.0);
    let [main, _] = outputs(&replayed(&made));
    // As loud as the engine's limiter lets it be.
    assert!(loudest(&main) > 0.9, "{}", loudest(&main));
    let folder = Folder::new();
    let exported = save(&made, &folder.file()).unwrap().unwrap();
    assert_eq!(exported.clipped, 0);
    same(&read(&folder.file()), &main);
}

#[test]
fn an_export_that_is_stopped_leaves_everything_as_it_was() {
    let Made { mix, start, end } = &play(blend(), 4.0, 11.0);
    let (start, end) = (*start, *end);
    let folder = Folder::new();
    fs::write(folder.file(), "old").unwrap();
    // At once, partway, and with all but the name done.
    for share in [0.0, 0.7, 1.0] {
        let stop = AtomicBool::new(false);
        let mut told = Vec::new();
        let to = folder.file();
        let exported = export(Take { mix, start, end }, &tracks().0, &to, &stop, |p| {
            told.push(p);
            assert_eq!(folder.names().len(), 2, "the new file is beside the old");
            stop.store(p >= share, Ordering::Relaxed);
        });
        assert_eq!(exported, Ok(None));
        assert!(told.is_sorted() && *told.last().unwrap() >= share);
        assert_eq!(folder.names(), ["mix.wav"]);
        assert_eq!(fs::read(folder.file()).unwrap(), b"old");
    }
}

#[test]
fn an_export_that_fails_leaves_everything_as_it_was() {
    let made = play(blend(), 1.0, 2.0);
    let folder = Folder::new();
    // It can't take the place of a folder, which only shows at the end.
    fs::create_dir(folder.file()).unwrap();
    fs::write(folder.file().join("inside"), "old").unwrap();
    let why = save(&made, &folder.file()).unwrap_err();
    assert!(why.starts_with("The file wasn't written: "), "{why}");
    assert_eq!(folder.names(), ["mix.wav"]);
    assert!(folder.file().join("inside").exists());

    let why = save(&made, &folder.0.join("gone/mix.wav")).unwrap_err();
    assert_eq!(why, "The file wasn't written: the folder isn't there");
}

#[test]
fn a_mix_without_its_tracks_is_not_exported() {
    let Made { mix, start, end } = &play(blend(), 1.0, 2.0);
    let (start, end) = (*start, *end);
    let folder = Folder::new();
    let (none, stop) = (Tracks::default(), AtomicBool::new(false));
    let to = folder.file();
    let why = export(Take { mix, start, end }, &none, &to, &stop, |_| {}).unwrap_err();
    assert!(why.contains("Test Track One"), "{why}");
    let empty = Take {
        mix,
        start: end,
        end,
    };
    assert!(export(empty, &tracks().0, &to, &stop, |_| {}).is_err());
    assert_eq!(folder.names(), [""; 0]);
}
