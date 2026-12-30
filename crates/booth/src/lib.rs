//! Runs a practice session. It joins the decks, the sound card and the saved
//! mixes, so that the screen and the controller only have to ask for things.

mod pickup;

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::Duration;

use opendj_engine::Track;
use pickup::Pickup;
use segue_joiner::Take;
use segue_mixes::{Saved, Session, Shelf};
use segue_mixlog::{Action, Control, Header, TrackRef};
use segue_player::{record, Hands, Live, Monitor, OnDeck, Recorded, Replay, Tracks};

/// How often moves are written to disk: the most a crash can lose.
const WRITE: Duration = Duration::from_millis(50);

/// Fills a buffer which has this many channels, for the sound card.
pub type Source = Arc<Mutex<dyn FnMut(&mut [f32], usize) + Send>>;

/// What the sound card is playing.
enum Playing {
    Live(Live),
    Replay(Replay),
    /// Only for the moment between two others.
    Nothing,
}

/// The sound card's side: only it and a change of what is playing lock this.
struct Sound {
    playing: Playing,
    frame: Arc<AtomicU64>,
}

impl Sound {
    fn render(&mut self, out: &mut [f32], channels: usize) {
        let frame = match &mut self.playing {
            Playing::Live(live) => {
                live.render_channels(out, channels);
                live.position()
            }
            Playing::Replay(replay) => {
                // What went wrong is kept, and read by `Booth::problem`.
                _ = replay.render_channels(out, channels);
                replay.position()
            }
            Playing::Nothing => return out.fill(0.0),
        };
        self.frame.store(frame, Ordering::Release);
    }
}

/// The DJ's own playing, and its log.
struct Desk {
    header: Header,
    hands: Hands,
    monitor: Monitor,
    recorded: Recorded,
    session: Session,
    /// How far this session has got, whether or not it is what's playing.
    frame: Arc<AtomicU64>,
    problem: Option<String>,
}

impl Desk {
    fn write(&mut self) -> Result<(), String> {
        let result = self.recorded.write(&mut self.session);
        self.problem = result
            .err()
            .map(|e| format!("Your moves can't be saved: {e}"));
        self.problem.clone().map_or(Ok(()), Err)
    }
}

/// A mix being replayed, while the DJ's own decks wait.
struct Watching {
    saved: Saved,
    monitor: Monitor,
    tracks: Tracks,
    /// When each track comes on, and to which deck.
    loads: Vec<(u64, u8, OnDeck)>,
    frame: Arc<AtomicU64>,
    waiting: Live,
}

/// Everything that is going on. Use it from any thread but the sound card's.
pub struct Booth {
    shelf: Shelf,
    sound: Arc<Mutex<Sound>>,
    desk: Arc<Mutex<Desk>>,
    watching: Mutex<Option<Watching>>,
    pickup: Mutex<Pickup>,
    writer: Option<JoinHandle<()>>,
    closing: Arc<AtomicBool>,
}

fn lock<T: ?Sized>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Booth {
    pub fn open(sample_rate: u32, shelf: Shelf) -> Result<Self, String> {
        let (header, hands, live, recorded) = record(sample_rate, Tracks::default())?;
        let session = shelf.begin(&header).map_err(|e| e.to_string())?;
        let frame = Arc::new(AtomicU64::new(0));
        let desk = Arc::new(Mutex::new(Desk {
            header,
            hands,
            monitor: live.monitor(),
            recorded,
            session,
            frame: frame.clone(),
            problem: None,
        }));
        let sound = Arc::new(Mutex::new(Sound {
            playing: Playing::Live(live),
            frame,
        }));
        let closing = Arc::new(AtomicBool::new(false));
        let (theirs, stop) = (desk.clone(), closing.clone());
        let writer = std::thread::Builder::new()
            .name("mix log".into())
            .spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    // A problem is kept for the screen, and tried again.
                    _ = lock(&theirs).write();
                    std::thread::park_timeout(WRITE);
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            shelf,
            sound,
            desk,
            watching: Mutex::new(None),
            pickup: Mutex::default(),
            writer: Some(writer),
            closing,
        })
    }

    /// For the sound card: fills its buffers.
    pub fn source(&self) -> Source {
        let sound = self.sound.clone();
        Arc::new(Mutex::new(move |out: &mut [f32], channels| {
            // Never waits: the sound card's thread can't.
            match sound.try_lock() {
                Ok(mut sound) => sound.render(out, channels),
                Err(_) => out.fill(0.0),
            }
        }))
    }

    /// Makes a move from the screen. While a mix is being replayed the decks
    /// aren't the DJ's, so it does nothing. Returns whether it was made.
    pub fn send(&self, action: Action) -> bool {
        lock(&self.pickup).let_go(&action);
        self.make(action)
    }

    /// Makes a move from the controller. A knob that isn't where the sound is
    /// does nothing until it gets there.
    pub fn send_from_controller(&self, action: Action) -> bool {
        let monitor = self.monitor();
        lock(&self.pickup).allow(&action, &monitor) && self.make(action)
    }

    /// Call when the controller is plugged back in: its knobs may have moved.
    pub fn controller_returned(&self) {
        lock(&self.pickup).forget();
    }

    fn make(&self, action: Action) -> bool {
        if let (Control::Sync, Some(deck)) = (action.control, action.deck) {
            // Sync moves the tempo, and leaves it there when it goes off.
            let tempo = Action::deck(deck, Control::Tempo, 1.0);
            lock(&self.pickup).let_go(&tempo);
        }
        lock(&self.watching).is_none() && lock(&self.desk).hands.send(action).is_ok()
    }

    /// Puts a decoded track on a deck. This reads all of its sound, so call it
    /// away from the screen's thread.
    pub fn load(&self, deck: u8, track: Track) -> Result<(), String> {
        let mut one = Tracks::default();
        let id = one.add(track)?;
        let track = one.get(&id).expect("just added");
        if lock(&self.watching).is_some() {
            return Err("Take over first, or go back to your decks".into());
        }
        let sent = lock(&self.desk).hands.load(deck, &id, track);
        sent.map_err(|_| "There is no sound output, so nothing can be loaded".into())
    }

    /// Shows the decks, or the replay's while there is one.
    pub fn monitor(&self) -> Monitor {
        match &*lock(&self.watching) {
            Some(w) => w.monitor.clone(),
            None => lock(&self.desk).monitor.clone(),
        }
    }

    /// The track on a deck, counting from 1. A new one shows here a moment
    /// after the monitor has it.
    pub fn deck(&self, deck: u8) -> Option<OnDeck> {
        match &*lock(&self.watching) {
            Some(w) => {
                let now = w.frame.load(Ordering::Acquire);
                let mut so_far = w.loads.iter().filter(|(f, d, _)| *f <= now && *d == deck);
                so_far.next_back().map(|(_, _, on)| on.clone())
            }
            None => lock(&self.desk).recorded.deck(deck).cloned(),
        }
    }

    /// Every track a mix loads, once each, to find before replaying it.
    pub fn needs(&self, saved: &Saved) -> Result<Vec<TrackRef>, String> {
        let mix = self.shelf.load(saved).map_err(|e| e.to_string())?;
        let mut needs: Vec<TrackRef> = Vec::new();
        for track in mix.moves.into_iter().filter_map(|m| m.track) {
            if needs.iter().all(|n| n.audio != track.audio) {
                needs.push(track);
            }
        }
        Ok(needs)
    }

    /// Joins two saved mixes on the track they share and saves the result.
    /// The mixes themselves stay as they are. `tracks` needs every track of
    /// both. This takes a while, so call it on a thread of its own. Set `stop`
    /// to give up.
    pub fn join(
        &self,
        [first, second]: [&Saved; 2],
        tracks: &Tracks,
        title: &str,
        stop: &AtomicBool,
    ) -> Result<Saved, String> {
        let load = |saved| self.shelf.load(saved).map_err(|e| e.to_string());
        let (a, b) = (load(first)?, load(second)?);
        let take = |mix, saved: &Saved| Take {
            mix,
            start: saved.start,
            end: saved.end.unwrap_or(saved.start),
        };
        let joined = segue_joiner::join(take(&a, first), take(&b, second), tracks, stop)?;
        self.shelf
            .keep(&joined.mix, title, joined.start, joined.end)
            .map_err(|e| format!("The joined mix can't be saved: {e}"))
    }

    /// The saved mixes.
    pub fn shelf(&self) -> &Shelf {
        &self.shelf
    }

    pub fn record(&self, title: &str) -> Result<(), String> {
        if lock(&self.watching).is_some() {
            return Err("Take over first, or go back to your decks".into());
        }
        let mut desk = lock(&self.desk);
        let frame = desk.frame.load(Ordering::Acquire);
        desk.session.start(frame, title).map_err(|e| e.to_string())
    }

    /// Ends the recording and saves it. If that fails it can be tried again.
    pub fn stop_recording(&self) -> Result<Saved, String> {
        let mut desk = lock(&self.desk);
        let frame = desk.frame.load(Ordering::Acquire);
        desk.write()?;
        desk.session.stop(frame).map_err(|e| e.to_string())
    }

    /// How long the recording has been going.
    pub fn recording(&self) -> Option<Duration> {
        let desk = lock(&self.desk);
        let start = desk.session.recording()?.start;
        let frames = desk.frame.load(Ordering::Acquire).saturating_sub(start);
        let seconds = frames as f64 / f64::from(desk.header.sample_rate);
        Some(Duration::from_secs_f64(seconds))
    }

    /// Replays a mix, from this many seconds into it. The DJ's own decks wait
    /// where they are. The tracks must be the ones the mix used.
    ///
    /// Everything before that point is run through first, so call this away
    /// from the screen's thread.
    pub fn replay(&self, saved: &Saved, tracks: Tracks, from: f64) -> Result<(), String> {
        if self.recording().is_some() {
            return Err("Stop recording first".into());
        }
        let mix = self.shelf.load(saved).map_err(|e| e.to_string())?;
        if mix.header.sample_rate != lock(&self.desk).header.sample_rate {
            return Err(format!(
                "This mix was made at {} Hz. Set your sound card to that to replay it",
                mix.header.sample_rate
            ));
        }
        let mut replay = Replay::new(mix, &tracks)?;
        let into = (from.max(0.0) * f64::from(saved.sample_rate)) as u64;
        replay
            .skip_to(saved.start + into)
            .map_err(|e| e.to_string())?;
        let monitor = replay.monitor();
        let loads = replay.loads().collect();
        let frame = Arc::new(AtomicU64::new(replay.position()));

        let mut watching = lock(&self.watching);
        let old = self.swap(Playing::Replay(replay), frame.clone());
        let waiting = match (old, watching.take()) {
            (Playing::Live(live), _) => live,
            (_, Some(before)) => before.waiting,
            _ => return Err("nothing was playing".into()),
        };
        *watching = Some(Watching {
            saved: saved.clone(),
            monitor,
            tracks,
            loads,
            frame,
            waiting,
        });
        Ok(())
    }

    /// The mix being replayed, and how many seconds into it the sound is.
    pub fn replaying(&self) -> Option<(Saved, f64)> {
        let watching = lock(&self.watching);
        let w = watching.as_ref()?;
        let into = w
            .frame
            .load(Ordering::Acquire)
            .saturating_sub(w.saved.start);
        Some((
            w.saved.clone(),
            into as f64 / f64::from(w.saved.sample_rate),
        ))
    }

    /// Goes back to the DJ's own decks, just as they were.
    pub fn stop_replay(&self) {
        let mut watching = lock(&self.watching);
        if let Some(w) = watching.take() {
            let frame = lock(&self.desk).frame.clone();
            // The replay is freed here, not on the sound card's thread.
            drop(self.swap(Playing::Live(w.waiting), frame));
        }
    }

    /// Stops the replay here and hands its decks to the DJ, still playing.
    pub fn take_over(&self) -> Result<(), String> {
        let mut watching = lock(&self.watching);
        let mut desk = lock(&self.desk);
        let Some(w) = watching.as_ref() else {
            return Err("No mix is being replayed".into());
        };
        let tracks = w.tracks.clone();
        // Made first, so that a full disk leaves the replay running.
        let mut session = self.shelf.begin(&desk.header).map_err(|e| e.to_string())?;

        // From here to `drop` the sound card gets silence if it asks.
        let mut sound = lock(&self.sound);
        let playing = std::mem::replace(&mut sound.playing, Playing::Nothing);
        let Playing::Replay(replay) = playing else {
            sound.playing = playing;
            return Err("No mix is being replayed".into());
        };
        let (mix, hands, live, recorded) = replay.take_over(tracks);
        let monitor = live.monitor();
        sound.playing = Playing::Live(live);
        let frame = sound.frame.clone();
        drop(sound);

        let result = mix
            .moves
            .iter()
            .try_for_each(|m| segue_mixlog::write_line(&mut session, m));
        let old = std::mem::replace(
            &mut *desk,
            Desk {
                header: mix.header,
                hands,
                monitor,
                recorded,
                session,
                frame,
                problem: None,
            },
        );
        *watching = None;
        lock(&self.pickup).let_go_all();
        drop(desk);
        // The session left behind may have no mixes in it.
        _ = old.session.close();
        result.map_err(|e| format!("This take can't be saved: {e}"))
    }

    /// The last thing that went wrong, if it still matters.
    pub fn problem(&self) -> Option<String> {
        lock(&self.desk).problem.clone()
    }

    fn swap(&self, playing: Playing, frame: Arc<AtomicU64>) -> Playing {
        let mut sound = lock(&self.sound);
        sound.frame = frame;
        std::mem::replace(&mut sound.playing, playing)
    }
}

impl Drop for Booth {
    fn drop(&mut self) {
        self.closing.store(true, Ordering::Relaxed);
        if let Some(writer) = self.writer.take() {
            writer.thread().unpark();
            _ = writer.join();
        }
        // A recording still going is saved up to here.
        if lock(&self.desk).session.recording().is_some() {
            _ = self.stop_recording();
        }
        _ = lock(&self.desk).session.tidy();
    }
}
