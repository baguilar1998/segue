use std::collections::BTreeMap;
use std::sync::Arc;

use opendj_control::ControlRegistry;
use opendj_engine::engine::{Command, Engine, EngineInput};
use segue_mixlog::{Control, Value};

use crate::controls::{Controls, DECKS};
use crate::{Refusal, Tracks, STEP};

/// Sample rates a mix can be played at, in Hz.
const SAMPLE_RATES: std::ops::RangeInclusive<u32> = 8_000..=192_000;

/// openDJ's engine, set up Segue's way and moved one step at a time.
pub struct Player {
    registry: Arc<ControlRegistry>,
    engine: Engine,
    input: EngineInput,
    controls: Controls,
    tracks: Tracks,
    frame: u64,
}

impl Player {
    /// Starts an engine with these tracks to load.
    pub fn new(sample_rate: u32, tracks: Tracks) -> Result<Box<Self>, String> {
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
                tracks,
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

    /// Does what the DJ did. It is heard from the next step.
    pub fn apply(
        &mut self,
        deck: Option<u8>,
        control: Control,
        value: &Value,
    ) -> Result<(), Refusal> {
        let deck = match deck {
            None => None,
            Some(d) if (1..=DECKS as u8).contains(&d) => Some(usize::from(d) - 1),
            Some(_) => return Err(Refusal::NoSuchDeck),
        };
        match (control, value) {
            (Control::Load, Value::Text(id)) => {
                let deck = deck.ok_or(Refusal::NeedsDeck)?;
                let track = self.tracks.get(id).ok_or(Refusal::UnknownTrack)?.clone();
                let length = track.duration;
                // Tracks the engine has finished with. The library still
                // holds them, so nothing is freed here.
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

    /// Plays one step of stereo sound.
    pub fn step(&mut self, out: &mut [f32; STEP * 2]) {
        self.engine.process(out, 2);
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
    step: [f32; STEP * 2],
    used: usize,
}

impl Default for Stepper {
    fn default() -> Self {
        Self {
            step: [0.0; STEP * 2],
            used: STEP * 2,
        }
    }
}

impl Stepper {
    /// Fills `out` with stereo sound, calling `next` for each new step.
    pub fn fill(&mut self, out: &mut [f32], mut next: impl FnMut(&mut [f32; STEP * 2])) {
        let mut done = 0;
        while done < out.len() {
            if self.used == self.step.len() {
                next(&mut self.step);
                self.used = 0;
            }
            let n = (out.len() - done).min(self.step.len() - self.used);
            out[done..done + n].copy_from_slice(&self.step[self.used..self.used + n]);
            self.used += n;
            done += n;
        }
    }
}
