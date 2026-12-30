use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use midir::{
    Ignore, MidiIO, MidiInput, MidiInputConnection, MidiInputPort, MidiOutput,
    MidiOutputConnection, MidiOutputPort,
};
use segue_player::Monitor;

use crate::flx4::HELLO;
use crate::{Event, Flx4};

/// Part of the name of the unit's MIDI ports.
const NAME: &str = "DDJ-FLX4";
/// What Segue is called in the system's list of MIDI apps.
const CLIENT: &str = "Segue";
/// How often to look for the unit being plugged in or pulled out.
const LOOK: Duration = Duration::from_millis(500);
/// How often the unit is told that Segue is there.
const KEEP_ALIVE: Duration = Duration::from_millis(200);
/// How often the lights are brought up to date.
const LIGHTS: Duration = Duration::from_millis(30);
/// How long the last messages get to reach the unit.
const DELIVERY: Duration = Duration::from_millis(100);
/// The longest to wait for the lights to go out when closing.
const GOODBYE: Duration = Duration::from_millis(500);

/// Keeps a DDJ-FLX4 connected until it is dropped, whenever one is plugged in.
pub struct Connection {
    connected: Arc<AtomicBool>,
    /// Dropping it stops the thread.
    stop: Option<Sender<()>>,
    /// Closes when the thread has finished.
    finished: Receiver<()>,
}

impl Connection {
    /// Starts looking for the unit and returns at once. `on_event` is called
    /// for everything done on it, on the system's MIDI thread, so it should
    /// be quick. `monitor` is asked for what is playing at every message and
    /// every look at the lights, so it can change from one mix to another.
    pub fn open(
        monitor: impl Fn() -> Monitor + Send + 'static,
        on_event: impl FnMut(Event) + Send + 'static,
    ) -> Self {
        Self::open_named(NAME, monitor, on_event)
    }

    fn open_named(
        name: &str,
        monitor: impl Fn() -> Monitor + Send + 'static,
        on_event: impl FnMut(Event) + Send + 'static,
    ) -> Self {
        let connected = Arc::new(AtomicBool::new(false));
        let (stop, stopped) = mpsc::channel();
        let (finish, finished) = mpsc::channel();
        let keeper = Keeper {
            name: name.into(),
            desk: Arc::new(Mutex::new(Desk {
                flx4: Flx4::new(),
                monitor: Box::new(monitor),
                on_event: Box::new(on_event),
                events: Vec::new(),
            })),
            connected: connected.clone(),
            ports: None,
            unit: None,
        };
        // Without a thread there is no controller, but Segue still works.
        _ = std::thread::Builder::new()
            .name("controller".into())
            .spawn(move || {
                keeper.run(&stopped);
                drop(finish);
            });
        Self {
            connected,
            stop: Some(stop),
            finished,
        }
    }

    /// Whether the unit is plugged in and working.
    pub fn connected(&self) -> bool {
        self.connected.load(Ordering::Relaxed)
    }
}

impl Drop for Connection {
    /// Turns the lights off. The wait is short in case the system's MIDI is
    /// stuck.
    fn drop(&mut self) {
        drop(self.stop.take());
        _ = self.finished.recv_timeout(GOODBYE);
    }
}

/// What the MIDI thread and the lights share.
struct Desk {
    flx4: Flx4,
    monitor: Box<dyn Fn() -> Monitor + Send>,
    on_event: Box<dyn FnMut(Event) + Send>,
    /// Kept so that a message needs no new memory.
    events: Vec<Event>,
}

impl Desk {
    fn message(&mut self, bytes: &[u8]) {
        let monitor = (self.monitor)();
        let decks = [monitor.deck(1), monitor.deck(2)];
        let mixer = monitor.mixer();
        self.flx4.message(bytes, &decks, &mixer, &mut self.events);
        self.send();
    }

    fn unplugged(&mut self) {
        self.flx4.unplugged(&mut self.events);
        self.send();
    }

    fn send(&mut self) {
        self.events.drain(..).for_each(&mut self.on_event);
    }

    fn lights(&mut self) -> Vec<[u8; 3]> {
        let monitor = (self.monitor)();
        let decks = [monitor.deck(1), monitor.deck(2)];
        self.flx4.lights(&decks, &monitor.mixer())
    }
}

fn lock(desk: &Mutex<Desk>) -> MutexGuard<'_, Desk> {
    desk.lock().unwrap_or_else(|e| e.into_inner())
}

/// For seeing which ports there are. One is kept for as long as it is needed:
/// connecting uses one up, and macOS only keeps the list current for a thread
/// that has one.
struct Ports {
    input: MidiInput,
    output: MidiOutput,
}

impl Ports {
    fn new() -> Option<Self> {
        Some(Self {
            input: MidiInput::new(CLIENT).ok()?,
            output: MidiOutput::new(CLIENT).ok()?,
        })
    }

    /// The unit's ports, once it has both.
    fn find(&self, name: &str) -> Option<(MidiInputPort, MidiOutputPort)> {
        Some((named(&self.input, name)?, named(&self.output, name)?))
    }
}

fn named<T: MidiIO>(io: &T, name: &str) -> Option<T::Port> {
    let is = |p: &T::Port| io.port_name(p).is_ok_and(|n| n.contains(name));
    io.ports().into_iter().find(is)
}

/// A unit that is plugged in. Dropping it closes its ports.
struct Unit {
    ports: (MidiInputPort, MidiOutputPort),
    _input: MidiInputConnection<()>,
    output: MidiOutputConnection,
    /// When it was last sent [`HELLO`].
    greeted: Option<Instant>,
}

impl Unit {
    fn open(ports: (MidiInputPort, MidiOutputPort), desk: &Arc<Mutex<Desk>>) -> Option<Self> {
        let output = MidiOutput::new(CLIENT).ok()?;
        let output = output.connect(&ports.1, "Lights").ok()?;
        let mut input = MidiInput::new(CLIENT).ok()?;
        input.ignore(Ignore::All);
        let shared = desk.clone();
        // Held until the caller knows, so that no message can get in first.
        let mut desk = lock(desk);
        let input = input
            .connect(
                &ports.0,
                "Moves",
                move |_, bytes, _| lock(&shared).message(bytes),
                (),
            )
            .ok()?;
        (desk.on_event)(Event::Connected);
        Some(Self {
            ports,
            _input: input,
            output,
            greeted: None,
        })
    }

    /// Sends what is due. `None` means the unit has stopped taking it.
    fn update(&mut self, desk: &Mutex<Desk>) -> Option<()> {
        // The first one asks where the knobs are.
        if self.greeted.is_none_or(|at| at.elapsed() >= KEEP_ALIVE) {
            self.greeted = Some(Instant::now());
            self.output.send(&HELLO).ok()?;
        }
        let lights = lock(desk).lights();
        self.send(&lights)
    }

    fn send(&mut self, lights: &[[u8; 3]]) -> Option<()> {
        lights.iter().try_for_each(|m| self.output.send(m).ok())
    }
}

/// The thread that opens and closes the unit, and keeps its lights right.
struct Keeper {
    name: String,
    desk: Arc<Mutex<Desk>>,
    connected: Arc<AtomicBool>,
    ports: Option<Ports>,
    unit: Option<Unit>,
}

impl Keeper {
    fn run(mut self, stopped: &Receiver<()>) {
        let mut looked: Option<Instant> = None;
        while stopped.try_recv() == Err(TryRecvError::Empty) {
            if looked.is_none_or(|at| at.elapsed() >= LOOK) {
                looked = Some(Instant::now());
                self.look();
            }
            if let Some(unit) = &mut self.unit {
                if unit.update(&self.desk).is_none() {
                    self.close();
                }
            }
            wait(LIGHTS);
        }
        if let Some(unit) = &mut self.unit {
            let off = lock(&self.desk).flx4.lights_off();
            _ = unit.send(&off);
            // Closing at once can lose what is still on its way.
            wait(DELIVERY);
        }
        self.close();
    }

    /// Opens a unit that has been plugged in, and closes one that is gone.
    fn look(&mut self) {
        if self.ports.is_none() {
            self.ports = Ports::new();
        }
        let there = self.ports.as_ref().and_then(|p| p.find(&self.name));
        if self.unit.as_ref().map(|u| &u.ports) == there.as_ref() {
            return;
        }
        self.close();
        self.unit = there.and_then(|ports| Unit::open(ports, &self.desk));
        self.connected.store(self.unit.is_some(), Ordering::Relaxed);
    }

    fn close(&mut self) {
        // The ports close first, so that nothing can be pressed afterwards.
        if self.unit.take().is_some() {
            lock(&self.desk).unplugged();
        }
        self.connected.store(false, Ordering::Relaxed);
    }
}

/// Waits. On macOS, news of a unit being plugged in or pulled out only arrives
/// while the thread that first used MIDI runs its run loop, so this runs it.
#[cfg(target_os = "macos")]
fn wait(time: Duration) {
    use std::ffi::c_void;
    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        static kCFRunLoopDefaultMode: *const c_void;
        fn CFRunLoopRunInMode(mode: *const c_void, seconds: f64, one_source: u8) -> i32;
    }
    let start = Instant::now();
    // SAFETY: it runs this thread's own run loop, in a mode that always exists.
    unsafe { CFRunLoopRunInMode(kCFRunLoopDefaultMode, time.as_secs_f64(), 0) };
    // With nothing to wait for, it returns at once.
    std::thread::sleep(time.saturating_sub(start.elapsed()));
}

#[cfg(not(target_os = "macos"))]
fn wait(time: Duration) {
    std::thread::sleep(time);
}

/// These use a pretend unit made of virtual MIDI ports, which only macOS and
/// Linux have. Segue is tested on macOS.
#[cfg(all(test, target_os = "macos"))]
mod tests {
    use midir::os::unix::{VirtualInput, VirtualOutput};
    use segue_mixlog::{Action, Control};
    use segue_player::{record, Live, Tracks};

    use super::*;

    /// The computer's side of a pretend unit.
    struct Pretend {
        heard: Receiver<Vec<u8>>,
        keys: MidiOutputConnection,
        _lights: MidiInputConnection<()>,
    }

    impl Pretend {
        fn plug_in(name: &str) -> Self {
            let (tell, heard) = mpsc::channel();
            let lights = MidiInput::new("Pretend unit")
                .unwrap()
                .create_virtual(name, move |_, m, _| _ = tell.send(m.to_vec()), ())
                .unwrap();
            let keys = MidiOutput::new("Pretend unit")
                .unwrap()
                .create_virtual(name)
                .unwrap();
            Self {
                heard,
                keys,
                _lights: lights,
            }
        }

        /// Waits until it is sent this.
        fn hears(&self, message: &[u8]) -> bool {
            let end = Instant::now() + SOON;
            while let Ok(m) = self
                .heard
                .recv_timeout(end.saturating_duration_since(Instant::now()))
            {
                if m == message {
                    return true;
                }
            }
            false
        }
    }

    const SOON: Duration = Duration::from_secs(5);

    fn wait_until(what: &str, is: impl Fn() -> bool) {
        let end = Instant::now() + SOON;
        while !is() {
            assert!(Instant::now() < end, "still not {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn live() -> Live {
        record(48_000, Tracks::default()).unwrap().2
    }

    #[test]
    fn a_unit_can_come_and_go() {
        // Its own name, so that two runs at once don't meet.
        let name = &format!("Segue test unit {}", std::process::id());
        let monitor = live().monitor();
        let (tell, events) = mpsc::channel();
        let start = Instant::now();
        let connection =
            Connection::open_named(name, move || monitor.clone(), move |e| _ = tell.send(e));
        assert!(start.elapsed() < Duration::from_millis(100));
        std::thread::sleep(LOOK * 2);
        assert!(!connection.connected());

        let touch = |v: f64| Event::Action(Action::deck(1, Control::Touch, v));
        for _ in 0..2 {
            let mut unit = Pretend::plug_in(name);
            wait_until("connected", || connection.connected());
            assert_eq!(events.recv_timeout(SOON), Ok(Event::Connected));
            assert!(unit.hears(&HELLO));
            // The first lights include the hot cue mode's.
            assert!(unit.hears(&[0x90, 0x1B, 0x7F]));
            assert!(unit.hears(&HELLO), "again, to keep it awake");

            unit.keys.send(&[0x90, 0x36, 0x7F]).unwrap();
            assert_eq!(events.recv_timeout(SOON), Ok(touch(1.0)));
            // A light that follows a button on the unit itself.
            unit.keys.send(&[0x91, 0x20, 0x7F]).unwrap();
            assert!(unit.hears(&[0x91, 0x20, 0x7F]));

            drop(unit);
            wait_until("gone", || !connection.connected());
            // The hand that was on the wheel went with it.
            assert_eq!(events.recv_timeout(SOON), Ok(touch(0.0)));
        }

        let unit = Pretend::plug_in(name);
        wait_until("connected", || connection.connected());
        assert!(unit.hears(&[0x91, 0x1B, 0x7F]));
        let start = Instant::now();
        drop(connection);
        assert!(start.elapsed() < GOODBYE);
        assert!(unit.hears(&[0x91, 0x1B, 0]), "its lights go out");
    }

    #[test]
    fn nothing_comes_before_the_news_that_it_is_connected() {
        let name = &format!("Segue busy unit {}", std::process::id());
        let monitor = live().monitor();
        let (tell, events) = mpsc::channel();
        let _connection =
            Connection::open_named(name, move || monitor.clone(), move |e| _ = tell.send(e));
        for _ in 0..3 {
            // Someone is already playing on it as it is plugged in.
            let mut unit = Pretend::plug_in(name);
            let end = Instant::now() + SOON;
            let first = loop {
                assert!(Instant::now() < end, "still not connected");
                unit.keys.send(&[0x90, 0x10, 0x7F]).unwrap();
                if let Ok(first) = events.try_recv() {
                    break first;
                }
            };
            assert_eq!(first, Event::Connected);
            drop(unit);
            std::thread::sleep(LOOK * 3);
            while events.try_recv().is_ok() {}
        }
    }

    #[test]
    fn it_follows_whatever_is_playing_now() {
        let name = &format!("Segue moving unit {}", std::process::id());
        let (_, mut hands, mut other, _recorded) = record(48_000, Tracks::default()).unwrap();
        hands.send(Action::deck(1, Control::Listen, 1.0)).unwrap();
        other.render(&mut [0.0; 1024]);
        let playing = Arc::new(Mutex::new(live().monitor()));
        let now = playing.clone();
        let (tell, events) = mpsc::channel();
        let connection = Connection::open_named(
            name,
            move || now.lock().unwrap().clone(),
            move |e| _ = tell.send(e),
        );
        let mut unit = Pretend::plug_in(name);
        assert_eq!(events.recv_timeout(SOON), Ok(Event::Connected));
        let listen = |v: f64| Event::Action(Action::deck(1, Control::Listen, v));
        assert!(unit.hears(&[0x90, 0x54, 0]));
        unit.keys.send(&[0x90, 0x54, 0x7F]).unwrap();
        assert_eq!(events.recv_timeout(SOON), Ok(listen(1.0)));

        *playing.lock().unwrap() = other.monitor();
        assert!(unit.hears(&[0x90, 0x54, 0x7F]));
        unit.keys.send(&[0x90, 0x54, 0x7F]).unwrap();
        assert_eq!(events.recv_timeout(SOON), Ok(listen(0.0)));
        drop(connection);
    }

    #[test]
    fn without_a_unit_nothing_happens() {
        let monitor = live().monitor();
        let connection =
            Connection::open_named("No such unit", move || monitor.clone(), |_| panic!());
        std::thread::sleep(LOOK * 2);
        assert!(!connection.connected());
        let start = Instant::now();
        drop(connection);
        assert!(start.elapsed() < GOODBYE);
    }
}
