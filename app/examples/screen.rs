//! The decks screen with made-up tracks and no sound.
//!
//! `cargo run --release -p segue --example screen` opens it to try out. Turn
//! knobs, press play, load tracks: a pretend engine answers.
//!
//! `--shot out.png` saves a picture instead, from a window that is never seen.
//! `--size 1440x900`, `--scale 2` and `--state playing|empty|long|problem|
//! found|sweep|mixes|no-mixes|replay|skip|busy|
//! start|swap|drift|notes|effects|measuring|no-blends|failed|note-replay|corrected|
//! exporting|exported|
//! takes|no-takes|looking|compare|compare-long|compare-replay`
//! say of what, `--browse 40` which row to choose and `--click 300,200` where to
//! click first. `--cost` measures how long frames take.

use std::cell::RefCell;
use std::error::Error;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use segue::screen::{Exporting, MixRow, Replaying, Request, Row, Screen, Status, TrackInfo};
use segue::takes::{Found, Take};
use segue_coach::{
    compare, About, Bass, Beats, Blend, Effect, Facts, Help, Keys, Note, Start, Tempo, Volume,
};
use segue_library::Section;
use segue_mixlog::{Action, Control, Value};
use segue_player::{DeckView, MixerView};
use slint::winit_030::winit;

struct Args {
    shot: Option<String>,
    size: (u32, u32),
    scale: f32,
    state: String,
    cost: bool,
    browse: i32,
    click: Option<(f32, f32)>,
}

fn args() -> Result<Args, Box<dyn Error>> {
    let mut args = Args {
        shot: None,
        size: (1440, 900),
        scale: 1.0,
        state: "playing".into(),
        cost: false,
        browse: 1,
        click: None,
    };
    let mut words = std::env::args().skip(1);
    while let Some(word) = words.next() {
        if word == "--cost" {
            args.cost = true;
            continue;
        }
        let value = words.next().ok_or(format!("{word} needs a value"))?;
        match word.as_str() {
            "--shot" => args.shot = Some(value),
            "--size" => {
                let (w, h) = value.split_once('x').ok_or("a size looks like 1440x900")?;
                args.size = (w.parse()?, h.parse()?);
            }
            "--scale" => args.scale = value.parse()?,
            "--browse" => args.browse = value.parse()?,
            "--click" => {
                let (x, y) = value.split_once(',').ok_or("a place looks like 300,200")?;
                args.click = Some((x.parse()?, y.parse()?));
            }
            "--state" => args.state = value,
            _ => return Err(format!("unknown option {word}").into()),
        }
    }
    Ok(args)
}

fn main() -> Result<(), Box<dyn Error>> {
    let args = args()?;
    let hidden = args.shot.is_some() || args.cost;
    if hidden {
        std::env::set_var("SLINT_SCALE_FACTOR", args.scale.to_string());
        hide()?;
    }

    let engine = Rc::new(RefCell::new(Engine::new(&args.state)));
    let screen = Screen::new({
        let engine = engine.clone();
        move |request| engine.borrow_mut().asked.push(request)
    })?;
    for deck in 1..=2 {
        screen.set_track(deck, engine.borrow().tracks[usize::from(deck) - 1].clone());
    }
    screen.set_rows(engine.borrow().rows());
    screen.set_mixes(engine.borrow().mixes.clone());
    if let "mixes" | "no-mixes" | "replay" | "skip" | "busy" | "exporting" | "exported" =
        args.state.as_str()
    {
        screen.show_mixes();
    }
    if let "notes" | "effects" | "measuring" | "no-blends" | "failed" | "note-replay" =
        args.state.as_str()
    {
        screen.open_notes(0);
        let id = engine.borrow().mixes[0].id;
        match args.state.as_str() {
            "measuring" => {}
            "no-blends" => screen.set_notes(id, Some(Arc::default())),
            "failed" => screen.set_notes(id, None),
            "effects" => screen.set_notes(id, Some(Arc::new(vec![left_on()]))),
            _ => screen.set_notes(id, Some(Arc::new(blends()))),
        }
    }

    if let "takes" | "no-takes" | "looking" | "compare" | "compare-long" | "compare-replay" =
        args.state.as_str()
    {
        screen.open_notes(0);
        screen.set_notes(5, Some(Arc::new(blends())));
        screen.open_takes();
        screen.set_takes(Found {
            mix: 5,
            takes: match args.state.as_str() {
                "no-takes" | "looking" => Vec::new(),
                state => takes(state == "compare-long"),
            },
            looking: args.state == "looking",
            failed: usize::from(args.state == "no-takes"),
        });
        if args.state.starts_with("compare") {
            screen.open_take(0);
        }
    }

    if hidden {
        let (w, h) = args.size;
        screen
            .window()
            .set_size(slint::LogicalSize::new(w as f32, h as f32));
        return capture(args, screen, engine);
    }

    screen.on_frame({
        let screen = screen.clone();
        let mut last = Instant::now();
        move || {
            let mut engine = engine.borrow_mut();
            let passed = last.elapsed().as_secs_f64();
            last = Instant::now();
            for request in std::mem::take(&mut engine.asked) {
                engine.answer(request, &screen);
            }
            engine.play(passed);
            screen.update(&engine.decks, &engine.mixer, &engine.status);
        }
    });
    screen.run()?;
    Ok(())
}

/// Opens windows where nobody sees them: off the display, never in front, and
/// without an icon in the Dock.
fn hide() -> Result<(), slint::PlatformError> {
    let mut events = winit::event_loop::EventLoop::with_user_event();
    #[cfg(target_os = "macos")]
    {
        use winit::platform::macos::{ActivationPolicy, EventLoopBuilderExtMacOS};
        events
            .with_activation_policy(ActivationPolicy::Prohibited)
            .with_activate_ignoring_other_apps(false);
    }
    slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name("femtovg".into())
        .with_winit_event_loop_builder(events)
        .with_winit_window_attributes_hook(|a| {
            a.with_active(false)
                .with_decorations(false)
                .with_position(winit::dpi::LogicalPosition::new(-20_000, -20_000))
        })
        .select()
}

fn capture(args: Args, screen: Screen, engine: Rc<RefCell<Engine>>) -> Result<(), Box<dyn Error>> {
    let result = Rc::new(RefCell::new(Ok(())));
    let frames = Rc::new(RefCell::new(Vec::<Duration>::new()));
    if args.cost {
        let mut begun = Instant::now();
        let frames = frames.clone();
        screen
            .window()
            .set_rendering_notifier(move |state, _| match state {
                slint::RenderingState::BeforeRendering => begun = Instant::now(),
                slint::RenderingState::AfterRendering => frames.borrow_mut().push(begun.elapsed()),
                _ => {}
            })?;
    }
    let mut count = 0i32;
    let mut updates = Vec::new();
    screen.on_frame({
        let (screen, result) = (screen.clone(), result.clone());
        move || {
            count += 1;
            let mut engine = engine.borrow_mut();
            if args.cost {
                engine.play(1.0 / 120.0);
                if args.state == "sweep" {
                    // The most work there is: new waveforms for every frame.
                    engine.decks[0].tempo = 1.0 + 0.08 * (f64::from(count) / 40.0).sin();
                }
            }
            let begun = Instant::now();
            screen.update(&engine.decks, &engine.mixer, &engine.status);
            updates.push(begun.elapsed());
            if args.cost && count > 5 {
                // The display never asks a hidden window for a frame. This draws
                // the same way; reading the picture back isn't counted.
                if let Err(e) = screen.window().take_snapshot() {
                    *result.borrow_mut() = Err(e.to_string());
                    slint::quit_event_loop().ok();
                }
                if count == 500 {
                    println!("update  {}", spread(&mut updates));
                    println!("drawing {}", spread(&mut frames.borrow_mut()));
                    slint::quit_event_loop().ok();
                }
            } else if count == 8 {
                // Sizes have settled. Moves the choice as a controller's browse
                // knob would.
                // The first turn only chooses the first row.
                screen.move_selection(1);
                screen.move_selection(args.browse - 1);
            } else if let (9, Some((x, y))) = (count, args.click) {
                // Its requests need the engine.
                drop(engine);
                click(&screen, slint::LogicalPosition::new(x, y));
            } else if count == 13 {
                // By now waveforms are drawn to them.
                *result.borrow_mut() = save(&screen, args.shot.as_deref().unwrap_or_default());
                slint::quit_event_loop().ok();
            }
        }
    });
    screen.run()?;
    result.replace(Ok(())).map_err(Into::into)
}

fn click(screen: &Screen, position: slint::LogicalPosition) {
    use slint::platform::{PointerEventButton::Left as button, WindowEvent::*};
    for event in [
        WindowActiveChanged(true),
        PointerMoved { position },
        PointerPressed { position, button },
        PointerReleased { position, button },
    ] {
        screen.window().dispatch_event(event);
    }
}

/// Median, 99th percentile and worst, leaving out the start.
fn spread(times: &mut Vec<Duration>) -> String {
    times.drain(..times.len().min(60));
    times.sort();
    let at = |share: f64| times[((times.len() - 1) as f64 * share) as usize].as_secs_f64() * 1e3;
    format!(
        "median {:.2} ms, 99% {:.2} ms, worst {:.2} ms over {} frames",
        at(0.5),
        at(0.99),
        at(1.0),
        times.len()
    )
}

fn save(screen: &Screen, path: &str) -> Result<(), String> {
    let picture = screen.window().take_snapshot().map_err(|e| e.to_string())?;
    let file = std::fs::File::create(path).map_err(|e| format!("{path}: {e}"))?;
    let mut png = png::Encoder::new(file, picture.width(), picture.height());
    png.set_color(png::ColorType::Rgba);
    png.set_depth(png::BitDepth::Eight);
    png.write_header()
        .and_then(|mut w| w.write_image_data(picture.as_bytes()))
        .map_err(|e| format!("{path}: {e}"))?;
    println!("{path}: {}x{}", picture.width(), picture.height());
    Ok(())
}

/// Stands in for the player: it moves like one, but makes no sound.
struct Engine {
    decks: [DeckView; 2],
    empty: DeckView,
    mixer: MixerView,
    status: Status,
    tracks: [Option<Arc<TrackInfo>>; 2],
    library: Vec<Row>,
    mixes: Vec<MixRow>,
    search: String,
    asked: Vec<Request>,
}

const LIBRARY: [(&str, &str, f64, &str, f64); 14] = [
    ("Night Bus", "Mara Voss", 128.0, "8A", 372.0),
    ("Glass Floor", "Kilo Fern", 127.6, "9A", 408.0),
    ("Paper Moon", "Tessel", 128.0, "9A", 355.0),
    ("Low Tide", "North Pier", 126.0, "10A", 424.0),
    ("Second Sun", "Ines Calder", 128.0, "8A", 390.0),
    ("Old Rooftop", "Attic Choir", 94.0, "3B", 201.0),
    ("Harbour Lights", "Dune Radio", 125.0, "7A", 362.0),
    ("Slow Lantern", "Ode Marsh", 122.0, "4A", 415.0),
    ("Signal Fires", "Juno Hale", 130.0, "11B", 338.0),
    ("Copper Wire", "Tessel", 127.0, "2A", 397.0),
    ("After the Rain", "Lena Quist", 124.0, "5A", 446.0),
    ("Terminal Two", "Kilo Fern", 129.0, "12A", 381.0),
    ("Soft Machine Room", "Pale Engine", 126.5, "1B", 402.0),
    ("Last Train Home", "Mara Voss", 128.0, "6A", 367.0),
];

const MIXES: [(&str, &str, &str, Option<f64>); 5] = [
    ("Friday warm-up", "Today, 21:14", "Night Bus, Glass Floor, Paper Moon", Some(1412.0)),
    ("Bass swap practice", "Today, 18:02", "Night Bus, Glass Floor", Some(316.0)),
    ("Late one", "Yesterday, 23:40", "Low Tide, Second Sun, Copper Wire, After the Rain, Terminal Two, Soft Machine Room, Last Train Home", Some(3874.0)),
    ("Echo outs", "27 December, 16:20", "Second Sun, Old Rooftop", Some(248.0)),
    ("Mix 1", "24 December, 11:05", "Harbour Lights", None),
];

impl Engine {
    fn new(state: &str) -> Self {
        let deck = DeckView {
            tempo: 1.0,
            key_lock: true,
            trim: 0.5,
            high: 0.5,
            mid: 0.5,
            low: 0.5,
            filter: 0.5,
            volume: 0.86,
            ..DeckView::default()
        };
        let mut engine = Self {
            empty: deck.clone(),
            decks: [deck.clone(), deck],
            mixer: MixerView {
                crossfader: 0.5,
                fx_type: "echo",
                fx_deck: 1,
                fx_beats: 0.75,
                fx_depth: 0.5,
                fx_on: false,
                head_mix: 0.3,
                head_level: 0.62,
                level: 0.0,
            },
            status: Status {
                controller: "DDJ-FLX4".into(),
                output: "MacBook Pro Speakers".into(),
                outputs: ["DDJ-FLX4", "MacBook Pro Speakers"]
                    .map(String::from)
                    .into(),
                ..Status::default()
            },
            tracks: [None, None],
            library: LIBRARY
                .iter()
                .map(|&(title, artist, bpm, key, duration)| Row {
                    title: title.into(),
                    artist: artist.into(),
                    key: key.into(),
                    bpm: Some(bpm),
                    duration,
                    note: None,
                })
                .collect(),
            mixes: MIXES
                .iter()
                // The newest has the highest number, as real ones do.
                .zip((1..=5).rev())
                .map(|(&(title, when, tracks, length), id)| MixRow {
                    id,
                    title: title.into(),
                    when: when.into(),
                    tracks: tracks.into(),
                    length,
                })
                .collect(),
            search: String::new(),
            asked: Vec::new(),
        };
        engine.library[6].note = Some("File is missing".into());
        if state == "empty" {
            engine.library.clear();
            engine.mixes.clear();
            engine.status.controller.clear();
            return engine;
        }
        // A big library, to try scrolling.
        for n in engine.library.len()..20_000 {
            let mut row = engine.library[n % LIBRARY.len()].clone();
            row.title = format!("{} {}", row.title, n / LIBRARY.len() + 1);
            row.note = None;
            engine.library.push(row);
        }
        if state == "long" {
            let row = &mut engine.library[0];
            row.title =
                "The Long Way Round to the Harbour (Extended Sunrise Mix, 2024 Remaster)".into();
            row.artist =
                "The Midnight Orchestra of Somewhere Else featuring Wilhelmina Ashworth-Greene"
                    .into();
            row.duration = 4325.0;
            engine.library[1].title = "Donaudampfschifffahrtsgesellschaftskapitän".into();
            engine.library[1].key = "12B".into();
            engine.library[1].bpm = Some(174.0);
            engine.status.output = "Universal Audio Volt 476 USB Interface".into();
            engine.status.controller = "Pioneer DDJ-FLX4 MIDI 1".into();
        }
        engine.put(0, 0);
        engine.put(1, 1);
        let beat = 60.0 / engine.library[0].bpm.unwrap();
        let bar = |n: f64| n * 4.0 * beat + 0.05;
        let one = &mut engine.decks[0];
        one.playing = true;
        one.speed = 1.0;
        one.seconds = bar(if state == "long" { 2004.0 } else { 131.2 });
        one.level = 0.62;
        one.hot_cues = std::array::from_fn(|n| {
            (n < 7).then(|| bar([0.0, 16.0, 32.0, 64.0, 96.0, 128.0, 136.0][n]))
        });
        let two = &mut engine.decks[1];
        two.playing = true;
        two.tempo = 128.0 / 127.6;
        two.speed = two.tempo;
        two.sync = true;
        two.quantize = true;
        two.listening = true;
        two.low = 0.08;
        two.volume = 0.7;
        two.level = 0.4;
        let beat = 60.0 / engine.library[1].bpm.unwrap();
        two.seconds = (4.0 * 3.2) * beat + 0.05;
        two.hot_cues =
            std::array::from_fn(|n| (n < 3).then(|| [0.0, 16.0, 40.0][n] * 4.0 * beat + 0.05));
        two.looping = Some((3.0 * 4.0 * beat + 0.05, 4.0 * 4.0 * beat + 0.05));
        engine.mixer.level = 0.7;
        engine.status.recording = Some(Duration::from_secs(75));
        match state {
            "problem" => {
                engine.status.message = Some("The sound output was unplugged".into());
                engine.status.output.clear();
                engine.status.scanning = Some("Reading 1,204 of 20,000 tracks".into());
                engine.tracks[1] = None;
                engine.decks[1] = engine.empty.clone();
                engine.mixer.fx_on = true;
                engine.mixer.fx_deck = 0;
            }
            "no-mixes" => {
                engine.status.recording = None;
                engine.mixes.clear();
            }
            "start" => {
                engine.decks[1].playing = false;
                engine.decks[1].looping = None;
            }
            "swap" => engine.decks[1].looping = None,
            "corrected" => {
                for track in engine.tracks.iter_mut().flatten() {
                    for section in &mut Arc::make_mut(track).sections {
                        section.name = "Breakdown".into();
                        section.corrected = true;
                    }
                }
            }
            "drift" => engine.decks[1].tempo *= 1.02,
            "busy" => {
                engine.status.recording = None;
                engine.status.busy = Some("Getting the mix ready".into());
            }
            "exporting" => {
                engine.status.export = Some(Exporting {
                    words: "Exporting Friday warm-up, 42%".into(),
                    done: Some(42),
                });
            }
            "exported" => {
                engine.status.export = Some(Exporting {
                    words: "Saved as Friday warm-up.wav in the folder Music".into(),
                    done: None,
                });
            }
            "measuring" => engine.status.busy = Some("Measuring the mix".into()),
            "looking" => engine.status.busy = Some("Looking for other takes".into()),
            "replay" | "skip" | "note-replay" | "compare-replay" => {
                engine.status.recording = None;
                engine.status.replay = Some(Replaying {
                    id: 5,
                    title: "Friday warm-up".into(),
                    at: 512.0,
                    length: 1412.0,
                });
                if state == "skip" {
                    engine.status.busy = Some("Getting the mix ready".into());
                }
            }
            "found" => engine.library.truncate(3),
            _ => {}
        }
        engine
    }

    fn rows(&self) -> Vec<Row> {
        let words = self.search.to_lowercase();
        let fits = |r: &&Row| {
            format!("{} {}", r.title, r.artist)
                .to_lowercase()
                .contains(&words)
        };
        self.library.iter().filter(fits).cloned().collect()
    }

    fn put(&mut self, deck: usize, row: usize) {
        let row = self.rows()[row].clone();
        let bpm = row.bpm.unwrap_or(120.0);
        self.tracks[deck] = Some(Arc::new(made_up(&row, bpm)));
        let d = &mut self.decks[deck];
        *d = DeckView {
            loaded: true,
            seconds: 0.0,
            looping: None,
            hot_cues: Default::default(),
            cue: 0.0,
            ..d.clone()
        };
    }

    fn play(&mut self, passed: f64) {
        for (d, track) in self.decks.iter_mut().zip(&self.tracks) {
            let Some(track) = track else { continue };
            d.bpm = track.bpm * d.tempo;
            d.speed = if d.playing && !d.touched {
                d.tempo
            } else {
                0.0
            };
            d.seconds += d.speed * passed;
            if let Some((from, to)) = d.looping {
                if d.seconds >= to {
                    d.seconds -= to - from;
                }
            }
            if d.seconds >= track.duration {
                d.seconds = track.duration;
                d.playing = false;
            }
            let bin = (d.seconds * track.bins_per_second) as usize;
            let loud = track
                .waveform
                .get(bin)
                .map_or(0.0, |b| f64::from(b[3]) / 255.0);
            d.level = if d.playing {
                loud.max(d.level * 0.93)
            } else {
                0.0
            };
        }
        self.mixer.level = self
            .decks
            .iter()
            .map(|d| d.level * d.volume)
            .fold(0.0, f64::max);
        if let Some(replay) = &mut self.status.replay {
            replay.at = (replay.at + passed).min(replay.length);
        }
        if let Some(time) = &mut self.status.recording {
            *time += Duration::from_secs_f64(passed);
        }
    }

    fn answer(&mut self, request: Request, screen: &Screen) {
        match request {
            Request::Output(name) => self.status.output = name,
            Request::Action(action) => self.act(&action),
            Request::Load { deck, row } => {
                let deck = usize::from(deck) - 1;
                self.put(deck, row);
                screen.set_track(deck as u8 + 1, self.tracks[deck].clone());
            }
            Request::Search(words) => {
                self.search = words;
                screen.set_rows(self.rows());
            }
            Request::AddFolder => println!("This example has no folders to add."),
            Request::Replay { mix, from } => {
                let mix = &self.mixes[mix];
                self.status.replay = Some(Replaying {
                    id: mix.id,
                    title: mix.title.clone(),
                    at: from,
                    length: mix.length.unwrap_or(300.0),
                });
            }
            Request::StopReplay | Request::TakeOver => self.status.replay = None,
            Request::RenameMix { mix, title } => {
                self.mixes[mix].title = title;
                screen.set_mixes(self.mixes.clone());
            }
            Request::Takes { mix } => screen.set_takes(Found {
                mix: self.mixes[mix].id,
                takes: takes(false),
                ..Found::default()
            }),
            Request::StopTakes => {}
            Request::Join { first, second } => {
                let (a, b) = (&self.mixes[first], &self.mixes[second]);
                let joined = MixRow {
                    id: self.mixes.iter().map(|m| m.id).max().unwrap_or(0) + 1,
                    title: "Set".into(),
                    tracks: format!("{}, {}", a.tracks, b.tracks),
                    ..a.clone()
                };
                self.mixes.insert(0, joined);
                screen.set_mixes(self.mixes.clone());
            }
            Request::Notes { mix } => {
                screen.set_notes(self.mixes[mix].id, Some(Arc::new(blends())));
            }
            Request::Correct { deck, section } => {
                self.label(deck, screen, |s| {
                    if s.start == section.start {
                        *s = Section {
                            corrected: true,
                            ..section.clone()
                        };
                    }
                });
            }
            Request::UndoCorrection { deck, start, .. } => {
                let track = self.tracks[usize::from(deck) - 1].clone();
                let Some(track) = track else { return };
                let row = Row {
                    title: track.title.clone(),
                    duration: track.duration,
                    ..Row::default()
                };
                let measured = made_up(&row, track.bpm).sections;
                self.label(deck, screen, |s| {
                    if s.start == start {
                        s.clone_from(measured.iter().find(|m| m.start == start).unwrap());
                    }
                });
            }
            Request::Export { mix } => {
                self.status.export = Some(Exporting {
                    words: format!("Exporting {}, 42%", self.mixes[mix].title),
                    done: Some(42),
                });
            }
            Request::CancelExport => self.status.export = None,
            Request::Record(on) => self.status.recording = on.then_some(Duration::ZERO),
        }
    }

    fn label(&mut self, deck: u8, screen: &Screen, change: impl FnMut(&mut Section)) {
        if let Some(track) = &mut self.tracks[usize::from(deck) - 1] {
            let track = Arc::make_mut(track);
            track.sections.iter_mut().for_each(change);
            screen.set_sections(deck, track.sections.clone());
        }
    }

    fn act(&mut self, action: &Action) {
        let v = match &action.value {
            Value::Number(v) => *v,
            Value::Text(name) => {
                let names = [
                    "echo",
                    "reverb",
                    "trans",
                    "ping_pong",
                    "flanger",
                    "phaser",
                    "roll",
                    "brake",
                    "noise",
                ];
                if let Some(name) = names.iter().find(|n| *n == name) {
                    self.mixer.fx_type = name;
                }
                return;
            }
        };
        let on = v > 0.0;
        let m = &mut self.mixer;
        match action.control {
            Control::Crossfader => m.crossfader = v,
            Control::FxDeck => m.fx_deck = v as u8,
            Control::FxBeats => m.fx_beats = v,
            Control::FxDepth => m.fx_depth = v,
            Control::FxOn => m.fx_on = on,
            Control::HeadMix => m.head_mix = v,
            Control::HeadLevel => m.head_level = v,
            _ => {}
        }
        let Some(i) = action.deck.map(|d| usize::from(d) - 1) else {
            return;
        };
        let bpm = self.tracks[i].as_ref().map_or(120.0, |t| t.bpm);
        let d = &mut self.decks[i];
        match action.control {
            Control::Play => d.playing = on,
            Control::Cue if on && d.playing => (d.playing, d.seconds) = (false, d.cue),
            Control::Cue if on => d.cue = d.seconds,
            Control::HotCue => {
                let cue = &mut d.hot_cues[v as usize - 1];
                match cue {
                    Some(at) => d.seconds = *at,
                    None => *cue = Some(d.seconds),
                }
            }
            Control::HotCueClear => d.hot_cues[v as usize - 1] = None,
            Control::Seek => d.seconds = v,
            Control::Jog => d.seconds += v * 0.001,
            Control::Scratch => d.seconds = (d.seconds + v / 200.0).max(0.0),
            Control::Touch => d.touched = on,
            Control::Loop => {
                let to = d.seconds + v * 60.0 / bpm;
                d.looping = match d.looping {
                    Some((a, b)) if ((b - a) * bpm / 60.0 - v).abs() < 0.01 => None,
                    Some((a, _)) => Some((a, a + v * 60.0 / bpm)),
                    None => Some((d.seconds, to)),
                };
            }
            Control::Tempo => d.tempo = v,
            Control::Sync => d.sync = on,
            Control::KeyLock => d.key_lock = on,
            Control::Quantize => d.quantize = on,
            Control::Trim => d.trim = v,
            Control::EqHigh => d.high = v,
            Control::EqMid => d.mid = v,
            Control::EqLow => d.low = v,
            Control::Filter => d.filter = v,
            Control::Volume => d.volume = v,
            Control::Listen => d.listening = on,
            _ => {}
        }
    }
}

/// Three blends: one with the longest notes there are, one with nothing to
/// say and one that is hard to measure.
fn blends() -> Vec<Blend> {
    let note = |about, at, what: &str, hint: &str, why, how| Note {
        about,
        at,
        what: what.into(),
        hint: hint.into(),
        help: Help { why, how },
    };
    let known = Facts {
        beats: Some(Beats::default()),
        bass: Some(Bass::default()),
        start: Some(Start::default()),
        volume: Some(Volume::default()),
        effects: Some(Vec::new()),
        ..Facts::default()
    };
    let blend = |from: &str, to: &str, start, end, notes| Blend {
        from: from.into(),
        to: to.into(),
        sounds: [from, to].map(String::from),
        start,
        end,
        facts: known.clone(),
        notes,
    };
    let mut unsure = blend(
        "Paper Moon (Extended Sunrise Mix, 2024 Remaster)",
        "The Long Way Round to the Harbour (The Midnight Orchestra Remix)",
        1130.0,
        1161.0,
        Vec::new(),
    );
    unsure.facts.beats = None;
    unsure.facts.start = None;
    unsure.facts.effects = None;
    vec![
        blend(
            "Night Bus",
            "Glass Floor",
            312.0,
            374.0,
            vec![
                note(
                    About::Start,
                    312.0,
                    "The new track started 3 bars after a phrase began",
                    "Start it 3 bars earlier, as the phrase begins",
                    "Its changes come after the old track has already moved on.",
                    "Set a hot cue where it starts, and press it as the phrase begins.",
                ),
                note(
                    About::Beats,
                    318.0,
                    "The beats slid from 104 to 238 ms apart, at 127.6 and 128.4 BPM",
                    "Match the tempos, or press Sync, before the fader goes up",
                    "The kicks keep pulling apart, so the blend never settles.",
                    "Move the tempo slider until both decks show the same BPM.",
                ),
                note(
                    About::Bass,
                    331.0,
                    "Both basslines played together for 26 s",
                    "Keep one low knob down until you swap them",
                    "Two basslines at once sound muddy and can drown the kick.",
                    "Start with the new track's low knob down. Swap both as a phrase begins.",
                ),
                note(
                    About::Keys,
                    338.0,
                    "Both melodies played for 124 s in distant keys, 10A and 12B",
                    "Blend where one of them has only drums",
                    "Notes from distant keys rub against each other and can sound sour.",
                    "Look at the waveform labels for a part without melody.",
                ),
            ],
        ),
        blend("Glass Floor", "Paper Moon", 698.0, 745.0, Vec::new()),
        unsure,
    ]
}

/// A blend that left effects on, with the longest words there are for that.
fn left_on() -> Blend {
    let note = |what: &str, hint: &str, why, how| Note {
        about: About::Effects,
        at: 374.0,
        what: what.into(),
        hint: hint.into(),
        help: Help { why, how },
    };
    let mut blend = blends().remove(0);
    blend.notes = vec![
        note(
            "Ping pong stayed on the new track for 124 bars after the blend",
            "Switch it off as the old track goes out",
            "The repeats pile up over each new kick, so the track sounds blurred.",
            "On the DDJ-FLX4, press Beat FX ON/OFF. Its light goes out.",
        ),
        note(
            "The new track stayed filtered for 124 bars after the blend",
            "Turn the filter back to the middle as the old track goes out",
            "The filter takes the highs away, so the new track sounds dull.",
            "On the DDJ-FLX4 it is the CFX knob. The middle is off.",
        ),
    ];
    blend
}

/// Other takes of a blend in the first mix. The long one has the longest
/// words there are, and more than one blend.
fn takes(long: bool) -> Vec<Arc<Take>> {
    let blend = |start, length, facts| Blend {
        from: "Night Bus".into(),
        to: "Glass Floor".into(),
        sounds: ["1", "2"].map(String::from),
        start,
        end: start + length,
        facts,
        notes: Vec::new(),
    };
    let facts = |beats, bass, bars: i32, dip, step, bpm, clash| Facts {
        beats: Some(Beats {
            average: beats,
            apart: 6.0,
            apart_at: 318.0,
            ..Beats::default()
        }),
        bass: Some(Bass {
            together: bass,
            longest: bass,
            at: 331.0,
        }),
        start: Some(Start {
            at: 312.0,
            bars,
            beats: f64::from(bars) * 4.0,
            on_phrase: false,
        }),
        volume: Some(Volume {
            before: Some(-9.0),
            after: Some(-9.0 + step),
            lowest: -9.0 + f64::min(step, 0.0) - dip,
            lowest_at: 340.0,
            faders: dip,
            alike: true,
        }),
        tempo: Some(Tempo {
            bpm: [127.6, bpm],
            stretch: [0.0, bpm / 127.6 - 1.0],
            fits: true,
        }),
        keys: Some(Keys {
            keys: ["10A", "12B"].map(String::from),
            fit: false,
            melodies: clash,
            at: 338.0,
        }),
        effects: Some(Vec::new()),
    };
    let [mut older, mut newer] = if long {
        [
            facts(0.012, 0.0, 0, 0.0, 0.4, 127.6, 0.0),
            facts(0.238, 126.0, -4, 14.0, -12.0, 138.4, 124.0),
        ]
    } else {
        [
            facts(0.041, 4.0, 1, 7.0, 0.2, 127.6, 0.0),
            facts(0.009, 16.0, 0, 0.5, -0.4, 127.6, 3.0),
        ]
    };
    if !long {
        older.keys = None;
    }
    let ping_pong = |bars| Effect {
        name: "ping_pong",
        on_new: true,
        after: bars,
        alone: bars,
        ..Effect::default()
    };
    if long {
        older.effects = Some(vec![ping_pong(2.0)]);
        newer.effects = Some(vec![ping_pong(124.0)]);
    }
    let (mut before, mut after) = (
        vec![blend(62.0, 31.0, older)],
        vec![blend(312.0, 62.0, newer)],
    );
    if long {
        let same = blend(1130.0, 31.0, after[0].facts.clone());
        let mut other = Blend {
            from: "Paper Moon (Extended Sunrise Mix, 2024 Remaster)".into(),
            to: "The Long Way Round to the Harbour (The Midnight Orchestra Remix)".into(),
            sounds: ["3", "4"].map(String::from),
            ..same.clone()
        };
        before.push(other.clone());
        other.facts = before[0].facts.clone();
        after.extend([other, same]);
    }
    let take = |mix, before: &[Blend]| {
        Arc::new(Take {
            mixes: [5, mix],
            comparison: compare(before, &after),
        })
    };
    vec![take(4, &before), take(2, &before)]
}

/// A track with an intro, drops and breaks, drawn from sums.
fn made_up(row: &Row, bpm: f64) -> TrackInfo {
    const BINS: f64 = 150.0;
    let first = 0.05;
    let seed = row.title.len() as f64;
    let beat = 60.0 / bpm;
    // Drums, bass, melody, for each eighth of the track.
    let parts = [
        [0.9, 0.0, 0.1],
        [0.95, 0.6, 0.3],
        [1.0, 0.9, 0.8],
        [0.1, 0.1, 0.7],
        [0.5, 0.2, 0.8],
        [1.0, 1.0, 0.9],
        [0.95, 0.8, 0.4],
        [0.8, 0.0, 0.1],
    ];
    let bins = (row.duration * BINS) as usize;
    let noise = |n: f64| {
        ((n * 12.9898 + seed * 78.233).sin() * 43_758.545)
            .fract()
            .abs()
    };
    let waveform = (0..bins)
        .map(|i| {
            let t = i as f64 / BINS;
            let beats = (t - first) / beat;
            let [drums, bass, tune] = parts[(t / row.duration * 8.0) as usize % 8];
            let since = beats.rem_euclid(1.0) * beat;
            let kick = drums * (-since * 11.0).exp();
            let snare = if (beats.floor() as i64).rem_euclid(2) == 1 {
                drums * (-since * 16.0).exp()
            } else {
                0.0
            };
            let hat = drums * (-((beats + 0.5).rem_euclid(1.0)) * beat * 26.0).exp();
            let line =
                bass * 0.55 * (0.6 + 0.4 * (beats * 2.0).floor().sin()) * (since * 14.0).min(1.0);
            let sung =
                tune * (0.3 + 0.25 * (beats * 0.8 + seed).sin() * noise((beats * 4.0).floor()));
            let low = (kick.max(line) * 235.0) as u8;
            let mid = ((snare * 0.55).max(sung).max(kick * 0.35) * 220.0) as u8;
            let high = ((hat * 0.36).max(snare * 0.42).max(sung * 0.3)
                * (0.7 + 0.3 * noise(i as f64))
                * 220.0) as u8;
            [low, mid, high, low.max(mid).max(high)]
        })
        .collect();
    TrackInfo {
        title: row.title.clone(),
        artist: row.artist.clone(),
        key: row.key.clone(),
        bpm,
        duration: row.duration,
        waveform,
        bins_per_second: BINS,
        beats: (0..((row.duration - first) / beat) as usize)
            .map(|n| first + n as f64 * beat)
            .collect(),
        sections: [
            "Intro",
            "Build",
            "Drop",
            "Breakdown",
            "Build",
            "Drop",
            "Chorus",
            "Outro",
        ]
        .iter()
        .zip(parts)
        .enumerate()
        .map(|(n, (name, [drums, bass, melody]))| Section {
            start: n as f64 * row.duration / 8.0,
            end: (n + 1) as f64 * row.duration / 8.0,
            name: (*name).into(),
            drums: drums > 0.4,
            bass: bass > 0.4,
            melody: melody > 0.4,
            corrected: false,
        })
        .collect(),
    }
}
