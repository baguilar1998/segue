//! The decks screen.
//!
//! [`Screen`] shows what it is told and reports what the DJ asks for as
//! [`Request`]s. It never changes a deck or the mixer by itself, so a knob
//! turned on a controller and one turned here go the same way round.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use segue_coach::{Blend, Note};
use segue_library::Section;
use segue_mixlog::{Action, Control};
use segue_player::{DeckView, MixerView};
use slint::{
    ComponentHandle, Image, Model, ModelNotify, ModelRc, ModelTracker, PlatformError, SharedString,
    Timer, TimerMode, VecModel,
};

use crate::clock;
use crate::pointer::{self, JogHold};
use crate::steady::Steady;
use crate::suggest::suggest;
use crate::wave::{self, Zoom};

mod compare;

mod ui {
    #![allow(clippy::all, clippy::pedantic)]
    slint::include_modules!();
}

use ui::{
    DeckControls, DeckNow, DecksWindow, ExportNow, Hands, Line, MixLine, MixerControls, Move,
    NoteLine, Pad, Part, Plays, ReplayNow, Shared, Theme, Tile, TrackText,
};

/// Beat effects: the log's names and what the screen calls them.
const EFFECTS: [(&str, &str); 9] = [
    ("echo", "Echo"),
    ("reverb", "Reverb"),
    ("trans", "Trans"),
    ("ping_pong", "Ping pong"),
    ("flanger", "Flanger"),
    ("phaser", "Phaser"),
    ("roll", "Roll"),
    ("brake", "Brake"),
    ("noise", "Noise"),
];
/// The effect lengths the buttons step through.
const FX_BEATS: [f64; 9] = [0.125, 0.25, 0.5, 0.75, 1.0, 2.0, 4.0, 8.0, 16.0];
const LOOPS: [(f64, &str); 8] = [
    (0.25, "¼"),
    (0.5, "½"),
    (1.0, "1"),
    (2.0, "2"),
    (4.0, "4"),
    (8.0, "8"),
    (16.0, "16"),
    (32.0, "32"),
];
/// Lamps on a channel's meter and on the main one, as in the .slint files.
const METER: i32 = 14;
const MAIN_METER: i32 = 10;
/// The scrolling waveform's zoom: design pixels for each second heard.
const ZOOM: f64 = 100.0;
/// 33 1/3 turns a minute, as a record.
const DEGREES_PER_SECOND: f64 = 200.0;
/// How often to look for changes. Twice a 60 Hz display's rate, and once a
/// 120 Hz one's. Nothing is redrawn unless something changed.
const FRAME: Duration = Duration::from_millis(8);
/// How long a skip in a replay may take to show up.
const SETTLE: Duration = Duration::from_millis(400);
const NOTICE: Duration = Duration::from_secs(5);
/// A replay from a note starts this many seconds before it.
const LEAD: f64 = 4.0;

/// Something the DJ asked for on the screen.
#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    /// A move on a deck or the mixer.
    Action(Action),
    /// Put a track on a deck, by its place in the last [`Screen::set_rows`].
    Load {
        deck: u8,
        row: usize,
    },
    /// Show only tracks that match. Empty shows them all.
    Search(String),
    /// Pick a folder of music to add.
    AddFolder,
    /// Play sound through the output with this name.
    Output(String),
    /// Start or stop recording.
    Record(bool),
    /// Replay a saved mix from this many seconds in, by its place in the last
    /// [`Screen::set_mixes`]. Also skips to another place in the one playing.
    Replay {
        mix: usize,
        from: f64,
    },
    StopReplay,
    /// Carry on from where the replay is, by hand.
    TakeOver,
    RenameMix {
        mix: usize,
        title: String,
    },
    /// Look for other mixes with a blend that is in this one, by its place in
    /// the last [`Screen::set_mixes`]. [`Screen::set_takes`] shows them.
    Takes {
        mix: usize,
    },
    StopTakes,
    /// Join two saved mixes into a new one, the second after the first, by
    /// their places in the last [`Screen::set_mixes`].
    Join {
        first: usize,
        second: usize,
    },
    /// Ask where to save a mix as an audio file, by its place in the last
    /// [`Screen::set_mixes`], and write it there.
    Export {
        mix: usize,
    },
    CancelExport,
    /// Measure a saved mix, by its place in the last [`Screen::set_mixes`].
    /// [`Screen::set_notes`] shows the result.
    Notes {
        mix: usize,
    },
    /// Keep this label for a section of the track on a deck. Its times are the
    /// ones it has in [`TrackInfo::sections`].
    Correct {
        deck: u8,
        section: Section,
    },
    /// Go back to what was measured between these times, in seconds.
    UndoCorrection {
        deck: u8,
        start: f64,
        end: f64,
    },
}

/// A track on a deck.
#[derive(Clone, Debug, Default)]
pub struct TrackInfo {
    pub title: String,
    pub artist: String,
    pub key: String,
    pub bpm: f64,
    /// In seconds.
    pub duration: f64,
    /// How loud the bass, middle, treble and everything together are.
    pub waveform: Vec<[u8; 4]>,
    pub bins_per_second: f64,
    /// Every beat, in seconds and in order. The first is taken to start a bar.
    pub beats: Vec<f64>,
    /// Its parts, in order.
    pub sections: Vec<Section>,
}

/// A track in the library.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row {
    pub title: String,
    pub artist: String,
    pub key: String,
    pub bpm: Option<f64>,
    /// In seconds.
    pub duration: f64,
    /// Why the track can't be loaded, such as "File is missing".
    pub note: Option<String>,
}

/// A saved mix in the library.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MixRow {
    /// Tells mixes apart. Titles can repeat.
    pub id: u64,
    pub title: String,
    /// When it was recorded, as it should be shown.
    pub when: String,
    /// The tracks played, as they should be shown.
    pub tracks: String,
    /// In seconds, if it is known.
    pub length: Option<f64>,
}

/// The saved mix being replayed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Replaying {
    /// The [`MixRow::id`] of the mix.
    pub id: u64,
    pub title: String,
    /// In seconds.
    pub at: f64,
    pub length: f64,
}

/// A saved mix being written to an audio file, or one that was.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Exporting {
    /// What is going on, or where the file is.
    pub words: String,
    /// How much is done, in percent. `None` once it is over.
    pub done: Option<u8>,
}

/// Everything around the decks.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    /// The controller's name. Empty when there is none.
    pub controller: String,
    /// Where the sound goes. Empty when it goes nowhere.
    pub output: String,
    /// Every place it could go.
    pub outputs: Vec<String>,
    /// Whether headphones can have their own sound.
    pub headphones: bool,
    /// A problem the DJ should know about.
    pub message: Option<String>,
    /// How long the recording is, while there is one.
    pub recording: Option<Duration>,
    /// What the library is doing, such as "Reading 40 of 200 tracks".
    pub scanning: Option<String>,
    /// The saved mix that is moving the decks and mixer. Until the DJ takes
    /// over, the controls only show what it does.
    pub replay: Option<Replaying>,
    /// The last export, until it has been on the screen for a while.
    pub export: Option<Exporting>,
    /// Something that takes a moment, such as "Getting the mix ready".
    pub busy: Option<String>,
}

/// The library's rows. Only the ones in view are ever turned into text.
#[derive(Default)]
struct Rows {
    rows: RefCell<Vec<Row>>,
    notify: ModelNotify,
}

impl Model for Rows {
    type Data = Line;

    fn row_count(&self) -> usize {
        self.rows.borrow().len()
    }

    fn row_data(&self, n: usize) -> Option<Line> {
        let rows = self.rows.borrow();
        let row = rows.get(n)?;
        Some(Line {
            title: row.title.as_str().into(),
            artist: row.artist.as_str().into(),
            bpm: row.bpm.map_or("-".into(), clock::bpm).into(),
            key: if row.key.is_empty() { "-" } else { &row.key }.into(),
            length: clock::minutes(row.duration).into(),
            note: row.note.as_deref().unwrap_or_default().into(),
        })
    }

    fn model_tracker(&self) -> &dyn ModelTracker {
        &self.notify
    }
}

/// A list that only tells the screen about rows that really changed.
struct Changes<T>(Rc<VecModel<T>>);

impl<T: Clone + PartialEq + Default + 'static> Changes<T> {
    fn new(len: usize) -> Self {
        Self(Rc::new(VecModel::from(vec![T::default(); len])))
    }

    fn model(&self) -> ModelRc<T> {
        self.0.clone().into()
    }

    fn set(&self, n: usize, value: T) {
        if self.0.row_data(n).as_ref() != Some(&value) {
            self.0.set_row_data(n, value);
        }
    }
}

/// One deck's drawings.
struct Side {
    track: Option<Arc<TrackInfo>>,
    steady: Steady,
    /// Where the waveform was last drawn, for clicks on it.
    at: f64,
    zoom: Option<Zoom>,
    /// Which part of the track each tile shows.
    shown: Vec<Option<i64>>,
    overview: (u32, u32),
    playing: bool,
    jog: Option<JogHold>,
}

type OnRequest = Box<dyn FnMut(Request)>;

struct Inner {
    ui: DecksWindow,
    /// Taken out while it runs, so that it may call the screen back.
    on_request: RefCell<Option<OnRequest>>,
    sides: [RefCell<Side>; 2],
    tracks: Changes<TrackText>,
    controls: Changes<DeckControls>,
    now: Changes<DeckNow>,
    pads: [Changes<Pad>; 2],
    tiles: [Rc<VecModel<Tile>>; 2],
    mixer: RefCell<Option<MixerView>>,
    status: RefCell<Option<Status>>,
    rows: Rc<Rows>,
    mixes: RefCell<Vec<MixRow>>,
    lines: Rc<VecModel<MixLine>>,
    /// The [`MixRow::id`] of the mix whose notes are open, and where in it
    /// each line of them starts.
    noted: RefCell<Option<(u64, Vec<f64>)>>,
    notes: Rc<VecModel<NoteLine>>,
    compare: compare::Compare,
    /// Where the DJ last sent the replay, shown until it gets there.
    skipping: Cell<Option<(f64, Instant)>>,
    searching: Cell<bool>,
    notice: Timer,
    frame: Timer,
}

/// The window with the decks. Cloning gives another handle on the same one.
#[derive(Clone)]
pub struct Screen(Rc<Inner>);

impl Screen {
    pub fn new(on_request: impl FnMut(Request) + 'static) -> Result<Self, PlatformError> {
        let ui = DecksWindow::new()?;
        let side = || {
            RefCell::new(Side {
                track: None,
                steady: Steady::default(),
                at: 0.0,
                zoom: None,
                shown: Vec::new(),
                overview: (0, 0),
                playing: false,
                jog: None,
            })
        };
        let inner = Rc::new(Inner {
            ui,
            on_request: RefCell::new(Some(Box::new(on_request))),
            sides: [side(), side()],
            tracks: Changes::new(2),
            controls: Changes::new(2),
            now: Changes::new(2),
            pads: [Changes::new(8), Changes::new(8)],
            tiles: Default::default(),
            mixer: RefCell::default(),
            status: RefCell::default(),
            rows: Rc::default(),
            mixes: RefCell::default(),
            lines: Rc::default(),
            noted: RefCell::default(),
            notes: Rc::default(),
            compare: compare::Compare::default(),
            skipping: Cell::new(None),
            searching: Cell::new(false),
            notice: Timer::default(),
            frame: Timer::default(),
        });
        let ui = &inner.ui;
        ui.set_tracks(inner.tracks.model());
        ui.set_controls(inner.controls.model());
        ui.set_now(inner.now.model());
        ui.set_pads_one(inner.pads[0].model());
        ui.set_pads_two(inner.pads[1].model());
        ui.set_tiles_one(inner.tiles[0].clone().into());
        ui.set_tiles_two(inner.tiles[1].clone().into());
        ui.set_lines(ModelRc::from(
            inner.rows.clone() as Rc<dyn Model<Data = Line>>
        ));
        ui.set_mixes(inner.lines.clone().into());
        ui.set_notes(inner.notes.clone().into());
        ui.set_effects(names(EFFECTS.iter().map(|(_, name)| *name)));
        ui.set_loop_sizes(names(LOOPS.iter().map(|(_, name)| *name)));
        ui.set_section_names(names(segue_library::SECTION_NAMES.into_iter()));
        inner.show_summary();
        inner.listen();
        inner.listen_for_takes();
        Ok(Self(inner))
    }

    /// Shows a track on a deck, counting from 1, or none.
    pub fn set_track(&self, deck: u8, track: Option<Arc<TrackInfo>>) {
        let Some(i) = index(deck) else { return };
        let inner = &self.0;
        inner.tracks.set(
            i,
            track
                .as_ref()
                .map_or_else(TrackText::default, |t| TrackText {
                    loaded: true,
                    title: t.title.as_str().into(),
                    artist: t.artist.as_str().into(),
                    key: t.key.as_str().into(),
                }),
        );
        inner.ui.invoke_close_section(deck.into());
        inner.show_parts(i, track.as_deref().map_or(Vec::new(), parts));
        let mut side = inner.sides[i].borrow_mut();
        side.track = track;
        side.steady = Steady::default();
        side.zoom = None;
        side.overview = (0, 0);
    }

    /// Shows other section labels for the track on a deck, counting from 1.
    pub fn set_sections(&self, deck: u8, sections: Vec<Section>) {
        let Some(i) = index(deck) else { return };
        let inner = &self.0;
        let mut side = inner.sides[i].borrow_mut();
        let Some(track) = side.track.as_mut().map(Arc::make_mut) else {
            return;
        };
        let moved = track.sections.len() != sections.len();
        track.sections = sections;
        let parts = parts(track);
        drop(side);
        if moved {
            // The open one may be somewhere else in the list now.
            inner.ui.invoke_close_section(deck.into());
        }
        inner.show_parts(i, parts);
    }

    /// Fills the library.
    pub fn set_rows(&self, rows: Vec<Row>) {
        let inner = &self.0;
        inner.ui.set_line_count(rows.len() as i32);
        *inner.rows.rows.borrow_mut() = rows;
        inner.rows.notify.reset();
        inner.show_summary();
    }

    /// Fills the list of saved mixes.
    pub fn set_mixes(&self, mixes: Vec<MixRow>) {
        let inner = &self.0;
        inner.ui.set_mix_count(mixes.len() as i32);
        inner.lines.set_vec(
            mixes
                .iter()
                .map(|m| MixLine {
                    title: m.title.as_str().into(),
                    when: m.when.as_str().into(),
                    tracks: m.tracks.as_str().into(),
                    length: m.length.map_or("-".into(), clock::minutes).into(),
                })
                .collect::<Vec<_>>(),
        );
        *inner.mixes.borrow_mut() = mixes;
        inner.show_takes();
        inner.show_summary();
    }

    /// Opens the notes on a saved mix, by its place in the last
    /// [`Screen::set_mixes`], as its button does. They are asked for.
    pub fn open_notes(&self, mix: usize) {
        self.show_mixes();
        self.0.ui.invoke_open_notes(mix as i32);
    }

    /// Shows what was measured in a mix, if its notes are still open. `None`
    /// closes them: something went wrong, which the status says.
    pub fn set_notes(&self, mix: u64, blends: Option<Arc<Vec<Blend>>>) {
        let inner = &self.0;
        let open = inner.noted.borrow().as_ref().is_some_and(|n| n.0 == mix);
        if !open {
            return;
        }
        let Some(blends) = blends else {
            inner.ui.invoke_close_notes();
            return;
        };
        let (times, lines): (Vec<_>, Vec<_>) = blends.iter().flat_map(note_lines).unzip();
        *inner.noted.borrow_mut() = Some((mix, times));
        inner.ui.set_note_count(lines.len() as i32);
        inner.notes.set_vec(lines);
        inner.ui.set_measuring(false);
    }

    /// The lines of the notes that are open, as a screen reader says them.
    pub fn notes(&self) -> Vec<String> {
        let line = |l: NoteLine| format!("{}, {}. {}. {} {}", l.at, l.what, l.hint, l.why, l.how);
        self.0.notes.iter().map(line).collect()
    }

    /// Replays the mix from a line of its notes, as a click on it does.
    pub fn replay_note(&self, line: usize) {
        let hands = self.0.ui.global::<Hands>();
        hands.invoke_replay_note(line as i32);
    }

    /// Opens the list of saved mixes, as its tab does.
    pub fn show_mixes(&self) {
        self.0.ui.set_tab(1);
        self.0.show_summary();
    }

    /// Moves the chosen row in whichever list is open, and brings it into
    /// view. For a controller's browse knob.
    pub fn move_selection(&self, by: i32) {
        self.0.ui.invoke_move_selection(by);
    }

    /// The track chosen in the library, by its place in the last
    /// [`Screen::set_rows`]. `None` while the saved mixes are open.
    pub fn selected(&self) -> Option<usize> {
        let ui = &self.0.ui;
        let row = usize::try_from(ui.get_chosen()).ok()?;
        (ui.get_tab() == 0 && row < self.0.rows.row_count()).then_some(row)
    }

    /// Shows the decks, mixer and everything around them as they are now.
    /// Meant to be called for every frame: it only passes on what changed.
    pub fn update(&self, decks: &[DeckView; 2], mixer: &MixerView, status: &Status) {
        let inner = &self.0;
        let now = Instant::now();
        for (i, deck) in decks.iter().enumerate() {
            inner.show_deck(i, deck, now);
        }
        if inner.mixer.borrow().as_ref() != Some(mixer) {
            inner.show_mixer(mixer);
            *inner.mixer.borrow_mut() = Some(mixer.clone());
        }
        // A replay needs no advice.
        let suggestion = if status.replay.is_none() {
            inner.suggestion(decks, mixer)
        } else {
            None
        };
        let suggestion = suggestion.unwrap_or_default();
        if inner.ui.get_suggestion() != suggestion.as_str() {
            inner.ui.set_suggestion(suggestion.into());
        }
        let replay = inner.replay_now(status, now);
        if inner.ui.get_replay() != replay {
            inner.ui.set_replay(replay);
        }
        if inner.status.borrow().as_ref() != Some(status) {
            *inner.status.borrow_mut() = Some(status.clone());
            inner.show_status(status);
            inner.show_summary();
        }
    }

    /// Calls `f` about once for every frame the display can show, to call
    /// [`Screen::update`] from.
    pub fn on_frame(&self, f: impl FnMut() + 'static) {
        self.0.frame.start(TimerMode::Repeated, FRAME, f);
    }

    /// Opens the window and stays until it is closed.
    pub fn run(&self) -> Result<(), PlatformError> {
        self.0.ui.run()
    }

    pub fn window(&self) -> &slint::Window {
        self.0.ui.window()
    }

    /// Everything in the window, for tests to find things in and click.
    pub fn elements(&self) -> &impl ComponentHandle {
        &self.0.ui
    }
}

impl Inner {
    fn ask(&self, request: Request) {
        if !matches!(request, Request::Search(_)) {
            // Space plays again once the DJ has gone back to the decks.
            self.ui.invoke_leave_search();
        }
        let f = self.on_request.borrow_mut().take();
        if let Some(mut f) = f {
            f(request);
            *self.on_request.borrow_mut() = Some(f);
        }
    }

    fn act(&self, deck: Option<i32>, control: Control, value: f64) {
        self.ask(Request::Action(Action {
            deck: deck.map(|d| d as u8),
            control,
            value: value.into(),
        }));
    }

    /// The replay as the screen shows it. A skip takes a moment, and the
    /// marker waits where the DJ put it.
    fn replay_now(&self, status: &Status, now: Instant) -> ReplayNow {
        let Some(replay) = &status.replay else {
            self.skipping.set(None);
            return ReplayNow::default();
        };
        let at = match self.skipping.get() {
            Some((to, asked)) if status.busy.is_some() || now - asked < SETTLE => to,
            _ => {
                self.skipping.set(None);
                replay.at
            }
        };
        ReplayNow {
            on: true,
            title: replay.title.as_str().into(),
            at: clock::minutes(at).into(),
            length: clock::minutes(replay.length).into(),
            // Whole thousandths: finer steps than the line can show.
            played: ((at / replay.length.max(0.001)).clamp(0.0, 1.0) * 4e3).round() as f32 / 4e3,
        }
    }

    /// Where the mix being replayed is in the list now. The list may have
    /// changed since it was started.
    fn replaying_row(&self) -> Option<usize> {
        let status = self.status.borrow();
        let id = status.as_ref()?.replay.as_ref()?.id;
        self.mixes.borrow().iter().position(|m| m.id == id)
    }

    fn listen(self: &Rc<Self>) {
        let hands = self.ui.global::<Hands>();
        let weak = Rc::downgrade(self);
        // Runs a method when the screen calls back. The window owns these
        // closures, so they must not own the window.
        macro_rules! on {
            ($set:ident, |$me:ident $(, $arg:ident)*| $body:expr) => {
                hands.$set({
                    let weak = weak.clone();
                    move |$($arg),*| {
                        if let Some($me) = weak.upgrade() {
                            $body
                        }
                    }
                })
            };
        }
        hands.on_dragged(|start, moved, travel, middle| {
            pointer::dragged(start.into(), moved.into(), travel.into(), middle) as f32
        });
        on!(on_deck, |me, deck, what, value| me.deck_move(
            deck,
            what,
            value.into()
        ));
        on!(on_shared, |me, what, value| {
            let control = match what {
                Shared::Crossfader => Control::Crossfader,
                Shared::FxDeck => Control::FxDeck,
                Shared::FxBeats => Control::FxBeats,
                Shared::FxDepth => Control::FxDepth,
                Shared::FxOn => Control::FxOn,
                Shared::HeadMix => Control::HeadMix,
                Shared::HeadLevel => Control::HeadLevel,
            };
            me.act(None, control, tidy(value));
        });
        on!(on_effect, |me, i| {
            if let Some((name, _)) = EFFECTS.get(i as usize) {
                me.ask(Request::Action(Action::shared(Control::FxType, *name)));
            }
        });
        on!(on_beats, |me, step| {
            let beats = me.mixer.borrow().as_ref().map_or(1.0, |m| m.fx_beats);
            me.act(None, Control::FxBeats, next_beats(beats, step > 0));
        });
        on!(on_wave_clicked, |me, deck, x| {
            let scale = f64::from(me.ui.window().scale_factor());
            let place = me.side(deck).and_then(|s| {
                let s = s.borrow();
                let track = s.track.as_ref()?;
                let at = s.zoom?.seconds_at(s.at, f64::from(x) * scale);
                Some(at.clamp(0.0, track.duration))
            });
            if let Some(place) = place {
                me.act(Some(deck), Control::Seek, place);
            }
        });
        on!(on_overview_clicked, |me, deck, share| {
            let length = me
                .side(deck)
                .and_then(|s| Some(s.borrow().track.as_ref()?.duration));
            if let Some(length) = length {
                me.act(Some(deck), Control::Seek, f64::from(share) * length);
            }
        });
        on!(on_name_section, |me, deck, section, name| {
            if let Some(name) = segue_library::SECTION_NAMES.get(name as usize) {
                me.correct(deck, section, |s| s.name = (*name).into());
            }
        });
        on!(on_section_plays, |me, deck, section, what, on| {
            me.correct(deck, section, |s| match what {
                Plays::Drums => s.drums = on,
                Plays::Bass => s.bass = on,
                Plays::Melody => s.melody = on,
            });
        });
        on!(on_undo_section, |me, deck, section| {
            if let Some(Section { start, end, .. }) = me.section(deck, section) {
                let deck = deck as u8;
                me.ask(Request::UndoCorrection { deck, start, end });
                me.ask_for_notes_again();
            }
        });
        on!(on_jog_down, |me, deck, x, y| {
            let Some(side) = me.side(deck) else { return };
            let hold = JogHold::press(x.into(), y.into());
            side.borrow_mut().jog = hold;
            if hold.is_some_and(|h| h.holding) {
                me.act(Some(deck), Control::Touch, 1.0);
            }
        });
        on!(on_jog_moved, |me, deck, x, y| {
            let turn = me.side(deck).and_then(|s| {
                let mut s = s.borrow_mut();
                let hold = s.jog.as_mut()?;
                Some((hold.holding, hold.turn(x.into(), y.into())))
            });
            match turn {
                Some((true, by)) if by != 0.0 => me.act(Some(deck), Control::Scratch, by),
                Some((false, by)) if by != 0.0 => me.act(Some(deck), Control::Jog, by),
                _ => {}
            }
        });
        on!(on_jog_up, |me, deck| {
            let hold = me.side(deck).and_then(|s| s.borrow_mut().jog.take());
            if hold.is_some_and(|h| h.holding) {
                me.act(Some(deck), Control::Touch, 0.0);
            }
        });
        on!(on_load, |me, deck, row| me.load(deck as u8, row as usize));
        on!(on_load_free, |me, row| {
            let state = |i: usize| {
                let s = me.sides[i].borrow();
                (s.track.is_some(), s.playing)
            };
            match free_deck([state(0), state(1)]) {
                Some(deck) => me.load(deck, row as usize),
                None if me.ui.get_replay().on => me.load(1, row as usize),
                None => me.tell("Both decks are playing. Pause one to load a track."),
            }
        });
        on!(on_search, |me, text| {
            me.searching.set(!text.trim().is_empty());
            me.ui.invoke_list_to_top();
            me.ask(Request::Search(text.into()));
        });
        on!(on_add_folder, |me| me.ask(Request::AddFolder));
        on!(on_replay, |me, mix| me.ask(Request::Replay {
            mix: mix as usize,
            from: 0.0
        }));
        on!(on_replay_seek, |me, share| {
            let length = me
                .status
                .borrow()
                .as_ref()
                .and_then(|s| Some(s.replay.as_ref()?.length));
            if let (Some(mix), Some(length)) = (me.replaying_row(), length) {
                let from = (f64::from(share) * length * 100.0).round() / 100.0;
                me.skipping.set(Some((from, Instant::now())));
                me.ask(Request::Replay { mix, from });
            }
        });
        on!(on_stop_replay, |me| me.ask(Request::StopReplay));
        on!(on_take_over, |me| me.ask(Request::TakeOver));
        on!(on_rename_mix, |me, mix, title| {
            let title = title.trim().to_owned();
            if !title.is_empty() {
                me.ask(Request::RenameMix {
                    mix: mix as usize,
                    title,
                });
            }
        });
        on!(on_join_mixes, |me, first, second| me.ask(Request::Join {
            first: first as usize,
            second: second as usize,
        }));
        on!(on_export_mix, |me, mix| {
            match usize::try_from(mix) {
                Ok(mix) if mix < me.mixes.borrow().len() => me.ask(Request::Export { mix }),
                _ => me.tell("Click a mix in the list first, then Export."),
            }
        });
        on!(on_cancel_export, |me| me.ask(Request::CancelExport));
        on!(on_open_notes, |me, mix| {
            let mix = mix as usize;
            let row = me.mixes.borrow().get(mix).cloned();
            if let Some(row) = row {
                *me.noted.borrow_mut() = Some((row.id, Vec::new()));
                me.notes.set_vec(Vec::new());
                me.ui.set_note_count(0);
                me.ui.set_noted(row.title.into());
                me.ui.set_measuring(true);
                me.ask(Request::Notes { mix });
            }
        });
        on!(on_close_notes, |me| *me.noted.borrow_mut() = None);
        on!(on_replay_note, |me, line| {
            let place = me
                .noted
                .borrow()
                .as_ref()
                .and_then(|(id, times)| Some((*id, *times.get(line as usize)?)));
            if let Some((mix, at)) = place {
                me.replay_from(mix, at);
            }
        });
        on!(on_locked, |me| me.tell(
            "The mix is playing the decks. Take over to use them yourself."
        ));
        on!(on_tab_changed, |me| me.show_summary());
        on!(on_choose_output, |me, name| me
            .ask(Request::Output(name.into())));
        on!(on_record, |me| {
            let on = me.ui.get_recording();
            me.ask(Request::Record(!on));
        });
    }

    fn side(&self, deck: i32) -> Option<&RefCell<Side>> {
        self.sides.get(usize::try_from(deck).ok()?.checked_sub(1)?)
    }

    fn deck_move(&self, deck: i32, what: Move, value: f64) {
        let control = match what {
            Move::Play => Control::Play,
            Move::Cue => Control::Cue,
            Move::HotCue => Control::HotCue,
            Move::HotCueClear => Control::HotCueClear,
            Move::Touch => Control::Touch,
            Move::Loop => {
                if let Some((size, _)) = LOOPS.get(value as usize) {
                    self.act(Some(deck), Control::Loop, *size);
                }
                return;
            }
            Move::Tempo => {
                let tempo = pointer::fader_to_tempo(value);
                // Hundredths of a percent, so the middle is exactly 1.
                self.act(Some(deck), Control::Tempo, (tempo * 1e4).round() / 1e4);
                return;
            }
            Move::Sync => Control::Sync,
            Move::KeyLock => Control::KeyLock,
            Move::Quantize => Control::Quantize,
            Move::Trim => Control::Trim,
            Move::High => Control::EqHigh,
            Move::Mid => Control::EqMid,
            Move::Low => Control::EqLow,
            Move::Filter => Control::Filter,
            Move::Volume => Control::Volume,
            Move::Listen => Control::Listen,
        };
        self.act(Some(deck), control, tidy(value as f32));
    }

    /// A section of the track on a deck, by its place in the list.
    fn section(&self, deck: i32, section: i32) -> Option<Section> {
        let side = self.side(deck)?.borrow();
        let sections = &side.track.as_ref()?.sections;
        sections.get(usize::try_from(section).ok()?).cloned()
    }

    fn correct(&self, deck: i32, section: i32, change: impl FnOnce(&mut Section)) {
        if let Some(mut section) = self.section(deck, section) {
            change(&mut section);
            let deck = deck as u8;
            self.ask(Request::Correct { deck, section });
            self.ask_for_notes_again();
        }
    }

    /// The notes that are open may say something else once a section has
    /// another label. The old ones stay until the new ones are ready.
    fn ask_for_notes_again(&self) {
        let id = self.noted.borrow().as_ref().map(|n| n.0);
        let mix = id.and_then(|id| self.mixes.borrow().iter().position(|m| m.id == id));
        if let Some(mix) = mix {
            self.ask(Request::Notes { mix });
        }
    }

    fn show_parts(&self, i: usize, parts: Vec<Part>) {
        let parts = ModelRc::from(parts.as_slice());
        match i {
            0 => self.ui.set_parts_one(parts),
            _ => self.ui.set_parts_two(parts),
        }
    }

    fn load(&self, deck: u8, row: usize) {
        let Some(i) = index(deck) else { return };
        if self.ui.get_replay().on {
            self.tell("The mix is playing the decks. Take over to load a track.");
            return;
        }
        if self.sides[i].borrow().playing {
            self.tell(&format!("Deck {deck} is playing. Pause it before loading."));
            return;
        }
        self.ask(Request::Load { deck, row });
    }

    /// Says something above the library for a moment.
    fn tell(&self, words: &str) {
        self.ui.set_notice(words.into());
        let weak = self.ui.as_weak();
        self.notice.start(TimerMode::SingleShot, NOTICE, move || {
            if let Some(ui) = weak.upgrade() {
                ui.set_notice(SharedString::default());
            }
        });
    }

    fn show_deck(&self, i: usize, view: &DeckView, now: Instant) {
        let mut side = self.sides[i].borrow_mut();
        let side = &mut *side;
        side.playing = view.playing;
        let bpm = side.track.as_ref().map_or(0.0, |t| t.bpm);
        self.controls.set(
            i,
            DeckControls {
                playing: view.playing,
                sync: view.sync,
                key_lock: view.key_lock,
                quantize: view.quantize,
                listening: view.listening,
                touched: view.touched,
                bpm: clock::bpm(if view.bpm > 0.0 {
                    view.bpm
                } else {
                    bpm * view.tempo
                })
                .into(),
                tempo: clock::percent(view.tempo).into(),
                tempo_fader: pointer::tempo_to_fader(view.tempo) as f32,
                trim: view.trim as f32,
                high: view.high as f32,
                mid: view.mid as f32,
                low: view.low as f32,
                filter: view.filter as f32,
                volume: view.volume as f32,
                loop_size: view.looping.map_or(-1, |(a, b)| loop_size(b - a, bpm)),
            },
        );

        let Some(track) = side.track.clone() else {
            self.now.set(i, DeckNow::default());
            for n in 0..view.hot_cues.len() {
                self.pads[i].set(n, Pad::default());
            }
            return;
        };
        let length = track.duration.max(0.001);
        let held = view.touched;
        let at = side.steady.follow(view.seconds, view.speed, held, now);
        side.at = at;

        // Sizes on the real screen, where one design pixel may be several.
        let ui = &self.ui;
        let real = f64::from(ui.window().scale_factor());
        let design = real * f64::from(ui.global::<Theme>().get_scale());
        let pixels = |l: f32| (f64::from(l) * real).round().max(0.0) as u32;
        let (width, height) = (pixels(ui.get_lane_width()), pixels(ui.get_lane_height()));
        let zoom = Zoom::new(ZOOM, view.tempo, width, height, design);
        let offset = zoom.offset(at);
        if width > 0 && height > 0 {
            self.show_tiles(i, side, &track, zoom, offset, real);
        }
        let size = (
            pixels(ui.get_overview_width()),
            pixels(ui.get_overview_height()),
        );
        if size != side.overview && size.0 > 0 && size.1 > 0 {
            side.overview = size;
            let [ahead, played] = wave::overview(&track, i, size.0, size.1, design)
                .map(Image::from_rgba8_premultiplied);
            if i == 0 {
                ui.set_one_ahead(ahead);
                ui.set_one_played(played);
            } else {
                ui.set_two_ahead(ahead);
                ui.set_two_played(played);
            }
        }

        // From the start of the track, landing on whole pixels.
        let along = |s: f64| ((s * zoom.per_second).round() / real) as f32;
        for (n, cue) in view.hot_cues.iter().enumerate() {
            self.pads[i].set(
                n,
                cue.map_or_else(Pad::default, |s| Pad {
                    set: true,
                    at: clock::minutes(s).into(),
                    x: along(s),
                    share: (s / length).clamp(0.0, 1.0) as f32,
                }),
            );
        }
        // A section starts with the pixel it is drawn on.
        let now = at + 0.5 / zoom.per_second;
        let begun = track.sections.partition_point(|s| s.start <= now);
        let looping = view.looping.filter(|(a, b)| b > a);
        let (from, to) = looping.unwrap_or_default();
        self.now.set(
            i,
            DeckNow {
                elapsed: clock::minutes(at).into(),
                remaining: clock::left(at, track.duration).into(),
                bar: clock::bar(&track.beats, at).into(),
                angle: (at * DEGREES_PER_SECOND).rem_euclid(360.0) as f32,
                played: (at / length).clamp(0.0, 1.0) as f32,
                lamps: lamps(view.level, METER),
                offset: (offset as f64 / real) as f32,
                section: begun as i32 - 1,
                loop_start: along(from),
                loop_width: along(to) - along(from),
                per_second: (zoom.per_second / real) as f32,
                loop_from: (from / length) as f32,
                loop_share: ((to - from) / length) as f32,
            },
        );
    }

    /// Draws the tiles that have come into view.
    fn show_tiles(
        &self,
        i: usize,
        side: &mut Side,
        track: &TrackInfo,
        zoom: Zoom,
        offset: i64,
        real: f64,
    ) {
        let tiles = &self.tiles[i];
        if side.zoom != Some(zoom) {
            side.zoom = Some(zoom);
            side.shown = vec![None; zoom.tiles()];
            if tiles.row_count() != side.shown.len() {
                tiles.set_vec(vec![Tile::default(); side.shown.len()]);
            }
        }
        let count = side.shown.len() as i64;
        for n in zoom.visible(offset) {
            let slot = n.rem_euclid(count) as usize;
            if side.shown[slot] == Some(n) {
                continue;
            }
            side.shown[slot] = Some(n);
            let [ahead, played] =
                wave::tile(track, i, &zoom, n).map(Image::from_rgba8_premultiplied);
            let width = f64::from(zoom.tile_width());
            tiles.set_row_data(
                slot,
                Tile {
                    ahead,
                    played,
                    x: (n as f64 * width / real) as f32,
                    width: (width / real) as f32,
                },
            );
        }
    }

    fn suggestion(&self, decks: &[DeckView; 2], mixer: &MixerView) -> Option<String> {
        let tracks = self.sides.each_ref().map(|s| s.borrow().track.clone());
        let deck = |i: usize| Some((tracks[i].as_deref()?, &decks[i]));
        suggest([deck(0), deck(1)], mixer.crossfader)
    }

    fn show_mixer(&self, m: &MixerView) {
        self.ui.set_mixer(MixerControls {
            crossfader: m.crossfader as f32,
            fx_type: EFFECTS
                .iter()
                .position(|(name, _)| *name == m.fx_type)
                .map_or(-1, |n| n as i32),
            fx_deck: m.fx_deck.into(),
            fx_beats: clock::beats(m.fx_beats).into(),
            fx_depth: m.fx_depth as f32,
            fx_on: m.fx_on,
            head_mix: m.head_mix as f32,
            head_level: m.head_level as f32,
        });
        self.ui.set_main_lamps(lamps(m.level, MAIN_METER));
    }

    fn show_status(&self, s: &Status) {
        let ui = &self.ui;
        ui.set_controller(s.controller.as_str().into());
        ui.set_output(s.output.as_str().into());
        ui.set_headphones(s.headphones);
        // Only when they change: a new list would lose a click on the old one.
        if !ui.get_outputs().iter().eq(s.outputs.iter()) {
            ui.set_outputs(names(s.outputs.iter().map(String::as_str)));
        }
        ui.set_message(s.message.as_deref().unwrap_or_default().into());
        ui.set_busy(s.busy.as_deref().unwrap_or_default().into());
        let export = s.export.as_ref();
        ui.set_export(ExportNow {
            words: export.map_or("", |e| &e.words).into(),
            running: export.is_some_and(|e| e.done.is_some()),
            done: f32::from(export.and_then(|e| e.done).unwrap_or(0)) / 100.0,
        });
        ui.set_recording(s.recording.is_some());
        ui.set_recorded(s.recording.map(clock::recorded).unwrap_or_default().into());
    }

    /// Says what the library holds, or what it is busy with.
    fn show_summary(&self) {
        if self.ui.get_tab() == 1 {
            let n = self.mixes.borrow().len();
            let words = match n {
                0 => String::new(),
                1 => "1 saved mix".into(),
                n => format!("{} saved mixes", clock::count(n)),
            };
            self.ui.set_summary(words.into());
            return;
        }
        let n = self.rows.row_count();
        let status = self.status.borrow();
        let scanning = status.as_ref().and_then(|s| s.scanning.as_deref());
        let tracks = if n == 1 { "track" } else { "tracks" };
        let words = match (scanning, self.searching.get()) {
            (Some(busy), _) => busy.into(),
            (None, true) => format!("{} {tracks} found", clock::count(n)),
            (None, false) if n == 0 => String::new(),
            (None, false) => format!("{} {tracks}", clock::count(n)),
        };
        self.ui.set_summary(words.into());
    }
}

/// A blend as lines of text, and when in the mix each is about.
fn note_lines(blend: &Blend) -> Vec<(f64, NoteLine)> {
    let missed: Vec<&str> = blend
        .facts
        .checked()
        .iter()
        .filter(|c| !c.1)
        .map(|c| c.0)
        .collect();
    let mut length = format!("{:.0} s long", blend.end - blend.start);
    if !missed.is_empty() {
        length = format!("{length}, {} not measured", list(&missed));
    }
    let line = |at: f64, what: &str, hint: &str| NoteLine {
        heading: false,
        at: clock::minutes(at).into(),
        what: what.into(),
        hint: hint.into(),
        ..NoteLine::default()
    };
    let explained = |n: &Note| NoteLine {
        why: n.help.why.into(),
        how: n.help.how.into(),
        ..line(n.at, &n.what, &n.hint)
    };
    let heading = NoteLine {
        heading: true,
        ..line(
            blend.start,
            &format!("{} into {}", blend.from, blend.to),
            &length,
        )
    };
    let mut lines = vec![(blend.start, heading)];
    lines.extend(blend.notes.iter().map(|n| (n.at, explained(n))));
    if blend.notes.is_empty() {
        let found: Vec<&str> = blend
            .facts
            .checked()
            .iter()
            .filter(|c| c.1)
            .map(|c| c.0)
            .collect();
        let what = if found.is_empty() {
            "Nothing could be measured here".into()
        } else {
            format!("Nothing stood out in the {}", list(&found))
        };
        lines.push((blend.start, line(blend.start, &what, "")));
    }
    lines
}

/// Words in a row, such as "beats, basslines and start".
fn list(words: &[&str]) -> String {
    match words {
        [] => String::new(),
        [one] => (*one).into(),
        [most @ .., last] => format!("{} and {last}", most.join(", ")),
    }
}

/// A track's sections as the waveforms show them.
fn parts(track: &TrackInfo) -> Vec<Part> {
    let length = track.duration.max(0.001);
    let part = |s: &Section| {
        let playing = playing(s);
        Part {
            start: s.start as f32,
            length: (s.end - s.start) as f32,
            from: (s.start / length) as f32,
            share: ((s.end - s.start) / length) as f32,
            fullness: i32::from(s.drums) + i32::from(s.bass) + i32::from(s.melody),
            name: s.name.as_str().into(),
            named: segue_library::SECTION_NAMES
                .iter()
                .position(|n| *n == s.name)
                .map_or(-1, |n| n as i32),
            playing: playing.into(),
            drums: s.drums,
            bass: s.bass,
            melody: s.melody,
            when: format!("{} to {}", clock::minutes(s.start), clock::minutes(s.end)).into(),
            corrected: s.corrected,
        }
    };
    track.sections.iter().map(part).collect()
}

/// What plays in a section, such as "Drums and bass".
fn playing(s: &Section) -> &'static str {
    match (s.drums, s.bass, s.melody) {
        (true, true, true) => "Drums, bass and melody",
        (true, true, false) => "Drums and bass",
        (true, false, true) => "Drums and melody",
        (false, true, true) => "Bass and melody",
        (true, false, false) => "Drums only",
        (false, true, false) => "Bass only",
        (false, false, true) => "Melody only",
        (false, false, false) => "Quiet",
    }
}

fn names<'a>(names: impl Iterator<Item = &'a str>) -> ModelRc<SharedString> {
    names.map(SharedString::from).collect::<Vec<_>>()[..].into()
}

fn index(deck: u8) -> Option<usize> {
    matches!(deck, 1 | 2).then(|| usize::from(deck) - 1)
}

/// A knob's value without the noise of the screen's smaller numbers.
fn tidy(value: f32) -> f64 {
    (f64::from(value) * 1e4).round() / 1e4
}

/// How many of a meter's lamps are lit. Each is 3 dB and the last is a
/// warning, just before the loudest there is.
fn lamps(level: f64, count: i32) -> i32 {
    if level.is_nan() || level <= 0.0 {
        return 0;
    }
    let db = 20.0 * level.log10();
    (count + ((db + 1.0) / 3.0).floor().min(0.0) as i32).max(0)
}

/// Which loop button matches a loop of this many seconds, or -1.
fn loop_size(seconds: f64, bpm: f64) -> i32 {
    let beats = seconds * bpm / 60.0;
    LOOPS
        .iter()
        .position(|(size, _)| (beats / size - 1.0).abs() < 0.06)
        .map_or(-1, |n| n as i32)
}

/// The next length up or down from where an effect is.
fn next_beats(beats: f64, up: bool) -> f64 {
    let next = if up {
        FX_BEATS.iter().find(|&&b| b > beats + 1e-6)
    } else {
        FX_BEATS.iter().rev().find(|&&b| b < beats - 1e-6)
    };
    let end = if up { FX_BEATS.len() - 1 } else { 0 };
    *next.unwrap_or(&FX_BEATS[end])
}

/// Where a double-clicked track goes: an empty deck, or one that isn't
/// playing. Each deck is whether it has a track and whether it plays.
fn free_deck(decks: [(bool, bool); 2]) -> Option<u8> {
    let find = |f: fn(&(bool, bool)) -> bool| decks.iter().position(f).map(|i| i as u8 + 1);
    find(|(loaded, playing)| !loaded && !playing).or_else(|| find(|(_, playing)| !playing))
}

#[cfg(test)]
mod tests;
