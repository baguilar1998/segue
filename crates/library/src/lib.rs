//! Finds the music on this computer, analyses it and remembers the results.
//!
//! Music files are only ever read, and stay where they are. Everything Segue
//! learns about them goes in one SQLite database of its own; openDJ's cache is
//! neither read nor written.
//!
//! What belongs to a *file* (where it is, its tags) is kept apart from what
//! belongs to a *sound* (its beats, key, hot cues and corrected sections). A
//! sound is named by its [`segue_player::fingerprint`], so all of these survive
//! the file being moved, renamed, given new tags, or taken out of the library
//! and put back.

mod corrections;
mod database;
mod error;
mod list;
mod parts;
mod scan;
mod sound;

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use rusqlite::{params, Connection};

pub use corrections::SECTION_NAMES;
pub use error::Error;
pub use list::{Column, Entry, Sort};
pub use parts::{measured_sections, Section};
pub use scan::{Progress, Summary};

/// How many hot cues a track has.
pub const HOT_CUES: usize = 8;

/// The music Segue knows about. Share it between threads with an `Arc`:
/// tracks can be listed while another thread scans or analyses.
pub struct Library {
    /// Listing has a connection of its own, so it never waits for a scan.
    read: Mutex<Connection>,
    write: Mutex<Connection>,
    /// Held by a scan, so that there is only one at a time.
    scanning: Mutex<()>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Library {
    /// Opens the library kept in `folder`, making it if there is none.
    pub fn open(folder: &Path) -> Result<Self, Error> {
        std::fs::create_dir_all(folder)
            .map_err(|e| Error::Unreadable(folder.into(), e.to_string()))?;
        let path = folder.join("library.db");
        let write = database::open(&path)?;
        let read = database::open(&path)?;
        read.pragma_update(None, "query_only", true)?;
        Ok(Self {
            read: Mutex::new(read),
            write: Mutex::new(write),
            scanning: Mutex::new(()),
        })
    }

    /// Adds a folder of music, and gives its full path. Nothing in it is
    /// listed until the next [`Library::scan`].
    pub fn add_folder(&self, folder: &Path) -> Result<PathBuf, Error> {
        let full = folder
            .canonicalize()
            .map_err(|e| Error::Unreadable(folder.into(), e.to_string()))?;
        if !full.is_dir() {
            return Err(Error::Unreadable(full, "it isn't a folder".into()));
        }
        let text = scan::text(&full)?;
        lock(&self.write).execute("INSERT OR IGNORE INTO folders VALUES (?1)", [text])?;
        Ok(full)
    }

    /// Takes a folder off the list, along with its tracks. The files aren't
    /// touched, and their beats and hot cues come back if the folder does.
    pub fn remove_folder(&self, folder: &Path) -> Result<(), Error> {
        // A folder on a drive that isn't plugged in has no full path to find.
        let full = folder.canonicalize().unwrap_or_else(|_| folder.into());
        let mut db = lock(&self.write);
        let tx = db.transaction()?;
        for path in [folder, &full] {
            tx.execute("DELETE FROM folders WHERE path = ?1", [scan::text(path)?])?;
        }
        let folders = database::folders(&tx)?;
        let gone: Vec<i64> = scan::known(&tx)?
            .into_iter()
            .filter(|(path, _)| !folders.iter().any(|f| path.starts_with(f)))
            .map(|(_, file)| file.id)
            .collect();
        for id in gone {
            tx.execute("DELETE FROM tracks WHERE id = ?1", [id])?;
        }
        Ok(tx.commit()?)
    }

    /// The folders added, by path.
    pub fn folders(&self) -> Result<Vec<PathBuf>, Error> {
        Ok(database::folders(&lock(&self.read))?)
    }

    /// Sets a track's hot cues, in seconds from its start. They belong to its
    /// sound, so a second copy of the file has them too.
    ///
    /// Quick for a track that has been loaded. Otherwise it has to be loaded
    /// first, to know its sound.
    pub fn set_hot_cues(&self, id: i64, cues: [Option<f64>; HOT_CUES]) -> Result<(), Error> {
        if cues.iter().flatten().any(|s| !s.is_finite() || *s < 0.0) {
            return Err(Error::BadCue);
        }
        let fingerprint = match self.known_sound(id)? {
            Some(f) => f,
            None => self.load(id)?.0,
        };
        let mut db = lock(&self.write);
        let tx = db.transaction()?;
        tx.execute(
            "DELETE FROM hot_cues WHERE fingerprint = ?1",
            [&fingerprint],
        )?;
        for (number, seconds) in cues.iter().enumerate() {
            if let Some(s) = seconds {
                tx.execute(
                    "INSERT INTO hot_cues VALUES (?1, ?2, ?3)",
                    params![fingerprint, number as i64, s],
                )?;
            }
        }
        Ok(tx.commit()?)
    }
}
