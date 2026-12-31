//! Joins the decks, the library, the sound card, the controller and the saved
//! mixes. It knows nothing of the window, so it can be tested without one.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use segue_booth::Booth;
use segue_coach::Blend;
use segue_controllers::{Connection, Event};
use segue_library::{measured_sections, Column, Entry, Library, Section, Sort};
use segue_mixes::{Saved, Shelf};
use segue_output::Output;
use segue_player::{DeckView, MixerView, OnDeck, Tracks};

use crate::export::{self, Exports};
use crate::screen::{MixRow, Replaying, Request, Row, Status, TrackInfo};
use crate::settings;
use crate::takes::{Found, Next, Search, Sift, Sifted, Sifter};

/// Every mix is made at this rate, so that any of them can be replayed
/// whatever sound card is plugged in. It is what most music is sold at.
pub const SAMPLE_RATE: u32 = 44_100;
/// Found in the names of the FLX4's sound card and MIDI port.
const FLX4: &str = "DDJ-FLX4";
/// How long a problem stays on the screen.
const SHOW: Duration = Duration::from_secs(8);
/// Hot cues are saved once they have stayed the same for this long.
const SETTLE: Duration = Duration::from_millis(600);

type Cues = [Option<f64>; 8];

/// Work that reads whole files, done one at a time and in order.
enum Fetch {
    Load {
        deck: u8,
        id: i64,
    },
    Cues {
        audio: String,
        cues: Cues,
    },
    Replay {
        saved: Box<Saved>,
        from: f64,
        turn: u64,
    },
}

/// Two mixes to make into one, in this order.
struct Join {
    mixes: [Saved; 2],
    title: String,
}

/// What other threads have to tell.
enum News {
    Event(Event),
    Problem(String),
    Library,
    Scanning(Option<String>),
    /// Loading or getting a replay ready has finished.
    Fetched,
    /// Joining two mixes has finished.
    Joined,
    /// Measuring this mix has finished, or failed.
    /// With how many corrections to sections there were when it started.
    Measured(u64, Result<Arc<Vec<Blend>>, String>, u64),
    /// It is known which mixes may have a blend in common with another.
    Sifted(Sifted),
}

/// What changed since the last look, for the screen.
#[derive(Default)]
pub struct Changes {
    pub rows: Option<Vec<Row>>,
    pub mixes: Option<Vec<MixRow>>,
    /// Mixes that were measured, by their [`MixRow::id`], and the blends in
    /// each. `None` if it couldn't be done.
    pub notes: Vec<(u64, Option<Arc<Vec<Blend>>>)>,
    /// Other takes of the blends in a mix, as far as they were found.
    pub takes: Option<Found>,
    /// Decks whose track changed, counting from 1.
    pub tracks: Vec<(u8, Option<Arc<TrackInfo>>)>,
    /// Decks whose track has other section labels now, and all of them.
    pub sections: Vec<(u8, Vec<Section>)>,
    /// Steps the browse knob was turned.
    pub browse: i32,
    /// Decks whose LOAD button was pressed.
    pub load: Vec<u8>,
}

struct Deck {
    on: Option<OnDeck>,
    cues: Cues,
    /// When the cues last changed, if they aren't saved yet.
    changed: Option<Instant>,
    /// Whether a section was corrected since the screen was last told.
    corrected: bool,
}

pub struct Studio {
    // Dropped in this order: the controller and the sound stop first.
    connection: Option<Connection>,
    output: Option<Output>,
    booth: Option<Arc<Booth>>,
    folder: PathBuf,
    library: Arc<Library>,
    fetch: Option<Sender<Fetch>>,
    look: Option<Sender<PathBuf>>,
    join: Option<Sender<Join>>,
    measure: Option<Sender<Saved>>,
    exports: Exports,
    sift: Option<Sender<Sift>>,
    threads: Vec<JoinHandle<()>>,
    closing: Arc<AtomicBool>,
    news: Receiver<News>,
    tell: Sender<News>,

    search: String,
    entries: Vec<Entry>,
    mixes: Vec<Saved>,
    decks: [Deck; 2],
    rows_changed: bool,
    mixes_changed: bool,
    problem: Option<(String, Instant)>,
    scanning: Option<String>,
    fetching: usize,
    joining: usize,
    measuring: usize,
    /// The other takes that are being looked for, or were.
    takes: Option<Search>,
    /// Counts replays asked for and stopped, so that one that took a while to
    /// get ready isn't started after the DJ gave up on it.
    turn: Arc<AtomicU64>,
    /// Counts corrections to sections, which can change what a mix's notes say.
    corrections: Arc<AtomicU64>,
}

impl Studio {
    /// Opens everything kept in `folder`. Without `hardware` there is no sound
    /// and no controller.
    pub fn open(folder: &Path, hardware: bool) -> Result<Self, String> {
        let library = Arc::new(Library::open(folder).map_err(|e| e.to_string())?);
        let shelf = Shelf::open(folder).map_err(|e| e.to_string())?;
        let booth = Arc::new(Booth::open(SAMPLE_RATE, shelf)?);
        let (tell, news) = mpsc::channel();
        let closing = Arc::new(AtomicBool::new(false));
        let turn = Arc::new(AtomicU64::new(0));
        let corrections = Arc::new(AtomicU64::new(0));

        let (fetch, jobs) = mpsc::channel();
        let fetcher = Fetcher {
            booth: booth.clone(),
            library: library.clone(),
            tell: tell.clone(),
            turn: turn.clone(),
            ready: None,
        };
        let (look, folders) = mpsc::channel();
        let looker = Looker {
            library: library.clone(),
            tell: tell.clone(),
            closing: closing.clone(),
        };
        let (join, joins) = mpsc::channel();
        let joiner = Joiner {
            booth: booth.clone(),
            library: library.clone(),
            tell: tell.clone(),
            closing: closing.clone(),
        };
        let (measure, played) = mpsc::channel();
        let coach = Coach {
            booth: booth.clone(),
            library: library.clone(),
            tell: tell.clone(),
            closing: closing.clone(),
            corrections: corrections.clone(),
            seen: 0,
            known: BTreeMap::new(),
        };
        let (sift, mixes) = mpsc::channel();
        let sifter = Sifter {
            booth: booth.clone(),
            closing: closing.clone(),
        };
        let sifted = tell.clone();
        let threads = vec![
            thread("takes", move || {
                sifter.run(&mixes, |s| _ = sifted.send(News::Sifted(s)));
            })?,
            thread("coach", move || coach.run(&played))?,
            thread("joiner", move || joiner.run(&joins))?,
            thread("tracks", move || fetcher.run(&jobs))?,
            thread("library", move || looker.run(&folders))?,
        ];

        let mut studio = Self {
            connection: None,
            output: None,
            booth: Some(booth.clone()),
            folder: folder.into(),
            library,
            fetch: Some(fetch),
            look: Some(look),
            join: Some(join),
            measure: Some(measure),
            exports: Exports::default(),
            sift: Some(sift),
            threads,
            closing,
            news,
            tell,
            search: String::new(),
            entries: Vec::new(),
            mixes: Vec::new(),
            decks: [(); 2].map(|()| Deck {
                on: None,
                cues: [None; 8],
                changed: None,
                corrected: false,
            }),
            rows_changed: true,
            mixes_changed: true,
            problem: None,
            scanning: None,
            fetching: 0,
            joining: 0,
            measuring: 0,
            takes: None,
            turn,
            corrections,
        };
        if hardware {
            let chosen = settings::output(folder);
            studio.output = Some(Output::start(SAMPLE_RATE, FLX4, chosen, booth.source()));
            studio.connect(booth);
        }
        Ok(studio)
    }

    fn connect(&mut self, booth: Arc<Booth>) {
        let tell = self.tell.clone();
        let monitor = {
            let booth = booth.clone();
            move || booth.monitor()
        };
        let mut seen = false;
        self.connection = Some(Connection::open(monitor, move |event| match event {
            Event::Action(action) => _ = booth.send_from_controller(action),
            // The first time, the knobs are right and the screen is wrong.
            Event::Connected if !seen => seen = true,
            Event::Connected => booth.controller_returned(),
            other => _ = tell.send(News::Event(other)),
        }));
    }

    pub fn booth(&self) -> &Booth {
        self.booth.as_ref().expect("open until dropped")
    }

    /// Does what the DJ asked for on the screen.
    pub fn request(&mut self, request: Request) {
        let result = match request {
            Request::Action(action) => {
                self.booth().send(action);
                Ok(())
            }
            Request::Load { deck, row } => {
                self.load(deck, row);
                Ok(())
            }
            Request::Search(text) => {
                self.search = text;
                self.rows_changed = true;
                Ok(())
            }
            // Only the window can ask which folder.
            Request::AddFolder => Ok(()),
            Request::Output(name) => {
                if let Some(output) = &self.output {
                    output.choose(&name);
                }
                settings::keep_output(&self.folder, &name)
                    .map_err(|e| format!("The sound output wasn't remembered: {e}"))
            }
            Request::Record(true) => self.booth().record(&title("Mix")),
            Request::Record(false) => {
                self.mixes_changed = true;
                self.booth().stop_recording().map(|_| ())
            }
            Request::Replay { mix, from } => {
                self.replay(mix, from);
                Ok(())
            }
            Request::StopReplay => {
                self.turn.fetch_add(1, Ordering::Relaxed);
                self.booth().stop_replay();
                Ok(())
            }
            Request::TakeOver => {
                self.turn.fetch_add(1, Ordering::Relaxed);
                self.booth().take_over()
            }
            Request::RenameMix { mix, title } => self.rename(mix, &title),
            Request::Join { first, second } => {
                self.join(first, second);
                Ok(())
            }
            // Only the window can ask what to call the file.
            Request::Export { .. } => Ok(()),
            Request::CancelExport => {
                self.exports.cancel();
                Ok(())
            }
            Request::Notes { mix } => {
                if let Some(saved) = self.mixes.get(mix).cloned() {
                    self.measure(saved);
                }
                Ok(())
            }
            Request::Takes { mix } => {
                if let Some(saved) = self.mixes.get(mix).cloned() {
                    self.takes = Some(Search::new(&saved, &self.mixes));
                    self.measure(saved);
                }
                Ok(())
            }
            Request::StopTakes => {
                self.takes = None;
                Ok(())
            }
            Request::Correct { deck, section } => self.correct(deck, |library, on| {
                library.correct(&on.audio, &on.track, &section)
            }),
            Request::UndoCorrection { deck, start, end } => self.correct(deck, |library, on| {
                library.undo_correction(&on.audio, start, end)
            }),
        };
        if let Err(problem) = result {
            self.say(problem);
        }
    }

    pub fn load(&mut self, deck: u8, row: usize) {
        let Some(id) = self.entries.get(row).map(|e| e.id) else {
            return;
        };
        self.fetch(Fetch::Load { deck, id });
    }

    /// Adds a folder of music and starts reading it.
    pub fn add_folder(&mut self, folder: PathBuf) {
        if let Some(look) = &self.look {
            _ = look.send(folder);
        }
    }

    fn replay(&mut self, mix: usize, from: f64) {
        let Some(saved) = self.mixes.get(mix).cloned() else {
            return;
        };
        let turn = self.turn.fetch_add(1, Ordering::Relaxed) + 1;
        self.fetch(Fetch::Replay {
            saved: Box::new(saved),
            from,
            turn,
        });
    }

    fn join(&mut self, first: usize, second: usize) {
        let mix = |i: usize| self.mixes.get(i).cloned();
        let (Some(first), Some(second), Some(join)) = (mix(first), mix(second), &self.join) else {
            return;
        };
        let job = Join {
            mixes: [first, second],
            title: title("Set"),
        };
        if join.send(job).is_ok() {
            self.joining += 1;
        }
    }

    /// A mix to export, by its place in the list, and a name for its file.
    pub fn to_export(&self, mix: usize) -> Option<(Saved, String)> {
        let saved = self.mixes.get(mix)?;
        Some((saved.clone(), export::file_name(&saved.title)))
    }

    /// Starts writing a mix to an audio file, in place of any that is there.
    pub fn export(&mut self, saved: Saved, to: PathBuf) {
        let booth = self.booth.as_ref().expect("open until dropped");
        let started = self.exports.start(booth, &self.library, saved, to);
        if let Err(problem) = started {
            self.say(problem);
        }
    }

    fn measure(&mut self, mix: Saved) {
        if self.measure.as_ref().is_some_and(|m| m.send(mix).is_ok()) {
            self.measuring += 1;
        }
    }

    /// Goes on looking for other takes.
    fn look_on(&mut self, next: Option<Next>) {
        match (next, &self.sift) {
            (Some(Next::Measure(mix)), _) => self.measure(mix),
            (Some(Next::Sift(job)), Some(sift)) => _ = sift.send(job),
            _ => {}
        }
    }

    fn rename(&mut self, mix: usize, title: &str) -> Result<(), String> {
        let (Some(saved), title) = (self.mixes.get_mut(mix), title.trim()) else {
            return Ok(());
        };
        if title.is_empty() {
            return Ok(());
        }
        self.mixes_changed = true;
        let booth = self.booth.as_ref().expect("open until dropped");
        booth
            .shelf()
            .rename(saved, title)
            .map_err(|e| e.to_string())
    }

    /// Changes the section labels of the track on a deck, wherever it shows.
    fn correct(
        &mut self,
        deck: u8,
        change: impl FnOnce(&Library, &OnDeck) -> Result<(), segue_library::Error>,
    ) -> Result<(), String> {
        let deck = usize::from(deck).checked_sub(1);
        let Some(on) = deck.and_then(|i| self.decks.get(i)?.on.clone()) else {
            return Ok(());
        };
        change(&self.library, &on).map_err(|e| format!("The label wasn't saved: {e}"))?;
        self.corrections.fetch_add(1, Ordering::Relaxed);
        for deck in &mut self.decks {
            deck.corrected |= deck.on.as_ref().is_some_and(|d| d.audio == on.audio);
        }
        if let Some(search) = &self.takes {
            let saved = self.mixes.iter().find(|m| m.id == search.mix()).cloned();
            if let Some(saved) = saved {
                self.takes = Some(search.again(&saved, &self.mixes));
                self.measure(saved);
            }
        }
        Ok(())
    }

    /// The parts of a track, as the DJ corrected them.
    fn sections(&mut self, on: &OnDeck) -> Vec<Section> {
        match self.library.sections(&on.audio, &on.track) {
            Ok(sections) => sections,
            Err(e) => {
                self.say(e.to_string());
                measured_sections(&on.track)
            }
        }
    }

    fn fetch(&mut self, job: Fetch) {
        if self.fetch.as_ref().is_some_and(|f| f.send(job).is_ok()) {
            self.fetching += 1;
        }
    }

    fn say(&mut self, problem: String) {
        self.problem = Some((problem, Instant::now()));
    }

    /// Takes in what happened since the last call. Call it for every frame.
    pub fn catch_up(&mut self) -> Changes {
        let mut changes = Changes::default();
        while let Ok(news) = self.news.try_recv() {
            match news {
                News::Event(Event::Browse(by)) => changes.browse += by,
                News::Event(Event::Load(deck)) => changes.load.push(deck),
                News::Event(_) => {}
                News::Problem(problem) => self.say(problem),
                News::Library => self.rows_changed = true,
                News::Scanning(text) => self.scanning = text,
                News::Fetched => self.fetching = self.fetching.saturating_sub(1),
                News::Joined => {
                    self.joining = self.joining.saturating_sub(1);
                    self.mixes_changed = true;
                }
                News::Measured(mix, blends, corrections) => {
                    self.measuring = self.measuring.saturating_sub(1);
                    // Whatever was corrected since is being measured again.
                    let old = corrections != self.corrections.load(Ordering::Relaxed);
                    let quiet = old || self.takes.as_ref().is_some_and(|s| s.asked_for(mix));
                    let blends = match blends {
                        Err(problem) if !quiet => {
                            self.say(problem);
                            None
                        }
                        blends => blends.ok(),
                    };
                    if let Some(search) = self.takes.as_mut().filter(|_| !old) {
                        let next = search.measured(mix, blends.as_ref());
                        changes.takes = Some(search.found());
                        self.look_on(next);
                    }
                    changes.notes.push((mix, blends));
                }
                News::Sifted(sifted) => {
                    if let Some(search) = &mut self.takes {
                        let next = search.sifted(sifted);
                        changes.takes = Some(search.found());
                        self.look_on(next);
                    }
                }
            }
        }
        if let Some(problem) = self.exports.catch_up() {
            self.say(problem);
        }
        // A replay ends where the mix does.
        if let Some((saved, at)) = self.booth().replaying() {
            if saved.seconds().is_some_and(|length| at >= length) {
                self.booth().stop_replay();
            }
        }
        if std::mem::take(&mut self.rows_changed) {
            let sort = Sort {
                by: Column::Title,
                descending: false,
            };
            match self.library.tracks(&self.search, sort) {
                Ok(entries) => self.entries = entries,
                Err(e) => self.say(e.to_string()),
            }
            changes.rows = Some(self.entries.iter().map(row).collect());
        }
        if std::mem::take(&mut self.mixes_changed) {
            match self.booth().shelf().mixes() {
                Ok((mixes, problems)) => {
                    self.mixes = mixes;
                    if let Some(problem) = problems.first() {
                        self.say(format!("A mix can't be read: {problem}"));
                    }
                }
                Err(e) => self.say(e.to_string()),
            }
            changes.mixes = Some(self.mixes.iter().map(mix_row).collect());
        }
        for i in 0..2 {
            if let Some(track) = self.follow(i) {
                changes.tracks.push((i as u8 + 1, track));
            } else if std::mem::take(&mut self.decks[i].corrected) {
                if let Some(on) = self.decks[i].on.clone() {
                    changes.sections.push((i as u8 + 1, self.sections(&on)));
                }
            }
        }
        changes
    }

    /// Notices a new track on a deck, and saves hot cues once they settle.
    fn follow(&mut self, i: usize) -> Option<Option<Arc<TrackInfo>>> {
        let number = i as u8 + 1;
        let booth = self.booth();
        let (on, cues) = (booth.deck(number), booth.monitor().deck(number).hot_cues);
        let live = booth.replaying().is_none();
        let same = match (&self.decks[i].on, &on) {
            (Some(a), Some(b)) => Arc::ptr_eq(&a.track, &b.track),
            (None, None) => true,
            _ => false,
        };
        if !same {
            let info = on.as_ref().map(|on| {
                let sections = self.sections(on);
                Arc::new(info(&on.track, sections))
            });
            self.decks[i] = Deck {
                on,
                cues,
                changed: None,
                corrected: false,
            };
            return Some(info);
        }
        let deck = &mut self.decks[i];
        if cues != deck.cues {
            deck.cues = cues;
            // The cues in an old mix aren't the ones to keep.
            deck.changed = live.then(Instant::now);
        }
        if deck.changed.is_some_and(|at| at.elapsed() >= SETTLE) {
            deck.changed = None;
            if let Some(on) = &deck.on {
                let audio = on.audio.clone();
                self.fetch(Fetch::Cues { audio, cues });
            }
        }
        None
    }

    /// The decks and the mixer, right now.
    pub fn views(&self) -> ([DeckView; 2], MixerView) {
        let monitor = self.booth().monitor();
        ([monitor.deck(1), monitor.deck(2)], monitor.mixer())
    }

    pub fn status(&mut self) -> Status {
        if self.problem.as_ref().is_some_and(|p| p.1.elapsed() > SHOW) {
            self.problem = None;
        }
        let output = self.output.as_ref().map(Output::status).unwrap_or_default();
        let replaying = self.booth().replaying();
        let looking = self.takes.as_ref().is_some_and(Search::looking);
        Status {
            controller: match &self.connection {
                Some(c) if c.connected() => FLX4.into(),
                _ => String::new(),
            },
            output: output.device.unwrap_or_default(),
            outputs: output.devices,
            headphones: output.headphones,
            message: self
                .booth()
                .problem()
                .or_else(|| self.problem.as_ref().map(|p| p.0.clone()))
                .or(output.problem),
            recording: self.booth().recording(),
            scanning: self.scanning.clone(),
            busy: match (self.fetching, self.joining, self.measuring) {
                (0, 0, _) if looking => Some("Looking for other takes".into()),
                (0, 0, 0) => None,
                (0, 0, _) => Some("Measuring the mix".into()),
                (0, _, _) => Some("Joining the mixes".into()),
                _ => Some("Getting it ready".into()),
            },
            export: self.exports.now(),
            replay: replaying.map(|(saved, at)| Replaying {
                id: saved.id,
                at,
                length: saved.seconds().unwrap_or(at),
                title: saved.title,
            }),
        }
    }
}

impl Drop for Studio {
    fn drop(&mut self) {
        self.connection = None;
        self.output = None;
        self.closing.store(true, Ordering::Relaxed);
        self.exports.close();
        // Without senders, the threads finish what they have and stop.
        self.fetch = None;
        self.look = None;
        self.join = None;
        self.measure = None;
        self.sift = None;
        for thread in self.threads.drain(..) {
            _ = thread.join();
        }
        // The last one: closes the session and saves a mix being recorded.
        self.booth = None;
    }
}

pub(crate) fn thread<T: Send + 'static>(
    name: &str,
    run: impl FnOnce() -> T + Send + 'static,
) -> Result<JoinHandle<T>, String> {
    std::thread::Builder::new()
        .name(name.into())
        .spawn(run)
        .map_err(|e| e.to_string())
}

/// Loads tracks and mixes.
struct Fetcher {
    booth: Arc<Booth>,
    library: Arc<Library>,
    tell: Sender<News>,
    turn: Arc<AtomicU64>,
    /// The last mix's tracks, so that jumping around in it is quick.
    ready: Option<(u64, Tracks)>,
}

impl Fetcher {
    fn run(mut self, jobs: &Receiver<Fetch>) {
        while let Ok(job) = jobs.recv() {
            let result = match job {
                Fetch::Load { deck, id } => self
                    .library
                    .load(id)
                    .map_err(|e| e.to_string())
                    .and_then(|(_, track)| self.booth.load(deck, track)),
                Fetch::Cues { audio, cues } => self.save_cues(&audio, cues),
                Fetch::Replay { saved, from, turn } => self.replay(&saved, from, turn),
            };
            if let Err(problem) = result {
                _ = self.tell.send(News::Problem(problem));
            }
            _ = self.tell.send(News::Library);
            _ = self.tell.send(News::Fetched);
        }
    }

    fn save_cues(&self, audio: &str, cues: Cues) -> Result<(), String> {
        // Gone from the library while it was on the deck.
        let Some(entry) = self.library.find(audio).map_err(|e| e.to_string())? else {
            return Ok(());
        };
        self.library
            .set_hot_cues(entry.id, cues)
            .map_err(|e| e.to_string())
    }

    fn replay(&mut self, saved: &Saved, from: f64, turn: u64) -> Result<(), String> {
        let wanted = || self.turn.load(Ordering::Relaxed) == turn;
        if !wanted() {
            return Ok(());
        }
        let tracks = match &self.ready {
            Some((id, tracks)) if *id == saved.id => tracks.clone(),
            _ => tracks_of(&self.booth, &self.library, &[saved])?,
        };
        self.booth.replay(saved, tracks.clone(), from)?;
        if !wanted() {
            self.booth.stop_replay();
        }
        self.ready = Some((saved.id, tracks));
        Ok(())
    }
}

/// Finds every track these mixes used.
pub(crate) fn tracks_of(
    booth: &Booth,
    library: &Library,
    mixes: &[&Saved],
) -> Result<Tracks, String> {
    let mut tracks = Tracks::default();
    for saved in mixes {
        for need in booth.needs(saved)? {
            if tracks.get(&need.audio).is_some() {
                continue;
            }
            let entry = library
                .find(&need.audio)
                .map_err(|e| e.to_string())?
                .ok_or_else(|| {
                    format!("This mix needs {}, which isn't in your library", need.title)
                })?;
            let (audio, track) = library.load(entry.id).map_err(|e| e.to_string())?;
            if audio != need.audio {
                return Err(format!(
                    "{} has changed since this mix was made",
                    need.title
                ));
            }
            tracks.add(track)?;
        }
    }
    Ok(tracks)
}

/// Joins mixes, on a thread of its own so that tracks still load meanwhile.
struct Joiner {
    booth: Arc<Booth>,
    library: Arc<Library>,
    tell: Sender<News>,
    closing: Arc<AtomicBool>,
}

impl Joiner {
    fn run(self, jobs: &Receiver<Join>) {
        while let Ok(Join { mixes, title }) = jobs.recv() {
            let [first, second] = &mixes;
            let result = tracks_of(&self.booth, &self.library, &[first, second])
                .and_then(|t| self.booth.join([first, second], &t, &title, &self.closing));
            if let Err(problem) = result {
                _ = self.tell.send(News::Problem(problem));
            }
            _ = self.tell.send(News::Joined);
        }
    }
}

/// Measures the blends in mixes, on a thread of its own too.
struct Coach {
    booth: Arc<Booth>,
    library: Arc<Library>,
    tell: Sender<News>,
    closing: Arc<AtomicBool>,
    /// Counts corrections to sections, and how many there were when `known`
    /// was last right.
    corrections: Arc<AtomicU64>,
    seen: u64,
    /// What was measured since then. A saved mix never changes.
    known: BTreeMap<u64, Arc<Vec<Blend>>>,
}

impl Coach {
    fn run(mut self, jobs: &Receiver<Saved>) {
        while let Ok(saved) = jobs.recv() {
            let corrections = self.corrections.load(Ordering::Relaxed);
            if corrections != self.seen {
                self.seen = corrections;
                self.known.clear();
            }
            let blends = match self.known.get(&saved.id) {
                Some(blends) => Ok(blends.clone()),
                None => self.measure(&saved),
            };
            let blends = blends.map(|b| self.known.entry(saved.id).or_insert(b).clone());
            _ = self
                .tell
                .send(News::Measured(saved.id, blends, corrections));
        }
    }

    fn measure(&self, saved: &Saved) -> Result<Arc<Vec<Blend>>, String> {
        let tracks = tracks_of(&self.booth, &self.library, &[saved])?;
        let shelf = self.booth.shelf();
        let mix = shelf.load(saved).map_err(|e| e.to_string())?;
        let end = saved.end.unwrap_or(saved.start);
        let sections = |on: &OnDeck| {
            let sections = self.library.sections(&on.audio, &on.track);
            sections.map_err(|e| e.to_string())
        };
        segue_coach::listen(&mix, saved.start, end, &tracks, sections, &self.closing).map(Arc::new)
    }
}

/// Reads folders, then works out the beats and key of every new track.
struct Looker {
    library: Arc<Library>,
    tell: Sender<News>,
    closing: Arc<AtomicBool>,
}

impl Looker {
    fn run(self, folders: &Receiver<PathBuf>) {
        self.look();
        while let Ok(folder) = folders.recv() {
            if let Err(e) = self.library.add_folder(&folder) {
                _ = self.tell.send(News::Problem(e.to_string()));
            }
            self.look();
        }
    }

    fn look(&self) {
        let tell = |text: Option<String>| _ = self.tell.send(News::Scanning(text));
        let mut last = Instant::now();
        let scanned = self.library.scan(
            |p| {
                if last.elapsed() > Duration::from_millis(200) {
                    last = Instant::now();
                    tell(Some(format!("Reading {} of {} files", p.done, p.found)));
                    _ = self.tell.send(News::Library);
                }
            },
            &self.closing,
        );
        if let Err(e) = scanned {
            _ = self.tell.send(News::Problem(e.to_string()));
        }
        _ = self.tell.send(News::Library);
        let sort = Sort {
            by: Column::Title,
            descending: false,
        };
        let new: Vec<_> = self
            .library
            .tracks("", sort)
            .unwrap_or_default()
            .into_iter()
            .filter(|e| !e.analysed && !e.missing && e.error.is_none())
            .collect();
        for (i, entry) in new.iter().enumerate() {
            if self.closing.load(Ordering::Relaxed) {
                break;
            }
            tell(Some(format!("Finding beats in {} of {}", i + 1, new.len())));
            // Why it failed is kept with the track, and shown in its row.
            _ = self.library.analyse(entry.id);
            _ = self.tell.send(News::Library);
        }
        tell(None);
    }
}

fn row(e: &Entry) -> Row {
    Row {
        title: e.title.clone(),
        artist: e.artist.clone(),
        key: e.key.clone().unwrap_or_default(),
        bpm: e.bpm,
        duration: e.duration,
        note: match (&e.error, e.missing) {
            (_, true) => Some("File is missing".into()),
            (error, _) => error.clone(),
        },
    }
}

fn mix_row(m: &Saved) -> MixRow {
    let when = jiff::Timestamp::from_millisecond(m.id as i64)
        .map(|t| jiff::ZonedDateTime::new(t, jiff::tz::TimeZone::system()))
        .map_or(String::new(), |t| {
            t.strftime("%-d %b %Y, %H:%M").to_string()
        });
    MixRow {
        id: m.id,
        title: m.title.clone(),
        when,
        tracks: m.tracks.join(", "),
        length: m.seconds(),
    }
}

fn title(what: &str) -> String {
    let now = jiff::ZonedDateTime::now();
    format!("{what}, {}", now.strftime("%-d %b %H:%M"))
}

/// What the screen draws of a track.
fn info(track: &opendj_engine::Track, sections: Vec<Section>) -> TrackInfo {
    let bins = track.waveform.levels.first();
    let mut beats = Vec::new();
    if track.bpm > 0.0 {
        // Counted from the first beat, so a bar starts on every fourth.
        let mut beat = (track.beat_at(0.0) / 4.0).floor() * 4.0;
        loop {
            let at = track.seconds_at(beat);
            if !at.is_finite() || at > track.duration {
                break;
            }
            beats.push(at);
            beat += 1.0;
        }
    }
    TrackInfo {
        title: track.title.clone(),
        artist: track.artist.clone(),
        key: track.key.clone(),
        bpm: track.bpm,
        duration: track.duration,
        waveform: bins.map_or(Vec::new(), |bins| bins.iter().map(bands).collect()),
        bins_per_second: track.waveform.bins_per_second,
        beats,
        sections,
    }
}

/// The peaks of the bass, middle, treble and everything together.
fn bands(bin: &opendj_engine::WaveformBin) -> [u8; 4] {
    [bin[0], bin[1], bin[2], bin[3]]
}
