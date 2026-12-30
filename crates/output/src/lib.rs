//! Plays sound through the DJ controller's own sound card, or the computer's
//! speakers when there is no controller, and moves between them as they come
//! and go. The DJ can also choose one.

mod choose;

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, TryLockError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{ErrorKind, FromSample, SampleFormat, SizedSample, StreamConfig};

use choose::{best, buffer, pick, Setup};

/// Makes sound: fills a buffer which has this many channels. The first two are
/// the speakers, and the third and fourth the headphones.
///
/// It is locked only while a buffer is filled, so whoever else locks it makes
/// the sound skip.
pub type Source = Arc<Mutex<dyn FnMut(&mut [f32], usize) + Send>>;

/// The most sound asked of a [`Source`] at once. Longer buffers are filled in
/// parts, so that nothing has to grow on the sound card's thread.
const PART: usize = 512;

/// How often to look for sound cards that came or went.
const LOOK: Duration = Duration::from_secs(1);

/// How the sound is doing.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    /// The sound card in use, or `None` while there is no sound.
    pub device: Option<String>,
    /// Whether it has outputs for headphones too.
    pub headphones: bool,
    /// Why there is no sound.
    pub problem: Option<String>,
    /// The longest a buffer has taken to fill, as a share of its length,
    /// since the last look. At 1 it is late and the sound skips.
    pub load: f32,
    /// Buffers that were late since the sound started.
    pub late: u64,
    /// Every sound card there is to choose from.
    pub devices: Vec<String>,
}

#[derive(Default)]
struct Health {
    load: AtomicU32,
    late: AtomicU64,
    lost: AtomicBool,
}

impl Health {
    fn note(&self, took: Duration, length: Duration) {
        let load = took.as_secs_f32() / length.as_secs_f32().max(1e-6);
        // Positive floats sort the same way as their bits.
        self.load.fetch_max(load.to_bits(), Ordering::Relaxed);
        if load >= 1.0 {
            self.late.fetch_add(1, Ordering::Relaxed);
        }
    }
}

/// Keeps the sound playing until it is dropped.
pub struct Output {
    health: Arc<Health>,
    status: Arc<Mutex<Status>>,
    /// Names the sound card to use. The sound stops when this is dropped.
    choose: Option<Sender<String>>,
    thread: Option<JoinHandle<()>>,
}

impl Output {
    /// Starts playing `source` at this sample rate. `prefer` is part of the
    /// name of the sound card to use whenever it is there. `chosen` is the
    /// whole name of one that goes before it.
    pub fn start(sample_rate: u32, prefer: &str, chosen: Option<String>, source: Source) -> Self {
        let health = Arc::new(Health::default());
        let status = Arc::new(Mutex::new(Status::default()));
        let (choose, choices) = mpsc::channel();
        let keeper = Keeper {
            sample_rate,
            prefer: prefer.into(),
            source,
            health: health.clone(),
            status: status.clone(),
        };
        // Streams can't move between threads everywhere, so one thread opens
        // and closes them all.
        let thread = std::thread::Builder::new()
            .name("sound output".into())
            .spawn(move || keeper.run(chosen, &choices))
            .expect("a thread for the sound");
        Self {
            health,
            status,
            choose: Some(choose),
            thread: Some(thread),
        }
    }

    /// Moves the sound to the sound card with this name. While it isn't there,
    /// the sound goes where it would without a choice.
    pub fn choose(&self, name: &str) {
        if let Some(choose) = &self.choose {
            _ = choose.send(name.into());
        }
    }

    pub fn status(&self) -> Status {
        let mut status = self
            .status
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        status.load = f32::from_bits(self.health.load.swap(0, Ordering::Relaxed));
        status.late = self.health.late.load(Ordering::Relaxed);
        status
    }
}

impl Drop for Output {
    fn drop(&mut self) {
        drop(self.choose.take());
        if let Some(thread) = self.thread.take() {
            _ = thread.join();
        }
    }
}

/// The sample rate the preferred sound card, or else the computer's own, is
/// already running at.
pub fn sample_rate(prefer: &str) -> Option<u32> {
    let device = find(all(), None, prefer)?.device;
    Some(device.default_output_config().ok()?.sample_rate())
}

struct Found {
    device: cpal::Device,
    name: String,
}

fn name(device: &cpal::Device) -> Option<String> {
    Some(device.description().ok()?.name().to_string())
}

/// Every sound card that can play.
fn all() -> Vec<Found> {
    let devices = cpal::default_host().output_devices();
    let found = |device| name(&device).map(|name| Found { device, name });
    devices.into_iter().flatten().filter_map(found).collect()
}

fn find(mut all: Vec<Found>, chosen: Option<&str>, prefer: &str) -> Option<Found> {
    let names: Vec<_> = all.iter().map(|f| f.name.as_str()).collect();
    if let Some(i) = pick(&names, chosen, prefer) {
        return Some(all.swap_remove(i));
    }
    let device = cpal::default_host().default_output_device()?;
    let name = name(&device).unwrap_or_else(|| "Default output".into());
    Some(Found { device, name })
}

struct Keeper {
    sample_rate: u32,
    prefer: String,
    source: Source,
    health: Arc<Health>,
    status: Arc<Mutex<Status>>,
}

impl Keeper {
    fn run(&self, mut chosen: Option<String>, choices: &mpsc::Receiver<String>) {
        let mut playing: Option<(cpal::Stream, String)> = None;
        loop {
            if self.health.lost.swap(false, Ordering::Relaxed) {
                playing = None;
            }
            let all = all();
            let mut devices: Vec<_> = all.iter().map(|f| f.name.clone()).collect();
            devices.dedup();
            let found = find(all, chosen.as_deref(), &self.prefer);
            let here = found.as_ref().map(|f| f.name.as_str());
            if playing.is_none() || playing.as_ref().map(|p| p.1.as_str()) != here {
                // The old one must stop first: only one may use the source.
                playing = None;
                let opened = match found {
                    Some(found) => self.open(found),
                    None => Err("There is no sound output".into()),
                };
                let mut status = self.status.lock().unwrap_or_else(|e| e.into_inner());
                *status = match opened {
                    Ok((stream, name, headphones)) => {
                        playing = Some((stream, name.clone()));
                        Status {
                            device: Some(name),
                            headphones,
                            ..Status::default()
                        }
                    }
                    Err(problem) => Status {
                        problem: Some(problem),
                        ..Status::default()
                    },
                };
            }
            self.status
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .devices = devices;
            match choices.recv_timeout(LOOK) {
                Ok(name) => chosen = Some(name),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }

    fn open(&self, found: Found) -> Result<(cpal::Stream, String, bool), String> {
        let Found { device, name } = found;
        let problem = |e: cpal::Error| format!("{name} can't be used: {e}");
        let offered = device
            .supported_output_configs()
            .map_err(problem)?
            .map(|c| Setup {
                channels: c.channels(),
                rates: c.min_sample_rate()..=c.max_sample_rate(),
                format: c.sample_format(),
                buffer: buffer(c.buffer_size()),
            })
            .collect::<Vec<_>>();
        let setup = best(&offered, self.sample_rate)
            .ok_or_else(|| format!("{name} can't play at {} Hz", self.sample_rate))?;
        let config = StreamConfig {
            channels: setup.channels,
            sample_rate: self.sample_rate,
            buffer_size: setup.buffer,
        };
        let stream = match setup.format {
            SampleFormat::F32 => self.stream::<f32>(&device, config),
            SampleFormat::I32 => self.stream::<i32>(&device, config),
            SampleFormat::I16 => self.stream::<i16>(&device, config),
            other => return Err(format!("{name} only plays {other} sound")),
        }
        .and_then(|s| s.play().map(|()| s))
        .map_err(problem)?;
        Ok((stream, name.clone(), setup.channels >= 4))
    }

    fn stream<T: SizedSample + FromSample<f32>>(
        &self,
        device: &cpal::Device,
        config: StreamConfig,
    ) -> Result<cpal::Stream, cpal::Error> {
        let (source, health) = (self.source.clone(), self.health.clone());
        let errors = self.health.clone();
        let (channels, rate) = (usize::from(config.channels), f64::from(config.sample_rate));
        let mut part = vec![0.0f32; PART * channels];
        device.build_output_stream(
            config,
            move |out: &mut [T], _: &cpal::OutputCallbackInfo| {
                let started = Instant::now();
                fill(&source, out, channels, &mut part);
                let frames = out.len() / channels;
                health.note(
                    started.elapsed(),
                    Duration::from_secs_f64(frames as f64 / rate),
                );
            },
            move |e: cpal::Error| match e.kind() {
                ErrorKind::Xrun => _ = errors.late.fetch_add(1, Ordering::Relaxed),
                ErrorKind::DeviceChanged | ErrorKind::RealtimeDenied => {}
                _ => errors.lost.store(true, Ordering::Relaxed),
            },
            None,
        )
    }
}

/// Fills a sound card's buffer from the source, or with silence if someone
/// else has hold of it.
fn fill<T: SizedSample + FromSample<f32>>(
    source: &Source,
    out: &mut [T],
    channels: usize,
    part: &mut [f32],
) {
    let mut source = match source.try_lock() {
        Ok(source) => source,
        Err(TryLockError::Poisoned(e)) => e.into_inner(),
        Err(TryLockError::WouldBlock) => {
            out.fill(T::from_sample(0.0));
            return;
        }
    };
    for out in out.chunks_mut(part.len()) {
        let part = &mut part[..out.len()];
        source(part, channels);
        for (to, from) in out.iter_mut().zip(part.iter()) {
            *to = T::from_sample(*from);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Counts frames, to see that none are lost or played twice.
    fn counter() -> Source {
        let mut n = 0.0;
        Arc::new(Mutex::new(move |out: &mut [f32], channels: usize| {
            for frame in out.chunks_mut(channels) {
                frame.fill(n);
                n += 1.0;
            }
        }))
    }

    #[test]
    fn long_buffers_are_filled_in_parts_without_gaps() {
        let source = counter();
        let mut part = vec![0.0; PART * 4];
        let mut heard = Vec::new();
        for frames in [1, 64, PART, PART + 1, 3 * PART + 7] {
            let mut out = vec![-1.0f32; frames * 4];
            fill(&source, &mut out, 4, &mut part);
            heard.extend(out);
        }
        for (i, frame) in heard.chunks(4).enumerate() {
            assert_eq!(frame, [i as f32; 4]);
        }
    }

    #[test]
    fn a_busy_source_is_silent_rather_than_waited_for() {
        let source = counter();
        let held = source.lock().unwrap();
        let mut out = [1i16; 8];
        fill(&source, &mut out, 2, &mut [0.0; PART * 2]);
        assert_eq!(out, [0; 8]);
        drop(held);
    }

    #[test]
    fn late_buffers_are_counted() {
        let health = Health::default();
        let ms = Duration::from_millis;
        health.note(ms(2), ms(5));
        health.note(ms(1), ms(5));
        assert_eq!(health.late.load(Ordering::Relaxed), 0);
        assert!((f32::from_bits(health.load.load(Ordering::Relaxed)) - 0.4).abs() < 1e-6);
        health.note(ms(6), ms(5));
        assert_eq!(health.late.load(Ordering::Relaxed), 1);
    }
}
