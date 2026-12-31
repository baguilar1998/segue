use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{Connection, TransactionBehavior};

use crate::Error;

/// What each version of the database added. Never change one that has been
/// released: add another.
const MIGRATIONS: &[&str] = &[
    "
    CREATE TABLE folders (path TEXT PRIMARY KEY) WITHOUT ROWID;

    -- One row per file.
    CREATE TABLE tracks (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        path TEXT NOT NULL UNIQUE,
        size INTEGER NOT NULL,
        modified INTEGER NOT NULL,      -- nanoseconds since 1970
        sample BLOB,                    -- hash of parts of the file; null if it couldn't be read
        missing INTEGER NOT NULL DEFAULT 0,
        error TEXT,                     -- why it can't be played
        title TEXT NOT NULL,
        artist TEXT NOT NULL,
        album TEXT NOT NULL,
        genre TEXT NOT NULL,
        tag_bpm REAL,
        tag_key TEXT,                   -- Camelot
        duration REAL NOT NULL,         -- seconds
        search TEXT NOT NULL,           -- title, artist and album without case or accents
        fingerprint TEXT,               -- its sound, when last loaded
        changed INTEGER NOT NULL DEFAULT 0 -- the file has changed since then
    );
    CREATE INDEX tracks_sample ON tracks (sample);
    CREATE INDEX tracks_fingerprint ON tracks (fingerprint);

    -- The sound in files seen before, wherever they are now.
    CREATE TABLE samples (
        sample BLOB PRIMARY KEY,
        fingerprint TEXT NOT NULL
    ) WITHOUT ROWID;

    -- One row per sound.
    CREATE TABLE analyses (
        fingerprint TEXT PRIMARY KEY,
        version INTEGER NOT NULL,
        bpm REAL NOT NULL,              -- 0 if it has no steady beat
        first_beat REAL NOT NULL,
        grid TEXT NOT NULL,             -- seconds:bpm, by spaces
        key TEXT,                       -- Camelot
        phrases TEXT NOT NULL           -- seconds:name, by spaces
    ) WITHOUT ROWID;

    CREATE TABLE hot_cues (
        fingerprint TEXT NOT NULL,
        number INTEGER NOT NULL,        -- from 0
        seconds REAL NOT NULL,
        PRIMARY KEY (fingerprint, number)
    ) WITHOUT ROWID;
",
    "
    -- What the DJ says a stretch of a sound is. No two of a sound overlap.
    CREATE TABLE corrections (
        fingerprint TEXT NOT NULL,
        from_second REAL NOT NULL,
        to_second REAL NOT NULL,
        name TEXT NOT NULL,
        drums INTEGER NOT NULL,         -- whether they play
        bass INTEGER NOT NULL,
        melody INTEGER NOT NULL,
        PRIMARY KEY (fingerprint, from_second)
    ) WITHOUT ROWID;
",
];

/// Opens the database at `path`, bringing it up to date.
pub fn open(path: &Path) -> Result<Connection, Error> {
    let mut db = Connection::open(path)?;
    db.busy_timeout(Duration::from_secs(10))?;
    // Before anything is written: a newer database must be left as it is.
    if version(&db)? > MIGRATIONS.len() {
        return Err(Error::Newer);
    }
    db.pragma_update(None, "journal_mode", "wal")?;
    db.pragma_update(None, "synchronous", "normal")?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    for (i, step) in MIGRATIONS.iter().enumerate().skip(version(&tx)?) {
        tx.execute_batch(step)?;
        tx.pragma_update(None, "user_version", i as i64 + 1)?;
    }
    tx.commit()?;
    Ok(db)
}

fn version(db: &Connection) -> Result<usize, Error> {
    let v: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    // A negative version isn't one of ours either.
    Ok(usize::try_from(v).unwrap_or(usize::MAX))
}

pub fn folders(db: &Connection) -> rusqlite::Result<Vec<PathBuf>> {
    db.prepare("SELECT path FROM folders ORDER BY path")?
        .query_map([], |r| Ok(PathBuf::from(r.get::<_, String>(0)?)))?
        .collect()
}
