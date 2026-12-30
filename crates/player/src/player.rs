use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Instant;

use opendj_control::ControlRegistry;
use opendj_engine::engine::{Command, Engine, EngineInput};
use opendj_engine::Track;
use segue_mixlog::{Control, Value};

use crate::controls::{Controls, DECKS};
use crate::{Monitor, Refusal, OUTPUTS, STEP};

/// Sample rates a mix can be played at, in Hz.
const SAMPLE_RATES: std::ops::RangeInclusive<u32> = 8_000..=192_000;

/// openDJ's engine, set up Segue's way and moved one step at a time.
pub struct Player {
    registry: Arc<ControlRegistry>,
    engine: Engine,
    input: EngineInput,
    controls: Controls,
    frame: u64,
}

impl Player {
    pub fn new(sample_rate: u32) -> Result<Box<Self>, String> {
        if !SAMPLE_RATES.contains(&sample_rate) {
            return Err(format!("can't play at {sample_rate} Hz"));
        }
        let build = move || {
            let registry = ControlRegistry::new();
            let (engine, input) = Engine::new(&registry, f64::from(sample_rate));
            let controls = Controls::new(&registry)?;
            Ok(Box::new(Self {
                registry,
                engine,
                input,
                controls,
                frame: 0,
            }))
        };
        // Building the engine takes more stack than an ordinary thread has.
        std::thread::Builder::new()
            .name("engine start".into())
            .stack_size(16 << 20)
            .spawn(build)
            .map_err(|e| e.to_string())?
            .join()
            .map_err(|_| "the engine failed to start".to_string())?
    }

    /// The frame the next step starts on.
    pub fn frame(&self) -> u64 {
        self.frame
    }

    pub fn monitor(&self) -> Monitor {
        let positions = self.engine.visual_positions();
        let now = move |deck| positions.position(deck, Instant::now());
        self.controls.monitor(self.registry.clone(), Arc::new(now))
    }

    /// The same, but each deck's place is where the last step left it, not
    /// where the sound must have got to by now. For working something out
    /// faster than it plays.
    pub fn exact_monitor(&self) -> Monitor {
        let positions = self.engine.visual_positions();
        // Every step from here on is later than this, and the engine only
        // guesses ahead from a step to a later time.
        let then = Instant::now();
        let at = move |deck| positions.position(deck, then);
        self.controls.monitor(self.registry.clone(), Arc::new(at))
    }

    /// Does what the DJ did. It is heard from the next step. A load needs the
    /// track, which someone else must keep hold of too: the engine may not
    /// free it.
    pub fn apply(
        &mut self,
        deck: Option<u8>,
        control: Control,
        value: &Value,
        track: Option<&Arc<Track>>,
    ) -> Result<(), Refusal> {
        let deck = match deck {
            None => None,
            Some(d) if (1..=DECKS as u8).contains(&d) => Some(usize::from(d) - 1),
            Some(_) => return Err(Refusal::NoSuchDeck),
        };
        match (control, value) {
            (Control::Load, Value::Text(_)) => {
                let deck = deck.ok_or(Refusal::NeedsDeck)?;
                let track = track.ok_or(Refusal::UnknownTrack)?.clone();
                let length = track.duration;
                // Tracks the engine has finished with.
                self.input.collect_garbage();
                self.input
                    .send(Command::Load { deck, track })
                    .map_err(|_| Refusal::TooManyLoads)?;
                self.controls.loaded(deck, length);
                Ok(())
            }
            (Control::FxType, Value::Text(name)) => self.controls.effect(name),
            (c, Value::Number(v)) => self.controls.number(deck, c, *v),
            (_, Value::Text(_)) => Err(Refusal::WrongKind),
        }
    }

    /// Plays one step: the main mix on the first two channels and the
    /// headphones on the others.
    pub fn step(&mut self, out: &mut [f32; STEP * OUTPUTS]) {
        self.engine.process(out, OUTPUTS);
        self.frame += STEP as u64;
    }

    /// Every control in the engine: what the screen shows, including where
    /// each deck is and what its meters read.
    pub fn state(&self) -> State {
        let mut all = BTreeMap::new();
        for key in self.registry.keys() {
            let name = format!("{},{}", key.group, key.item);
            if let Some(c) = self.registry.get(&key.group, &key.item) {
                all.insert(name, c.get());
            }
        }
        State {
            frame: self.frame,
            controls: all,
        }
    }
}

/// The engine's controls at one moment.
#[derive(Clone, Debug)]
pub struct State {
    pub frame: u64,
    pub controls: BTreeMap<String, f64>,
}

/// A control that differs between two states.
#[derive(Clone, Debug)]
pub struct Difference {
    pub control: String,
    pub first: Option<f64>,
    pub second: Option<f64>,
}

impl State {
    /// The controls that are not the same number, down to the last bit.
    pub fn differences(&self, other: &State) -> Vec<Difference> {
        let mut names: Vec<&String> = self.controls.keys().chain(other.controls.keys()).collect();
        names.sort();
        names.dedup();
        names
            .into_iter()
            .filter_map(|name| {
                let (first, second) = (self.controls.get(name), other.controls.get(name));
                (first.map(|v| v.to_bits()) != second.map(|v| v.to_bits())).then(|| Difference {
                    control: name.clone(),
                    first: first.copied(),
                    second: second.copied(),
                })
            })
            .collect()
    }
}

/// Serves sound in whatever amounts a sound card asks for, from steps of a
/// fixed size.
pub struct Stepper {
    step: [f32; STEP * OUTPUTS],
    /// Frames of the step already served.
    used: usize,
}

impl Default for Stepper {
    fn default() -> Self {
        Self {
            step: [0.0; STEP * OUTPUTS],
            used: STEP,
        }
    }
}

impl Stepper {
    /// Frames played by the engine but not served yet.
    pub fn waiting(&self) -> usize {
        STEP - self.used
    }

    /// Fills `out`, which has this many channels, calling `next` for each new
    /// step. Channels past the headphones are silent.
    pub fn fill(
        &mut self,
        out: &mut [f32],
        channels: usize,
        mut next: impl FnMut(&mut [f32; STEP * OUTPUTS]),
    ) {
        for frame in out.chunks_mut(channels.max(1)) {
            if self.used == STEP {
                next(&mut self.step);
                self.used = 0;
            }
            let from = &self.step[self.used * OUTPUTS..][..OUTPUTS];
            for (i, v) in frame.iter_mut().enumerate() {
                *v = from.get(i).copied().unwrap_or(0.0);
            }
            self.used += 1;
        }
    }
}
