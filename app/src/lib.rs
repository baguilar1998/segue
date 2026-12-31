//! Segue's screen. `main.rs` joins it to the player, the library, the
//! controller and the sound output.

pub mod clock;
pub mod export;
pub mod pointer;
pub mod screen;
mod settings;
pub mod steady;
pub mod studio;
mod suggest;
pub mod takes;
pub mod wave;

use std::cell::RefCell;

use screen::Screen;
use studio::Studio;

/// Brings the screen up to date. Call it for every frame.
pub fn frame(studio: &RefCell<Studio>, screen: &Screen) {
    let mut now = studio.borrow_mut();
    let changes = now.catch_up();
    if changes.browse != 0 {
        screen.move_selection(changes.browse);
    }
    for deck in changes.load {
        if let Some(row) = screen.selected() {
            now.load(deck, row);
        }
    }
    if let Some(rows) = changes.rows {
        screen.set_rows(rows);
    }
    if let Some(mixes) = changes.mixes {
        screen.set_mixes(mixes);
    }
    for (deck, track) in changes.tracks {
        screen.set_track(deck, track);
    }
    for (deck, sections) in changes.sections {
        screen.set_sections(deck, sections);
    }
    let (decks, mixer) = now.views();
    let status = now.status();
    // The screen may ask for something as it changes.
    drop(now);
    for (mix, blends) in changes.notes {
        screen.set_notes(mix, blends);
    }
    if let Some(found) = changes.takes {
        screen.set_takes(found);
    }
    screen.update(&decks, &mixer, &status);
}
