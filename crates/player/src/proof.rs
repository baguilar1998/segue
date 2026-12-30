//! Plays a mix live, plays it back from its log, and compares the two.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use segue_mixlog::{write_line, Action, Header, Mix};

use crate::{record, Recorded, Replay, State, Tracks};

pub const SAMPLE_RATE: u32 = 48_000;
/// How often the whole engine is compared, in frames: 5 seconds.
const CHECK_EVERY: usize = 5 * SAMPLE_RATE as usize;

/// What was heard, and the state of every control every 5 seconds.
pub struct Take {
    pub sound: Vec<f32>,
    pub states: Vec<State>,
    /// How long each call took, with the frames it made.
    pub calls: Vec<(Duration, usize)>,
}

/// The buffer sizes a sound card might ask for, in turn.
pub type Buffers<'a> = &'a [usize];

/// Renders `frames` of stereo in the given buffer sizes, stopping at each
/// check to look at the engine. `before` runs ahead of each buffer.
fn run<T>(
    source: &mut T,
    frames: usize,
    buffers: Buffers,
    mut before: impl FnMut(&mut T, usize) -> Result<(), String>,
    render: impl Fn(&mut T, &mut [f32]) -> Result<(), String>,
    state: impl Fn(&T) -> State,
) -> Result<Take, String> {
    let mut sound = vec![0.0; frames * 2];
    let mut states = Vec::new();
    let mut calls = Vec::new();
    let mut at = 0;
    for &size in buffers.iter().cycle() {
        if at == frames {
            break;
        }
        before(source, at)?;
        let n = size.min(frames - at).min(CHECK_EVERY - at % CHECK_EVERY);
        let start = Instant::now();
        render(source, &mut sound[at * 2..(at + n) * 2])?;
        calls.push((start.elapsed(), n));
        at += n;
        if at.is_multiple_of(CHECK_EVERY) {
            states.push(state(source));
        }
    }
    Ok(Take {
        sound,
        states,
        calls,
    })
}

fn finish(header: &Header, mut recorded: Recorded) -> Result<Vec<u8>, String> {
    let mut saved = Vec::new();
    write_line(&mut saved, header).map_err(|e| e.to_string())?;
    recorded.write(&mut saved).map_err(|e| e.to_string())?;
    if let Some((action, why)) = recorded.last_refused() {
        return Err(format!(
            "{} moves were refused, the last being {action:?}: {why}",
            recorded.refused()
        ));
    }
    Ok(saved)
}

/// Plays a script live, sending each move when its time comes. Returns the
/// sound and the saved mix.
pub fn play(
    script: &[(f64, Action)],
    tracks: &Tracks,
    seconds: u64,
    buffers: Buffers,
) -> Result<(Take, Vec<u8>), String> {
    let (header, mut hands, mut live, recorded) = record(SAMPLE_RATE, tracks.clone())?;
    let mut next = script.iter().peekable();
    let take = run(
        &mut live,
        (seconds * u64::from(SAMPLE_RATE)) as usize,
        buffers,
        |_, at| {
            let now = at as f64 / f64::from(SAMPLE_RATE);
            while let Some((_, action)) = next.next_if(|(t, _)| *t <= now) {
                hands
                    .send(action.clone())
                    .map_err(|_| "too many moves at once")?;
            }
            Ok(())
        },
        |live, out| {
            live.render(out);
            Ok(())
        },
        |live| live.player().state(),
    )?;
    let saved = finish(&header, recorded)?;
    Ok((take, saved))
}

/// Plays a script with the moves coming from another thread, so when each one
/// lands is up to chance and is different every time.
pub fn play_from_another_thread(
    script: &[(f64, Action)],
    tracks: &Tracks,
    seconds: u64,
    buffers: Buffers,
) -> Result<(Take, Vec<u8>), String> {
    struct Over<'a>(&'a AtomicU64);
    impl Drop for Over<'_> {
        fn drop(&mut self) {
            self.0.store(u64::MAX, Ordering::Release);
        }
    }
    let (header, mut hands, mut live, recorded) = record(SAMPLE_RATE, tracks.clone())?;
    let clock = AtomicU64::new(0);
    let take = std::thread::scope(|s| {
        s.spawn(|| {
            for (t, action) in script {
                let due = (t * f64::from(SAMPLE_RATE)) as u64;
                while clock.load(Ordering::Acquire) < due {
                    std::thread::yield_now();
                }
                let mut action = action.clone();
                while let Err(back) = hands.send(action) {
                    action = back;
                    std::thread::yield_now();
                }
            }
        });
        // Lets the other thread finish even if this one stops early.
        let _over = Over(&clock);
        run(
            &mut live,
            (seconds * u64::from(SAMPLE_RATE)) as usize,
            buffers,
            |_, at| {
                clock.store(at as u64, Ordering::Release);
                Ok(())
            },
            |live, out| {
                live.render(out);
                Ok(())
            },
            |live| live.player().state(),
        )
    })?;
    let saved = finish(&header, recorded)?;
    Ok((take, saved))
}

/// Plays a saved mix back.
pub fn replay(
    saved: &[u8],
    tracks: &Tracks,
    seconds: u64,
    buffers: Buffers,
) -> Result<Take, String> {
    let mix = Mix::read(saved).map_err(|e| e.to_string())?;
    let mut replay = Replay::new(mix, tracks)?;
    run(
        &mut replay,
        (seconds * u64::from(SAMPLE_RATE)) as usize,
        buffers,
        |_, _| Ok(()),
        |replay, out| replay.render(out).map_err(|e| e.to_string()),
        |replay| replay.player().state(),
    )
}

/// The first sample two takes differ on, as a frame, down to the last bit.
pub fn first_difference(a: &[f32], b: &[f32]) -> Option<usize> {
    if a.len() != b.len() {
        return Some(a.len().min(b.len()) / 2);
    }
    a.iter()
        .zip(b)
        .position(|(x, y)| x.to_bits() != y.to_bits())
        .map(|i| i / 2)
}

/// Says how two takes differ, or `Ok` if they are the same in every bit of
/// sound and every control.
pub fn compare(a: &Take, b: &Take) -> Result<(), String> {
    for (x, y) in a.states.iter().zip(&b.states) {
        let d = x.differences(y);
        if !d.is_empty() {
            return Err(format!(
                "at {} s, {} controls differ, such as {:?}",
                x.frame / u64::from(SAMPLE_RATE),
                d.len(),
                &d[..d.len().min(6)]
            ));
        }
    }
    if let Some(f) = first_difference(&a.sound, &b.sound) {
        return Err(format!(
            "the sound differs from {:.4} s",
            f as f64 / f64::from(SAMPLE_RATE)
        ));
    }
    if a.states.len() != b.states.len() {
        return Err("one take is longer".into());
    }
    Ok(())
}
