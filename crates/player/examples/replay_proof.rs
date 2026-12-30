//! Plays a minute of mixing, replays it from its log, and says whether the two
//! are identical. Leaves the log and both recordings to look at and listen to.
//!
//! ```text
//! cargo run --release --example replay_proof
//! ```

use std::{fs, io::BufWriter, path::Path};

use segue_mixlog::Mix;
use segue_player::{demo, proof, wav};

fn main() -> Result<(), String> {
    let text = |e: std::io::Error| e.to_string();
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/replay-proof");
    fs::create_dir_all(&folder).map_err(text)?;
    let (tracks, ids) = demo::tracks()?;
    let script = demo::performance(&ids);

    // A sound card asking for 512 frames, then one asking for uneven amounts.
    let (live, saved) = proof::play_from_another_thread(&script, &tracks, demo::SECONDS, &[512])?;
    let again = proof::replay(&saved, &tracks, demo::SECONDS, &[441, 1024, 64, 333])?;

    fs::write(folder.join("mix.jsonl"), &saved).map_err(text)?;
    for (name, take) in [("live.wav", &live), ("replay.wav", &again)] {
        let mut out = BufWriter::new(fs::File::create(folder.join(name)).map_err(text)?);
        wav::write(&mut out, proof::SAMPLE_RATE, &take.sound).map_err(text)?;
    }

    let moves = Mix::read(saved.as_slice()).map_err(text)?.moves.len();
    let folder = folder.canonicalize().map_err(text)?;
    println!("Mix:       {} s, {moves} moves", demo::SECONDS);
    println!("Saved as:  {} KB, with no audio in it", saved.len() / 1024);
    println!(
        "Compared:  {} samples, and {} controls at {} points",
        live.sound.len(),
        live.states.first().map_or(0, |s| s.controls.len()),
        live.states.len()
    );
    // How much of the time it had each call used. Over 100% would be heard as
    // a gap. Only means something when the computer isn't busy.
    let mut load: Vec<f64> = live
        .calls
        .iter()
        .map(|(took, frames)| {
            took.as_secs_f64() / (*frames as f64 / f64::from(proof::SAMPLE_RATE)) * 100.0
        })
        .collect();
    load.sort_by(f64::total_cmp);
    println!(
        "Workload:  usually {:.0}% of the time available, {:.0}% at most, {} of {} calls too slow",
        load[load.len() / 2],
        load[load.len() - 1],
        load.iter().filter(|l| **l > 100.0).count(),
        load.len()
    );
    println!("Files in:  {}", folder.display());
    proof::compare(&live, &again)?;
    println!("Result:    identical");
    Ok(())
}
