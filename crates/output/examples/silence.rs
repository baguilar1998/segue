//! Opens the sound card and plays silence for a few seconds, to check that it
//! asks for sound on time: `cargo run --release -p segue-output --example silence`

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

fn main() {
    let prefer = "DDJ-FLX4";
    let rate = segue_output::sample_rate(prefer).unwrap_or(48_000);
    let asked = Arc::new(AtomicUsize::new(0));
    let count = asked.clone();
    let source = Arc::new(Mutex::new(move |out: &mut [f32], channels: usize| {
        out.fill(0.0);
        count.fetch_add(out.len() / channels, Ordering::Relaxed);
    }));
    let output = segue_output::Output::start(rate, prefer, source);
    for _ in 0..3 {
        std::thread::sleep(Duration::from_secs(1));
        let frames = asked.swap(0, Ordering::Relaxed);
        println!("{frames} of {rate} frames, {:?}", output.status());
    }
}
