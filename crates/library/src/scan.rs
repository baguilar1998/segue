use std::collections::{HashMap, HashSet};
use std::fs::{self, Metadata};
use std::io::{self, Read, Seek, SeekFrom};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::UNIX_EPOCH;

use opendj_engine::decode::Decoder;
use opendj_engine::key::Key;
use opendj_engine::{scan as opendj, Track};
use rusqlite::{params, Connection, OptionalExtension};

use crate::{database, list, lock, Error, Library};

/// How many files are read before they are written down together. The list
/// shows them from then on.
const BATCH: usize = 32;

/// How far a scan is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Progress {
    /// Music files found.
    pub found: usize,
    /// Those dealt with. Stays 0 until they have all been found.
    pub done: usize,
}

/// What a scan did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Summary {
    pub added: usize,
    pub changed: usize,
    /// Files moved or renamed, and recognised.
    pub moved: usize,
    /// Files gone since the last scan.
    pub missing: usize,
    /// The files and folders it couldn't read this time, and why.
    pub failed: Vec<(PathBuf, String)>,
    /// It was stopped early. What it had done is kept.
    pub cancelled: bool,
}

/// A file's size and when it was modified.
type Stamp = (i64, i64);

pub fn stamp(m: &Metadata) -> Stamp {
    let modified = m.modified().ok();
    let since = modified.and_then(|t| t.duration_since(UNIX_EPOCH).ok());
    (m.len() as i64, since.map_or(0, |d| d.as_nanos() as i64))
}

/// A path as the database keeps it.
pub fn text(path: &Path) -> Result<&str, Error> {
    path.to_str()
        .ok_or_else(|| Error::Unreadable(path.into(), "its name isn't valid text".into()))
}

/// Runs `f`, which reads a file that may be damaged in a way that the
/// libraries reading it don't expect.
pub fn guard<T>(f: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or_else(|_| Err("it is damaged".into()))
}

/// openDJ's reason, without the path it starts with.
pub fn reason(path: &Path, error: &str) -> String {
    let prefix = format!("{}: ", path.display());
    error.strip_prefix(&prefix).unwrap_or(error).into()
}

/// A file the last scan knew.
pub struct Known {
    pub id: i64,
    stamp: Stamp,
    /// It was there, and could be read.
    good: bool,
    missing: bool,
}

pub fn known(db: &Connection) -> rusqlite::Result<HashMap<PathBuf, Known>> {
    db.prepare("SELECT path, id, size, modified, sample IS NOT NULL, missing FROM tracks")?
        .query_map([], |r| {
            let missing = r.get(5)?;
            let file = Known {
                id: r.get(1)?,
                stamp: (r.get(2)?, r.get(3)?),
                good: r.get::<_, bool>(4)? && !missing,
                missing,
            };
            Ok((PathBuf::from(r.get::<_, String>(0)?), file))
        })?
        .collect()
}

/// The music files in some folders.
#[derive(Default)]
struct Walk {
    files: Vec<(PathBuf, Stamp)>,
    /// The folders that could be read.
    read: HashSet<PathBuf>,
}

impl Walk {
    /// Looks through `folder` and those inside it. Links aren't followed:
    /// they can lead in circles, or to the same file twice.
    fn folder(
        &mut self,
        folder: PathBuf,
        failed: &mut Vec<(PathBuf, String)>,
        mut go_on: impl FnMut(usize) -> bool,
    ) -> bool {
        let mut waiting = vec![folder];
        while let Some(folder) = waiting.pop() {
            if !go_on(self.files.len()) {
                return false;
            }
            match self.read_folder(&folder, &mut waiting, failed) {
                Ok(()) => {
                    self.read.insert(folder);
                }
                Err(e) => failed.push((folder, e.to_string())),
            }
        }
        true
    }

    fn read_folder(
        &mut self,
        folder: &Path,
        waiting: &mut Vec<PathBuf>,
        failed: &mut Vec<(PathBuf, String)>,
    ) -> io::Result<()> {
        for item in fs::read_dir(folder)? {
            let item = item?;
            // Hidden files, and the "._" ones macOS leaves on other drives.
            if item.file_name().as_encoded_bytes().starts_with(b".") {
                continue;
            }
            let (path, kind) = (item.path(), item.file_type()?);
            if kind.is_dir() {
                waiting.push(path);
            } else if kind.is_file() && opendj::is_audio(&path) {
                match item.metadata() {
                    _ if path.to_str().is_none() => {
                        failed.push((path, "its name isn't valid text".into()));
                    }
                    Ok(m) => self.files.push((path, stamp(&m))),
                    Err(e) => failed.push((path, e.to_string())),
                }
            }
        }
        Ok(())
    }
}

/// What a scan reads from a file.
pub struct File {
    stamp: Stamp,
    sample: Option<[u8; 32]>,
    error: Option<String>,
    tags: Track,
}

impl File {
    pub fn read(path: &Path, stamp: Stamp) -> Self {
        let mut file = File {
            stamp,
            sample: None,
            error: None,
            tags: Track::streamed("", "", "", ""),
        };
        file.tags.title = path
            .file_stem()
            .map_or_else(String::new, |s| s.to_string_lossy().into());
        // Reading it would make the system download it.
        if opendj::is_cloud_only(path) {
            file.error = Some("it is in the cloud and hasn't been downloaded".into());
            return file;
        }
        match sample(path, stamp.0 as u64) {
            Ok(s) => file.sample = Some(s),
            Err(e) => {
                file.error = Some(e.to_string());
                return file;
            }
        }
        match guard(|| Ok(opendj::read_track(0, path))) {
            Ok(tags) => file.tags = tags,
            Err(e) => file.error = Some(e),
        }
        match guard(|| Decoder::open(path)) {
            Ok(d) if file.tags.duration <= 0.0 => {
                file.tags.duration = d.seconds().unwrap_or(0.0);
            }
            Ok(_) => {}
            Err(e) => file.error = Some(reason(path, &e)),
        }
        file
    }

    /// Writes the file down as the track `id`, or as a new one.
    pub fn save(&self, db: &Connection, path: &Path, id: Option<i64>) -> Result<(), Error> {
        let t = &self.tags;
        // A file with contents seen before has the sound it had then.
        let sound: Option<String> = db
            .prepare_cached("SELECT fingerprint FROM samples WHERE sample = ?1")?
            .query_row([self.sample], |r| r.get(0))
            .optional()?;
        db.prepare_cached(
            "INSERT INTO tracks (id, path, size, modified, sample, error, title, artist, album,
                                 genre, tag_bpm, tag_key, duration, search, fingerprint)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)
             ON CONFLICT (id) DO UPDATE SET
                 path = excluded.path, size = excluded.size, modified = excluded.modified,
                 sample = excluded.sample, error = excluded.error, title = excluded.title,
                 artist = excluded.artist, album = excluded.album, genre = excluded.genre,
                 tag_bpm = excluded.tag_bpm, tag_key = excluded.tag_key,
                 duration = excluded.duration, search = excluded.search,
                 missing = 0,
                 fingerprint = coalesce(excluded.fingerprint, fingerprint),
                 changed = CASE WHEN excluded.fingerprint IS NOT NULL THEN 0
                                WHEN sample IS excluded.sample THEN changed
                                ELSE 1 END",
        )?
        .execute(params![
            id,
            text(path)?,
            self.stamp.0,
            self.stamp.1,
            self.sample,
            self.error,
            t.title,
            t.artist,
            t.album,
            t.genre,
            (t.bpm > 0.0).then_some(t.bpm),
            Key::parse(&t.key).map(Key::camelot),
            t.duration,
            list::searchable(&t.title, &t.artist, &t.album),
            sound,
        ])?;
        Ok(())
    }

    /// The missing track that this file at a new path is.
    fn moved_from(&self, db: &Connection, path: &Path) -> Result<Option<i64>, Error> {
        let gone: Vec<(i64, String)> = db
            .prepare_cached(
                "SELECT id, path FROM tracks WHERE sample = ?1 AND missing ORDER BY id",
            )?
            .query_map([self.sample], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?;
        // Of several copies, the one with the same name.
        let same_name = |p: &str| Path::new(p).file_name() == path.file_name();
        let best = gone.iter().find(|(_, p)| same_name(p)).or(gone.first());
        Ok(best.map(|(id, _)| *id))
    }
}

/// A hash of a file's size and of its start, middle and end: enough to
/// recognise it after a move, without reading all of it.
fn sample(path: &Path, size: u64) -> io::Result<[u8; 32]> {
    const PART: u64 = 16 << 10;
    let mut file = fs::File::open(path)?;
    let mut hash = blake3::Hasher::new();
    hash.update(&size.to_le_bytes());
    for at in [0, size / 2, size.saturating_sub(PART)] {
        let mut part = Vec::new();
        file.seek(SeekFrom::Start(at))?;
        file.by_ref().take(PART).read_to_end(&mut part)?;
        hash.update(&part);
    }
    Ok(*hash.finalize().as_bytes())
}

impl Library {
    /// Looks through the folders for new, changed, moved and missing files.
    /// Setting `cancel` stops it soon after, keeping what it has done.
    ///
    /// Only the start of each file and its tags are read. Finding the beats
    /// takes much longer, and is up to [`Library::analyse`].
    pub fn scan(
        &self,
        mut progress: impl FnMut(Progress),
        cancel: &AtomicBool,
    ) -> Result<Summary, Error> {
        let _one_at_a_time = lock(&self.scanning);
        let cancelled = || cancel.load(Ordering::Relaxed);
        let mut sum = Summary::default();

        let folders = self.folders()?;
        let mut walk = Walk::default();
        for f in &folders {
            // A folder inside another one is found from there.
            if folders.iter().any(|o| o != f && f.starts_with(o)) {
                continue;
            }
            let go_on = |found| {
                progress(Progress { found, done: 0 });
                !cancelled()
            };
            if !walk.folder(f.clone(), &mut sum.failed, go_on) {
                sum.cancelled = true;
                return Ok(sum);
            }
        }
        walk.files.sort();

        let mut known = self.mark_missing(&walk, &mut sum)?;
        let found = walk.files.len();
        walk.files
            .retain(|(path, stamp)| !known.get(path).is_some_and(|k| k.good && k.stamp == *stamp));
        let mut done = found - walk.files.len();
        progress(Progress { found, done });

        for batch in walk.files.chunks(BATCH) {
            let mut read = Vec::with_capacity(BATCH);
            for (path, stamp) in batch {
                if cancelled() {
                    sum.cancelled = true;
                    break;
                }
                read.push((path, File::read(path, *stamp)));
                done += 1;
                progress(Progress { found, done });
            }
            self.save(read, &mut known, &mut sum)?;
            if sum.cancelled {
                return Ok(sum);
            }
        }
        // Nobody misses a file when there is another copy.
        lock(&self.write).execute(
            "DELETE FROM tracks WHERE missing
             AND sample IN (SELECT sample FROM tracks WHERE NOT missing)",
            [],
        )?;
        Ok(sum)
    }

    /// Marks the tracks whose files have gone, and gives all of them.
    fn mark_missing(
        &self,
        walk: &Walk,
        sum: &mut Summary,
    ) -> Result<HashMap<PathBuf, Known>, Error> {
        let mut db = lock(&self.write);
        let tx = db.transaction()?;
        let known = known(&tx)?;
        let seen: HashSet<&Path> = walk.files.iter().map(|(p, _)| p.as_path()).collect();
        for (path, file) in &known {
            // A folder that couldn't be read says nothing about its files.
            let gone = || {
                path.parent().is_some_and(|p| walk.read.contains(p))
                    || matches!(path.symlink_metadata(), Err(e) if e.kind() == io::ErrorKind::NotFound)
            };
            if !file.missing && !seen.contains(path.as_path()) && gone() {
                tx.execute("UPDATE tracks SET missing = 1 WHERE id = ?1", [file.id])?;
                sum.missing += 1;
            }
        }
        tx.commit()?;
        Ok(known)
    }

    fn save(
        &self,
        read: Vec<(&PathBuf, File)>,
        known: &mut HashMap<PathBuf, Known>,
        sum: &mut Summary,
    ) -> Result<(), Error> {
        let mut db = lock(&self.write);
        let tx = db.transaction()?;
        let folders = database::folders(&tx)?;
        for (path, file) in read {
            // Its folder may have been removed since the scan began.
            if !folders.iter().any(|f| path.starts_with(f)) {
                continue;
            }
            let old = known.get(path).map(|k| k.id);
            let moved = match old {
                None => file.moved_from(&tx, path)?,
                Some(_) => None,
            };
            file.save(&tx, path, old.or(moved))?;
            if moved.is_some() {
                sum.moved += 1;
                sum.missing = sum.missing.saturating_sub(1);
            } else if old.is_some() {
                sum.changed += 1;
            } else {
                sum.added += 1;
            }
            if let Some(e) = file.error {
                sum.failed.push((path.clone(), e));
            }
        }
        Ok(tx.commit()?)
    }
}
