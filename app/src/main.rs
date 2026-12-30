//! Opens Segue's window and joins it to everything else.

#[cfg(target_os = "macos")]
mod dock;

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
#[cfg(target_os = "macos")]
use std::time::Duration;

use segue::screen::{Request, Screen};
use segue::studio::Studio;

fn main() {
    if let Err(problem) = run() {
        rfd::MessageDialog::new()
            .set_title("Segue can't open")
            .set_description(problem)
            .set_level(rfd::MessageLevel::Error)
            .show();
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let folder = folder().ok_or("There is nowhere to keep your mixes")?;
    let studio = Rc::new(RefCell::new(Studio::open(&folder, true)?));
    let screen = {
        let studio = studio.clone();
        Screen::new(move |request| match request {
            Request::AddFolder => add_folder(&studio),
            other => studio.borrow_mut().request(other),
        })
        .map_err(|e| e.to_string())?
    };

    #[cfg(target_os = "macos")]
    // Before the window is running, there is no place in the Dock to put it.
    slint::Timer::single_shot(Duration::ZERO, dock::show_icon);

    let show = screen.clone();
    let theirs = studio.clone();
    screen.on_frame(move || {
        let mut studio = theirs.borrow_mut();
        let changes = studio.catch_up();
        if changes.browse != 0 {
            show.move_selection(changes.browse);
        }
        for deck in changes.load {
            if let Some(row) = show.selected() {
                studio.load(deck, row);
            }
        }
        if let Some(rows) = changes.rows {
            show.set_rows(rows);
        }
        if let Some(mixes) = changes.mixes {
            show.set_mixes(mixes);
        }
        for (deck, track) in changes.tracks {
            show.set_track(deck, track);
        }
        let (decks, mixer) = studio.views();
        let status = studio.status();
        // The screen may ask for something as it changes.
        drop(studio);
        show.update(&decks, &mixer, &status);
    });
    screen.run().map_err(|e| e.to_string())
}

/// Asks for a folder without holding up the decks.
fn add_folder(studio: &Rc<RefCell<Studio>>) {
    let studio = studio.clone();
    let asked = slint::spawn_local(async move {
        let dialog = rfd::AsyncFileDialog::new().set_title("Choose a folder of music");
        if let Some(folder) = dialog.pick_folder().await {
            studio.borrow_mut().add_folder(folder.path().into());
        }
    });
    debug_assert!(asked.is_ok(), "the window is open");
}

/// Where Segue keeps its library and mixes. `SEGUE_HOME` names another folder,
/// to try things out without touching your own.
fn folder() -> Option<PathBuf> {
    if let Some(folder) = std::env::var_os("SEGUE_HOME") {
        return Some(folder.into());
    }
    let home = PathBuf::from(std::env::var_os("HOME").or(std::env::var_os("USERPROFILE"))?);
    Some(if cfg!(target_os = "macos") {
        home.join("Library/Application Support/Segue")
    } else if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA")
            .map_or(home, PathBuf::from)
            .join("Segue")
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map_or(home.join(".local/share"), PathBuf::from)
            .join("segue")
    })
}
