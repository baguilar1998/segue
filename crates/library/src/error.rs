use std::fmt;
use std::path::PathBuf;

/// Why the library couldn't do something.
#[derive(Debug)]
pub enum Error {
    Database(rusqlite::Error),
    /// The database was made by a newer Segue. It has been left alone.
    Newer,
    NoSuchTrack,
    /// The track's file isn't where it was.
    Missing(PathBuf),
    /// A file or folder that can't be used, and why.
    Unreadable(PathBuf, String),
    /// A hot cue that isn't a place in a track.
    BadCue,
    /// A section that doesn't end after it starts.
    BadSection,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Error::Database(e) => write!(f, "the library's database failed: {e}"),
            Error::Newer => f.write_str("the library was made by a newer version of Segue"),
            Error::NoSuchTrack => f.write_str("the track isn't in the library"),
            Error::Missing(p) => write!(f, "{} is missing", p.display()),
            Error::Unreadable(p, why) => write!(f, "can't use {}: {why}", p.display()),
            Error::BadCue => f.write_str("a hot cue must be at a time in the track"),
            Error::BadSection => f.write_str("a section must end after it starts"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Database(e) => Some(e),
            _ => None,
        }
    }
}

impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self {
        Error::Database(e)
    }
}
