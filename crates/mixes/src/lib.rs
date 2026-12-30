//! Keeps saved mixes in a folder on this computer.
//!
//! A mix only replays exactly if every move since the engine started is known,
//! so Segue logs each session from the moment it opens. Recording a mix marks
//! where it starts and ends in that log. That is why a recording can begin
//! while the decks are already playing.
//!
//! ```text
//! sessions/1767100000000.jsonl   every move since Segue opened
//! mixes/1767100300000.json       a title, the session, a start and an end
//! ```

use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use segue_mixlog::{write_line, Control, Header, Mix};
use serde::{Deserialize, Serialize};

/// A mix as the list shows it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Saved {
    /// When it was recorded, in milliseconds since 1970. Also its name on disk.
    pub id: u64,
    pub title: String,
    session: u64,
    pub sample_rate: u32,
    /// The first and last frame, counted from the start of the session.
    pub start: u64,
    /// `None` while it is being recorded.
    pub end: Option<u64>,
    /// The tracks on the decks during the mix, in the order they came.
    #[serde(default)]
    pub tracks: Vec<String>,
}

impl Saved {
    pub fn seconds(&self) -> Option<f64> {
        let frames = self.end?.saturating_sub(self.start);
        Some(frames as f64 / f64::from(self.sample_rate))
    }
}

/// The folder mixes are kept in.
#[derive(Clone, Debug)]
pub struct Shelf {
    mixes: PathBuf,
    sessions: PathBuf,
    /// Locked for as long as any copy of this is around.
    _only: Arc<File>,
}

impl Shelf {
    /// Opens the folder, making it if there is none, and puts right what a
    /// crash left. Only one Segue can have it open at a time.
    pub fn open(folder: &Path) -> io::Result<Self> {
        let (mixes, sessions) = (folder.join("mixes"), folder.join("sessions"));
        fs::create_dir_all(&mixes)?;
        fs::create_dir_all(&sessions)?;
        let only = File::create(folder.join("open.lock"))?;
        match only.try_lock() {
            Err(TryLockError::WouldBlock) => {
                return Err(io::Error::other("Segue is already open"));
            }
            Err(TryLockError::Error(e)) => return Err(e),
            Ok(()) => {}
        }
        let shelf = Self {
            mixes,
            sessions,
            _only: Arc::new(only),
        };
        shelf.recover()?;
        Ok(shelf)
    }

    /// Ends mixes that were still being recorded when Segue stopped, and
    /// deletes logs that no mix needs. Mixes that can't be read are left as
    /// they are.
    fn recover(&self) -> io::Result<()> {
        let (mixes, _) = self.mixes()?;
        for mut saved in mixes.into_iter().filter(|m| m.end.is_none()) {
            let Ok(mix) = self.load(&saved) else { continue };
            let last = mix.moves.last().map_or(0, |m| m.f).max(saved.start);
            // How long it went on after the last move isn't known.
            saved.end = Some(last + u64::from(saved.sample_rate));
            saved.tracks = tracks(&mix, saved.start);
            self.save(&saved)?;
        }
        for entry in fs::read_dir(&self.sessions)? {
            let path = entry?.path();
            let id = path.file_stem().and_then(|s| s.to_str()?.parse().ok());
            if let (Some(id), Some("jsonl")) = (id, path.extension().and_then(|e| e.to_str())) {
                self.tidy(id)?;
            }
        }
        Ok(())
    }

    /// Starts logging a session.
    pub fn begin(&self, header: &Header) -> io::Result<Session> {
        let mut id = now();
        let mut file = loop {
            match new_file(&self.session_path(id)) {
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => id += 1,
                other => break other?,
            }
        };
        write_line(&mut file, header)?;
        Ok(Session {
            shelf: self.clone(),
            id,
            sample_rate: header.sample_rate,
            file,
            recording: None,
        })
    }

    /// Every saved mix, newest first. Files that can't be read are left out
    /// and described in the second list.
    pub fn mixes(&self) -> io::Result<(Vec<Saved>, Vec<String>)> {
        let (mut mixes, mut problems) = (Vec::new(), Vec::new());
        for entry in fs::read_dir(&self.mixes)? {
            let path = entry?.path();
            if path.extension().is_none_or(|e| e != "json") {
                continue;
            }
            match read_saved(&path) {
                Ok(saved) => mixes.push(saved),
                Err(e) => problems.push(format!("{}: {e}", path.display())),
            }
        }
        mixes.sort_by_key(|m| std::cmp::Reverse(m.id));
        Ok((mixes, problems))
    }

    /// Reads a mix's moves, from the start of its session up to its end. Skip
    /// to [`Saved::start`] to hear the mix itself.
    pub fn load(&self, saved: &Saved) -> io::Result<Mix> {
        let file = File::open(self.session_path(saved.session))?;
        let mut mix = Mix::read(BufReader::new(file))?;
        let end = saved.end.unwrap_or(u64::MAX);
        mix.moves.retain(|m| m.f < end);
        Ok(mix)
    }

    /// Saves a mix that wasn't recorded in a session here, such as two joined
    /// ones. `mix` holds every move since its engine started, and `start` and
    /// `end` are the frames the mix itself lies between.
    pub fn keep(&self, mix: &Mix, title: &str, start: u64, end: u64) -> io::Result<Saved> {
        let mut session = self.begin(&mix.header)?;
        let mut out = io::BufWriter::new(&mut session);
        for m in &mix.moves {
            write_line(&mut out, m)?;
        }
        out.flush()?;
        drop(out);
        session.start(start, title)?;
        session.stop(end)
    }

    pub fn rename(&self, saved: &mut Saved, title: &str) -> io::Result<()> {
        let old = std::mem::replace(&mut saved.title, title.into());
        self.save(saved).inspect_err(|_| saved.title = old)
    }

    /// Deletes a mix, and its session's log if no other mix needs it.
    pub fn delete(&self, saved: &Saved) -> io::Result<()> {
        fs::remove_file(self.mix_path(saved.id))?;
        self.tidy(saved.session)
    }

    /// Deletes a session's log if no mix needs it. If any mix can't be read,
    /// it might be the one that does, so the log stays.
    fn tidy(&self, session: u64) -> io::Result<()> {
        let (mixes, problems) = self.mixes()?;
        if problems.is_empty() && mixes.iter().all(|m| m.session != session) {
            fs::remove_file(self.session_path(session))?;
        }
        Ok(())
    }

    /// Writes beside the old file and then swaps, so that a crash can't leave
    /// half a file.
    fn save(&self, saved: &Saved) -> io::Result<()> {
        let path = self.mix_path(saved.id);
        let beside = path.with_extension("part");
        let mut file = File::create(&beside)?;
        serde_json::to_writer_pretty(&mut file, saved)?;
        file.sync_all()?;
        fs::rename(beside, path)
    }

    fn mix_path(&self, id: u64) -> PathBuf {
        self.mixes.join(format!("{id}.json"))
    }

    fn session_path(&self, id: u64) -> PathBuf {
        self.sessions.join(format!("{id}.jsonl"))
    }
}

/// The log of everything since Segue opened. Write the moves to it.
pub struct Session {
    shelf: Shelf,
    id: u64,
    sample_rate: u32,
    file: File,
    recording: Option<Saved>,
}

impl Session {
    /// Starts a mix at this frame. It is on disk at once, so that a crash
    /// loses nothing already played.
    pub fn start(&mut self, frame: u64, title: &str) -> io::Result<()> {
        if self.recording.is_some() {
            return Err(io::Error::other("a mix is already being recorded"));
        }
        let mut id = now();
        while self.shelf.mix_path(id).exists() {
            id += 1;
        }
        let saved = Saved {
            id,
            title: title.into(),
            session: self.id,
            sample_rate: self.sample_rate,
            start: frame,
            end: None,
            tracks: Vec::new(),
        };
        self.shelf.save(&saved)?;
        self.recording = Some(saved);
        Ok(())
    }

    pub fn recording(&self) -> Option<&Saved> {
        self.recording.as_ref()
    }

    /// Ends the mix at this frame, once every move before it is written. If it
    /// can't be saved, the recording goes on and this can be tried again.
    pub fn stop(&mut self, frame: u64) -> io::Result<Saved> {
        let mut saved = self
            .recording
            .clone()
            .ok_or_else(|| io::Error::other("no mix is being recorded"))?;
        self.file.sync_all()?;
        saved.end = Some(frame);
        // Reading it back also proves that the log is whole.
        saved.tracks = tracks(&self.shelf.load(&saved)?, saved.start);
        self.shelf.save(&saved)?;
        self.recording = None;
        Ok(saved)
    }

    /// Ends the session, and deletes its log if no mix was recorded.
    pub fn close(self) -> io::Result<()> {
        self.tidy()
    }

    /// The same, for a session that can't be given away. Nothing written to it
    /// afterwards is kept.
    pub fn tidy(&self) -> io::Result<()> {
        self.shelf.tidy(self.id)
    }
}

impl Write for Session {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.file.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

/// The tracks on the decks from `start` on, including those loaded before.
fn tracks(mix: &Mix, start: u64) -> Vec<String> {
    let mut before: Vec<(Option<u8>, String)> = Vec::new();
    let mut during = Vec::new();
    for m in mix.moves.iter().filter(|m| m.c == Control::Load) {
        let Some(track) = &m.track else { continue };
        let name = match track.artist.as_str() {
            "" => track.title.clone(),
            artist => format!("{artist} - {}", track.title),
        };
        if m.f < start {
            before.retain(|(deck, _)| *deck != m.deck);
            before.push((m.deck, name));
        } else {
            during.push(name);
        }
    }
    let mut names: Vec<String> = Vec::new();
    for name in before.into_iter().map(|(_, name)| name).chain(during) {
        if !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

fn read_saved(path: &Path) -> io::Result<Saved> {
    Ok(serde_json::from_slice(&fs::read(path)?)?)
}

fn new_file(path: &Path) -> io::Result<File> {
    OpenOptions::new().append(true).create_new(true).open(path)
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}
