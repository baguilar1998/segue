//! The whole app but its window, with generated music.

use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use i_slint_backend_testing::ElementHandle;
use segue::screen::{Request, Row, Screen};
use segue::studio::{Changes, Studio, SAMPLE_RATE};
use segue_library::Section;
use segue_mixlog::{Action, Control};

struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("segue-app-{}-{n}", std::process::id()));
        fs::create_dir_all(path.join("music")).unwrap();
        Self(path)
    }

    fn home(&self) -> PathBuf {
        self.0.join("home")
    }

    fn music(&self) -> PathBuf {
        self.0.join("music")
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        _ = fs::remove_dir_all(&self.0);
    }
}

/// A kick on every beat, joined by a bass note after 16 of the 32 bars.
fn wav(path: &Path, bpm: f64, note: f64) {
    let rate = f64::from(SAMPLE_RATE);
    let mut data = Vec::new();
    let bars = 4.0 * 60.0 / bpm;
    for i in 0..(32.5 * bars * rate) as usize {
        let t = i as f64 / rate;
        let beat = (t * bpm / 60.0).fract() * 60.0 / bpm;
        let kick = (-beat * 30.0).exp() * (beat * 60.0 * std::f64::consts::TAU).sin();
        let bass = if t < 16.0 * bars { 0.0 } else { 0.2 };
        let bass = bass * (t * note * std::f64::consts::TAU).sin();
        let v = ((0.7 * kick + bass) * 32_000.0) as i16;
        data.extend(v.to_le_bytes());
        data.extend(v.to_le_bytes());
    }
    let mut file = Vec::new();
    file.extend(b"RIFF");
    file.extend((36 + data.len() as u32).to_le_bytes());
    file.extend(b"WAVEfmt ");
    file.extend(16u32.to_le_bytes());
    for v in [1u16, 2] {
        file.extend(v.to_le_bytes());
    }
    file.extend(SAMPLE_RATE.to_le_bytes());
    file.extend((SAMPLE_RATE * 4).to_le_bytes());
    for v in [4u16, 16] {
        file.extend(v.to_le_bytes());
    }
    file.extend(b"data");
    file.extend((data.len() as u32).to_le_bytes());
    file.extend(data);
    fs::write(path, file).unwrap();
}

/// A studio with a sound card and a screen that go on in step with the test.
struct Desk {
    studio: Studio,
    rows: Vec<Row>,
    mixes: usize,
    titles: [Option<String>; 2],
    sections: [Vec<Section>; 2],
}

impl Desk {
    fn open(folder: &Folder) -> Self {
        Self {
            studio: Studio::open(&folder.home(), false).unwrap(),
            rows: Vec::new(),
            mixes: 0,
            titles: [None, None],
            sections: Default::default(),
        }
    }

    fn hear(&mut self, seconds: f64) -> Vec<f32> {
        let source = self.studio.booth().source();
        let mut sound = vec![0.0; (seconds * f64::from(SAMPLE_RATE)) as usize * 2];
        for part in sound.chunks_mut(512) {
            (source.lock().unwrap())(part, 2);
        }
        sound
    }

    fn look(&mut self) {
        let Changes {
            rows,
            mixes,
            tracks,
            ..
        } = self.studio.catch_up();
        self.rows = rows.unwrap_or(std::mem::take(&mut self.rows));
        self.mixes = mixes.map_or(self.mixes, |m| m.len());
        for (deck, track) in tracks {
            let deck = usize::from(deck) - 1;
            self.titles[deck] = track.as_ref().map(|t| t.title.clone());
            self.sections[deck] = track.map_or(Vec::new(), |t| t.sections.clone());
        }
    }

    /// Goes on playing until something is so.
    fn until(&mut self, what: &str, mut so: impl FnMut(&mut Self) -> bool) {
        let started = Instant::now();
        loop {
            self.look();
            if so(self) {
                return;
            }
            assert!(started.elapsed() < Duration::from_secs(30), "never {what}");
            self.hear(0.01);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn act(&mut self, action: Action) {
        self.studio.request(Request::Action(action));
        self.hear(0.02);
    }

    fn message(&mut self) -> Option<String> {
        self.studio.status().message
    }
}

#[test]
fn from_a_folder_of_music_to_a_mix_taken_over() {
    let folder = Folder::new();
    wav(&folder.music().join("Night Bus.wav"), 124.0, 55.0);
    wav(&folder.music().join("Glass Floor.wav"), 128.0, 65.4);
    let mut desk = Desk::open(&folder);
    desk.studio.add_folder(folder.music());
    desk.until("analysed", |d| {
        d.rows.len() == 2 && d.rows.iter().all(|r| r.bpm.is_some())
    });
    let bpm = desk.rows.iter().map(|r| r.bpm.unwrap()).collect::<Vec<_>>();
    assert!(
        (bpm[0] - 128.0).abs() < 0.1 && (bpm[1] - 124.0).abs() < 0.1,
        "{bpm:?}"
    );
    desk.until("quiet", |d| d.studio.status().scanning.is_none());

    desk.studio.request(Request::Search("night".into()));
    desk.look();
    assert_eq!(desk.rows.len(), 1);
    desk.studio.request(Request::Load { deck: 1, row: 0 });
    desk.until("loaded", |d| d.titles[0].as_deref() == Some("Night Bus"));
    desk.studio.request(Request::Search(String::new()));
    desk.look();
    desk.studio.request(Request::Load { deck: 2, row: 0 });
    desk.until("loaded", |d| d.titles[1].as_deref() == Some("Glass Floor"));

    // What plays in each track gets as far as the screen.
    for sections in &desk.sections {
        let plays: Vec<_> = sections.iter().map(|s| (s.drums, s.bass)).collect();
        assert_eq!(plays.first(), Some(&(true, false)), "{sections:?}");
        assert_eq!(plays.last(), Some(&(true, true)), "{sections:?}");
    }

    // Record both decks playing.
    desk.act(Action::deck(1, Control::Play, 1.0));
    desk.studio.request(Request::Record(true));
    let first = desk.hear(1.0);
    desk.act(Action::deck(2, Control::Play, 1.0));
    desk.act(Action::shared(Control::Crossfader, 0.5));
    desk.hear(2.0);
    assert!(desk.studio.status().recording.is_some());
    desk.studio.request(Request::Record(false));
    desk.look();
    assert_eq!((desk.mixes, desk.message()), (1, None));

    // Replay it, then take it over.
    desk.studio.request(Request::Replay { mix: 0, from: 0.0 });
    let started = Instant::now();
    while desk.studio.booth().replaying().is_none() {
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "{:?}",
            desk.message()
        );
        std::thread::sleep(Duration::from_millis(5));
        desk.look();
    }
    assert!(desk.hear(1.0) == first, "the replay is the same sound");
    desk.look();
    assert!(desk.studio.status().replay.is_some());
    desk.studio.request(Request::TakeOver);
    desk.hear(0.1);
    assert_eq!(desk.message(), None);
    let (decks, _) = desk.studio.views();
    assert!(decks[0].playing && desk.studio.status().replay.is_none());

    desk.studio.request(Request::RenameMix {
        mix: 0,
        title: " Warm-up ".into(),
    });
    let renamed = desk.studio.catch_up().mixes.unwrap();
    assert_eq!(renamed[0].title, "Warm-up");
    assert_eq!(renamed[0].tracks, "Night Bus, Glass Floor");
}

#[test]
fn two_saved_mixes_become_one() {
    let folder = Folder::new();
    for (name, note) in [("Alpha", 55.0), ("Bravo", 65.4), ("Charlie", 49.0)] {
        wav(&folder.music().join(format!("{name}.wav")), 124.0, note);
    }
    let mut desk = Desk::open(&folder);
    desk.studio.add_folder(folder.music());
    desk.until("analysed", |d| {
        d.rows.len() == 3 && d.rows.iter().all(|r| r.bpm.is_some())
    });
    desk.until("quiet", |d| d.studio.status().scanning.is_none());

    // Alpha into Bravo, then Bravo into Charlie from further on.
    desk.studio.request(Request::Load { deck: 1, row: 0 });
    desk.studio.request(Request::Load { deck: 2, row: 1 });
    desk.until("loaded", |d| d.titles.iter().all(Option::is_some));
    desk.act(Action::shared(Control::Crossfader, 0.5));
    desk.studio.request(Request::Record(true));
    desk.act(Action::deck(1, Control::Play, 1.0));
    desk.hear(2.0);
    desk.act(Action::deck(2, Control::Play, 1.0));
    desk.hear(3.0);
    desk.act(Action::deck(1, Control::Play, 0.0));
    desk.hear(3.0);
    desk.studio.request(Request::Record(false));
    desk.studio.request(Request::Load { deck: 1, row: 2 });
    desk.until("loaded", |d| d.titles[0].as_deref() == Some("Charlie"));
    desk.act(Action::deck(2, Control::Seek, 20.0));
    std::thread::sleep(Duration::from_millis(5));
    desk.studio.request(Request::Record(true));
    desk.hear(4.0);
    desk.act(Action::deck(1, Control::Play, 1.0));
    desk.hear(3.0);
    desk.act(Action::deck(2, Control::Play, 0.0));
    let last = desk.hear(2.0);
    desk.studio.request(Request::Record(false));
    desk.look();
    assert_eq!((desk.mixes, desk.message()), (2, None));

    // The newest is first in the list. The wrong way round, they don't fit.
    desk.studio.request(Request::Join {
        first: 0,
        second: 1,
    });
    assert_eq!(
        desk.studio.status().busy.as_deref(),
        Some("Joining the mixes")
    );
    desk.until("refused", |d| d.studio.status().busy.is_none());
    let told = desk.message().unwrap();
    assert!(told.contains("ends with Charlie, but the second starts with Alpha"));
    desk.studio.request(Request::Join {
        first: 1,
        second: 0,
    });
    desk.until("joined", |d| d.mixes == 3);

    // It plays from the first track to the last, and Bravo from 6 to 20
    // seconds in between.
    desk.studio.request(Request::Replay { mix: 0, from: 0.0 });
    desk.until("replaying", |d| d.studio.status().replay.is_some());
    let replay = desk.studio.status().replay.unwrap();
    assert!(replay.title.starts_with("Set, "), "{}", replay.title);
    assert!((25.0..33.0).contains(&replay.length), "{}", replay.length);
    desk.studio.request(Request::StopReplay);
    let from = replay.length - 2.0;
    desk.studio.request(Request::Replay { mix: 0, from });
    desk.until("replaying", |d| d.studio.status().replay.is_some());
    assert_eq!(desk.titles[0].as_deref(), Some("Charlie"));
    let again = desk.hear(1.0);
    let loud = |s: &[f32]| (s.iter().map(|v| v * v).sum::<f32>() / s.len() as f32).sqrt();
    let (now, then) = (loud(&again), loud(&last[..again.len()]));
    assert!((now - then).abs() < 0.1 * then, "{now} {then}");
}

#[test]
fn a_mix_becomes_an_audio_file() {
    let folder = Folder::new();
    let (night, glass) = (
        folder.music().join("Night Bus.wav"),
        folder.music().join("Glass Floor.wav"),
    );
    wav(&night, 124.0, 55.0);
    wav(&glass, 124.0, 65.4);
    let mut desk = Desk::open(&folder);
    desk.studio.add_folder(folder.music());
    desk.until("analysed", |d| {
        d.rows.len() == 2 && d.rows.iter().all(|r| r.bpm.is_some())
    });
    desk.until("quiet", |d| d.studio.status().scanning.is_none());
    desk.studio.request(Request::Load { deck: 1, row: 1 });
    desk.studio.request(Request::Load { deck: 2, row: 0 });
    desk.until("loaded", |d| d.titles.iter().all(Option::is_some));

    // The mix starts partway through the session.
    desk.act(Action::shared(Control::Crossfader, 0.5));
    desk.act(Action::deck(1, Control::Play, 1.0));
    desk.hear(1.3);
    desk.studio.request(Request::Record(true));
    let mut heard = desk.hear(1.0);
    for action in [
        Action::deck(2, Control::Play, 1.0),
        Action::deck(1, Control::EqLow, 0.2),
    ] {
        desk.studio.request(Request::Action(action));
        heard.extend(desk.hear(1.0));
    }
    desk.studio.request(Request::Record(false));
    desk.look();
    desk.studio.request(Request::RenameMix {
        mix: 0,
        title: "Warm-up: 1/2".into(),
    });
    desk.look();
    assert_eq!((desk.mixes, desk.message()), (1, None));

    let (saved, name) = desk.studio.to_export(0).unwrap();
    assert_eq!(name, "Warm-up- 1-2.wav");
    let out = folder.0.join("out");
    fs::create_dir(&out).unwrap();
    let file = out.join(name);
    fs::write(&file, "old").unwrap();
    let words = |d: &mut Desk| d.studio.status().export.map_or(String::new(), |e| e.words);
    let running = |d: &mut Desk| d.studio.status().export.is_some_and(|e| e.done.is_some());

    // Called off at once, it leaves the file that was there.
    desk.studio.export(saved.clone(), file.clone());
    assert!(words(&mut desk).starts_with("Exporting Warm-up: 1/2, "));
    desk.studio.request(Request::CancelExport);
    assert_eq!(words(&mut desk), "Cancelling the export");
    desk.until("called off", |d| !running(d));
    assert_eq!((words(&mut desk), desk.message()), (String::new(), None));
    assert_eq!(fs::read(&file).unwrap(), b"old");

    // The decks go on, and so does recording.
    desk.studio.export(saved.clone(), file.clone());
    desk.studio.request(Request::Record(true));
    desk.until("exported", |d| !running(d));
    desk.studio.request(Request::Record(false));
    desk.look();
    assert_eq!((desk.mixes, desk.message()), (2, None));
    assert_eq!(
        words(&mut desk),
        "Saved as Warm-up- 1-2.wav in the folder out"
    );
    assert_eq!(fs::read_dir(&out).unwrap().count(), 1);

    // It is what the DJ heard while recording it, sample for sample.
    let bytes = fs::read(&file).unwrap();
    let (head, sound) = bytes.split_at(44);
    assert_eq!(head[24..28], SAMPLE_RATE.to_le_bytes());
    assert_eq!(sound.len(), heard.len() * 3);
    let loudest = heard.iter().fold(0.0f32, |a, v| a.max(v.abs()));
    assert!(loudest > 0.3, "{loudest}");
    for (i, (b, was)) in sound.chunks(3).zip(&heard).enumerate() {
        let is = i32::from_le_bytes([0, b[0], b[1], b[2]]) >> 8;
        let off = f64::from(is) - f64::from(*was) * 8_388_608.0;
        assert!(off.abs() <= 0.5, "sample {i}: {is} for {was}");
    }

    // Without its music there is no file, and the old one stays.
    wav(&night, 124.0, 49.0);
    desk.studio.export(saved.clone(), file.clone());
    desk.until("refused", |d| d.message().is_some());
    let told = desk.message().unwrap();
    assert!(told.contains("Night Bus has changed"), "{told}");
    fs::remove_file(&glass).unwrap();
    fs::remove_file(&night).unwrap();
    desk.studio.export(saved, out.join("new.wav"));
    desk.until("refused", |d| d.message().is_some_and(|m| m != told));
    let told = desk.message().unwrap();
    assert!(told.contains("Night Bus"), "{told}");
    assert!(fs::read(&file).unwrap() == bytes);
    assert_eq!(fs::read_dir(&out).unwrap().count(), 1);
}

#[test]
fn a_recorded_mix_gets_notes_on_the_screen() {
    let folder = Folder::new();
    for (name, note) in [("Alpha", 55.0), ("Bravo", 65.4)] {
        wav(&folder.music().join(format!("{name}.wav")), 124.0, note);
    }
    let mut desk = Desk::open(&folder);
    desk.studio.add_folder(folder.music());
    desk.until("analysed", |d| {
        d.rows.len() == 2 && d.rows.iter().all(|r| r.bpm.is_some())
    });
    desk.until("quiet", |d| d.studio.status().scanning.is_none());
    desk.studio.request(Request::Load { deck: 1, row: 0 });
    desk.studio.request(Request::Load { deck: 2, row: 1 });
    desk.until("loaded", |d| d.titles.iter().all(Option::is_some));

    // Both from where they have bass, the second 45 ms behind.
    desk.act(Action::shared(Control::Crossfader, 0.5));
    desk.act(Action::deck(1, Control::Seek, 36.0));
    desk.act(Action::deck(2, Control::Seek, 36.0 - 0.045));
    desk.studio.request(Request::Record(true));
    for deck in [1, 2] {
        let play = Action::deck(deck, Control::Play, 1.0);
        desk.studio.request(Request::Action(play));
    }
    desk.hear(8.0);
    desk.act(Action::deck(1, Control::Play, 0.0));
    desk.hear(3.0);
    desk.studio.request(Request::Record(false));

    // From here on it is the app as it runs, but for the window itself.
    i_slint_backend_testing::init_no_event_loop();
    let Desk { studio, .. } = desk;
    let studio = Rc::new(RefCell::new(studio));
    let screen = Screen::new({
        let studio = studio.clone();
        move |request| studio.borrow_mut().request(request)
    })
    .unwrap();
    screen.show_mixes();
    segue::frame(&studio, &screen);
    screen.open_notes(0);
    let busy = studio.borrow_mut().status().busy;
    assert_eq!(busy.as_deref(), Some("Measuring the mix"));
    let started = Instant::now();
    while screen.notes().is_empty() {
        let message = studio.borrow_mut().status().message;
        assert!(started.elapsed() < Duration::from_secs(30), "{message:?}");
        std::thread::sleep(Duration::from_millis(5));
        segue::frame(&studio, &screen);
    }
    let notes = screen.notes();
    assert_eq!(notes.len(), 3, "{notes:?}");
    assert!(notes[0].contains("Alpha into Bravo"), "{notes:?}");
    // No effect was on, and that was looked at.
    assert!(!notes[0].contains("effects not measured"), "{notes:?}");
    let has = |words: &str| notes.iter().any(|n| n.contains(words));
    assert!(has("Both basslines played together for 8 s"), "{notes:?}");
    // With why it matters and what to do.
    assert!(has("sound muddy"), "{notes:?}");
    assert!(has("Swap both as a phrase begins."), "{notes:?}");
    // The analysis may put the beats a little off.
    let behind = |ms: u32| {
        has(&format!(
            "The new track ran {ms} ms behind the old one for 8 s"
        ))
    };
    assert!((40..=50).any(behind), "{notes:?}");

    // A click on the last one replays the mix from there.
    screen.replay_note(2);
    let started = Instant::now();
    while studio.borrow().booth().replaying().is_none() {
        assert!(started.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(5));
        segue::frame(&studio, &screen);
    }
    assert_eq!(studio.borrow_mut().status().message, None);
}

#[test]
fn a_corrected_label_reaches_the_suggestion_and_the_notes() {
    let folder = Folder::new();
    for (name, note) in [("Alpha", 55.0), ("Bravo", 65.4)] {
        wav(&folder.music().join(format!("{name}.wav")), 124.0, note);
    }
    let mut desk = Desk::open(&folder);
    desk.studio.add_folder(folder.music());
    desk.until("analysed", |d| {
        d.rows.len() == 2 && d.rows.iter().all(|r| r.bpm.is_some())
    });
    desk.until("quiet", |d| d.studio.status().scanning.is_none());

    // From here on it is the app as it runs, but for the window itself.
    i_slint_backend_testing::init_no_event_loop();
    let Desk { studio, .. } = desk;
    let source = studio.booth().source();
    let studio = Rc::new(RefCell::new(studio));
    let screen = Screen::new({
        let studio = studio.clone();
        move |request| studio.borrow_mut().request(request)
    })
    .unwrap();
    let size = slint::LogicalSize::new(1440.0, 900.0);
    screen.window().set_size(size);
    screen.window().show().unwrap();
    let hear = |seconds: f64| {
        let mut sound = vec![0.0; (seconds * f64::from(SAMPLE_RATE)) as usize * 2];
        for part in sound.chunks_mut(512) {
            (source.lock().unwrap())(part, 2);
        }
    };
    let until = |what: &str, so: &dyn Fn() -> bool| {
        let started = Instant::now();
        loop {
            segue::frame(&studio, &screen);
            i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(1));
            if so() {
                return;
            }
            let message = studio.borrow_mut().status().message;
            assert!(
                started.elapsed() < Duration::from_secs(30),
                "never {what}: {message:?}"
            );
            hear(0.005);
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    let ask = |request| studio.borrow_mut().request(request);
    let act = |action| {
        ask(Request::Action(action));
        hear(0.02);
    };
    let there =
        |label: &str| ElementHandle::find_by_accessible_label(screen.elements(), label).next();
    let click = |label: &str| {
        let element = there(label).unwrap_or_else(|| panic!("no {label}"));
        element.mock_single_click(slint::platform::PointerEventButton::Left);
    };
    let label = |deck: u8, plays: &str| {
        // The name is openDJ's guess, so it isn't looked at.
        let all = ElementHandle::find_by_element_type_name(screen.elements(), "Press");
        let labels = all.filter_map(|e| e.accessible_label());
        let start = format!("Deck {deck} section: ");
        let end = format!("{plays}. Click to correct.");
        let mut labels = labels.filter(|l| l.starts_with(&start) && l.ends_with(&end));
        labels.next().map(String::from)
    };
    segue::frame(&studio, &screen);
    for deck in [1, 2] {
        let row = usize::from(deck) - 1;
        ask(Request::Load { deck, row });
    }
    until("loaded", &|| {
        let views = studio.borrow().views().0;
        views.iter().all(|d| d.loaded)
    });

    // Both from where they have bass.
    act(Action::shared(Control::Crossfader, 0.5));
    for deck in [1, 2] {
        act(Action::deck(deck, Control::Seek, 36.0));
    }
    until("labelled", &|| {
        label(1, "Drums and bass").is_some() && label(2, "Drums and bass").is_some()
    });
    ask(Request::Record(true));
    for deck in [1, 2] {
        ask(Request::Action(Action::deck(deck, Control::Play, 1.0)));
    }
    hear(8.0);
    let clash = "Suggestion: Both basslines are playing. Turn down the low on deck";
    let advice = || {
        let all = ElementHandle::find_by_element_type_name(screen.elements(), "Rectangle");
        let mut labels = all.filter_map(|e| e.accessible_label());
        labels.any(|l| l.starts_with(clash))
    };
    until("advised", &advice);
    ask(Request::Record(false));
    segue::frame(&studio, &screen);
    screen.show_mixes();
    screen.open_notes(0);
    let told = |words: &str| screen.notes().iter().any(|n| n.contains(words));
    until("measured", &|| !screen.notes().is_empty());
    assert!(
        told("Both basslines played together"),
        "{:?}",
        screen.notes()
    );

    // The first track's bass was only a deep kick, says the DJ.
    click(&label(1, "Drums and bass").unwrap());
    segue::frame(&studio, &screen);
    click("Bass plays in this section");
    until("corrected", &|| label(1, "Drums only").is_some());
    assert!(label(2, "Drums and bass").is_some(), "another track");
    // Work in progress takes the suggestion's place for a moment.
    until("quiet", &|| studio.borrow_mut().status().busy.is_none());
    segue::frame(&studio, &screen);
    assert!(!advice(), "one bassline is no clash");
    assert!(!screen.notes().is_empty());
    assert!(!told("Both basslines"), "{:?}", screen.notes());

    // A replay of the mix shows it too.
    ask(Request::Replay { mix: 0, from: 0.0 });
    until("replaying", &|| {
        studio.borrow().booth().replaying().is_some()
    });
    until("labelled", &|| label(1, "Drums only").is_some());
    assert!(label(2, "Drums and bass").is_some());
    ask(Request::StopReplay);
    until("back", &|| studio.borrow().booth().replaying().is_none());

    // And back to what Segue measured.
    until("labelled", &|| label(1, "Drums only").is_some());
    click(&label(1, "Drums only").unwrap());
    segue::frame(&studio, &screen);
    click("Undo my change");
    until("undone", &|| label(1, "Drums and bass").is_some());
    until("measured", &|| told("Both basslines played together"));
    until("advised", &advice);
    assert_eq!(studio.borrow_mut().status().message, None);
}

#[test]
fn a_replay_ends_with_its_mix_and_can_be_called_off() {
    let folder = Folder::new();
    let mut desk = Desk::open(&folder);
    desk.studio.request(Request::Record(true));
    desk.hear(0.5);
    desk.studio.request(Request::Record(false));
    desk.look();
    desk.studio.request(Request::Replay { mix: 0, from: 0.0 });
    desk.until("replaying", |d| d.studio.status().replay.is_some());
    desk.until("over", |d| d.studio.status().replay.is_none());

    desk.studio.request(Request::Replay { mix: 0, from: 0.0 });
    desk.studio.request(Request::StopReplay);
    desk.until("ready", |d| d.studio.status().busy.is_none());
    assert!(desk.studio.status().replay.is_none());
}

#[test]
fn hot_cues_are_there_the_next_time() {
    let folder = Folder::new();
    wav(&folder.music().join("Night Bus.wav"), 124.0, 55.0);
    let mut desk = Desk::open(&folder);
    desk.studio.add_folder(folder.music());
    desk.until("listed", |d| d.rows.len() == 1);
    desk.studio.request(Request::Load { deck: 1, row: 0 });
    desk.until("loaded", |d| d.titles[0].is_some());
    desk.act(Action::deck(1, Control::Seek, 5.0));
    desk.act(Action::deck(1, Control::HotCue, 2.0));
    let set = desk.studio.views().0[0].hot_cues;
    assert!((set[1].unwrap() - 5.0).abs() < 0.3, "{set:?}");
    let started = Instant::now();
    desk.until("settled", |_| started.elapsed() > Duration::from_secs(1));
    drop(desk);

    let mut desk = Desk::open(&folder);
    desk.until("listed", |d| d.rows.len() == 1);
    desk.studio.request(Request::Load { deck: 2, row: 0 });
    desk.until("loaded", |d| d.titles[1].is_some());
    let again = desk.studio.views().0[1].hot_cues;
    assert!(
        (again[1].unwrap() - set[1].unwrap()).abs() < 1e-6,
        "{again:?}"
    );
}

#[test]
fn a_mix_without_its_music_says_what_is_missing() {
    let folder = Folder::new();
    let file = folder.music().join("Night Bus.wav");
    wav(&file, 124.0, 55.0);
    let mut desk = Desk::open(&folder);
    desk.studio.add_folder(folder.music());
    desk.until("listed", |d| d.rows.len() == 1);
    desk.studio.request(Request::Load { deck: 1, row: 0 });
    desk.until("loaded", |d| d.titles[0].is_some());
    desk.studio.request(Request::Record(true));
    desk.hear(0.2);
    desk.studio.request(Request::Record(false));
    desk.look();
    fs::remove_file(file).unwrap();
    desk.studio.request(Request::Replay { mix: 0, from: 0.0 });
    desk.until("refused", |d| d.message().is_some());
    assert!(
        desk.message().unwrap().contains("Night Bus"),
        "{:?}",
        desk.message()
    );
    assert!(desk.studio.status().replay.is_none());
}

#[test]
fn two_takes_of_a_blend_are_compared_on_the_screen() {
    let folder = Folder::new();
    for (name, note) in [("Alpha", 55.0), ("Bravo", 65.4), ("Charlie", 49.0)] {
        wav(&folder.music().join(format!("{name}.wav")), 124.0, note);
    }
    let mut desk = Desk::open(&folder);
    desk.studio.add_folder(folder.music());
    desk.until("analysed", |d| {
        d.rows.len() == 3 && d.rows.iter().all(|r| r.bpm.is_some())
    });
    desk.until("quiet", |d| d.studio.status().scanning.is_none());

    // Alpha into another, from where both have bass: how far behind it is, and
    // whether its bass is down.
    let take = |desk: &mut Desk, row: usize, late: f64, low: f64| {
        desk.studio.request(Request::Load { deck: 1, row: 0 });
        desk.studio.request(Request::Load { deck: 2, row });
        let title = desk.rows[row].title.clone();
        desk.until("loaded", |d| {
            // The titles alone may still be from the last take.
            d.studio.status().busy.is_none() && d.titles[1].as_ref() == Some(&title)
        });
        desk.act(Action::shared(Control::Crossfader, 0.5));
        desk.act(Action::deck(2, Control::EqLow, low));
        desk.act(Action::deck(1, Control::Seek, 36.0));
        desk.act(Action::deck(2, Control::Seek, 36.0 - late));
        // Mixes are numbered by the millisecond.
        std::thread::sleep(Duration::from_millis(5));
        desk.studio.request(Request::Record(true));
        for deck in [1, 2] {
            let play = Action::deck(deck, Control::Play, 1.0);
            desk.studio.request(Request::Action(play));
        }
        desk.hear(8.0);
        desk.act(Action::deck(1, Control::Play, 0.0));
        desk.hear(3.0);
        desk.studio.request(Request::Record(false));
        desk.act(Action::deck(2, Control::Play, 0.0));
        assert_eq!(desk.message(), None);
    };
    take(&mut desk, 1, 0.060, 0.0);
    take(&mut desk, 1, 0.0, 0.5);
    // Another blend, so this one isn't offered. Its music is gone too, which
    // is no reason to stop looking.
    take(&mut desk, 2, 0.0, 0.5);
    fs::remove_file(folder.music().join("Charlie.wav")).unwrap();

    // From here on it is the app as it runs, but for the window itself.
    i_slint_backend_testing::init_no_event_loop();
    let Desk { studio, .. } = desk;
    let studio = Rc::new(RefCell::new(studio));
    let screen = Screen::new({
        let studio = studio.clone();
        move |request| studio.borrow_mut().request(request)
    })
    .unwrap();
    let until = |what: &str, so: &dyn Fn() -> bool| {
        let started = Instant::now();
        while !so() {
            // One would be gone again before the time is up.
            let message = studio.borrow_mut().status().message;
            assert_eq!(message, None, "not {what}");
            assert!(started.elapsed() < Duration::from_secs(30), "never {what}");
            std::thread::sleep(Duration::from_millis(5));
            segue::frame(&studio, &screen);
        }
    };
    screen.show_mixes();
    segue::frame(&studio, &screen);
    // The newest is first in the list.
    screen.open_notes(1);
    until("measured", &|| !screen.notes().is_empty());
    screen.open_takes();
    until("found", &|| studio.borrow_mut().status().busy.is_none());
    let takes = screen.takes();
    assert_eq!(takes.len(), 1, "{takes:?}");
    assert!(takes[0].ends_with("Alpha into Bravo"), "{takes:?}");
    assert_eq!(studio.borrow_mut().status().message, None);

    screen.open_take(0);
    let lines = screen.comparison();
    let heading = "Alpha into Bravo. . . Beats closer, basslines overlap longer";
    assert_eq!(lines[0], heading, "{lines:?}");
    assert!(
        lines[1].starts_with("Beats. ") && lines[1].ends_with("Better"),
        "{lines:?}"
    );
    assert_eq!(
        lines[2],
        "Basslines. Never overlapped. Overlapped for 8 s. Worse"
    );
    // Everything else was the same in both.
    let rest = &lines[3..];
    assert_eq!(rest.len(), 6, "{lines:?}");
    let changed = |l: &&String| l.ends_with("Better") || l.ends_with("Worse");
    assert_eq!(rest.iter().find(changed), None);

    // Each side replays its own take: the older one is the last in the list.
    let ids: Vec<u64> = {
        let studio = studio.borrow();
        let (mixes, _) = studio.booth().shelf().mixes().unwrap();
        mixes.iter().map(|m| m.id).collect()
    };
    for (side, id) in [(0, ids[2]), (1, ids[1])] {
        screen.replay_take(2, side);
        until("replaying", &|| {
            let replay = studio.borrow().booth().replaying();
            replay.is_some_and(|(mix, _)| mix.id == id)
        });
    }
    assert_eq!(studio.borrow_mut().status().message, None);

    // The DJ says that Alpha has no bass at all, and then takes it back. The
    // comparison that is open follows.
    studio.borrow_mut().request(Request::StopReplay);
    let alpha = studio.borrow().booth().deck(1).unwrap();
    let mut heard = segue_library::measured_sections(&alpha.track);
    heard.retain(|s| s.bass);
    assert!(!heard.is_empty());
    for section in &heard {
        let section = segue_library::Section {
            bass: false,
            ..section.clone()
        };
        studio
            .borrow_mut()
            .request(Request::Correct { deck: 1, section });
    }
    until("compared again", &|| {
        screen.comparison()[0].ends_with(". Beats closer")
    });
    let never = "Basslines. Never overlapped. Never overlapped. About the same";
    assert!(screen.comparison().iter().any(|l| l == never));
    until("found again", &|| {
        studio.borrow_mut().status().busy.is_none()
    });
    assert_eq!(screen.takes(), takes);
    for &segue_library::Section { start, end, .. } in &heard {
        let undo = Request::UndoCorrection {
            deck: 1,
            start,
            end,
        };
        studio.borrow_mut().request(undo);
    }
    until("compared as before", &|| screen.comparison() == lines);
    until("quiet", &|| studio.borrow_mut().status().busy.is_none());

    // The one without its music says so, and closes what was open on it.
    screen.open_notes(0);
    screen.open_takes();
    let started = Instant::now();
    while studio.borrow_mut().status().message.is_none() {
        assert!(started.elapsed() < Duration::from_secs(30));
        std::thread::sleep(Duration::from_millis(5));
        segue::frame(&studio, &screen);
    }
    let message = studio.borrow_mut().status().message.unwrap();
    assert!(message.contains("Charlie"), "{message}");
    assert_eq!(screen.takes(), [""; 0]);
}
