use std::fs;
use std::io;
use std::path::PathBuf;
use std::sync::Arc;

use opendj_engine::analysis::{self, TempoHint, WaveformMaker};
use opendj_engine::track::{Hotcue, Marker, MarkerKind, WAVEFORM_RATE};
use opendj_engine::{decode, keynet, phrases, Audio, BeatGrid, GridMode, Source, Track, Waveform};
use rusqlite::{params, OptionalExtension};
use segue_player::fingerprint;

use crate::scan::{guard, reason, stamp, File};
use crate::{lock, Entry, Error, Library};

/// Which analysis this is. Add one when an engine update or a change here
/// finds other beats, keys or phrases, and tracks are analysed again.
pub const ANALYSIS: i64 = 1;

/// How far the tempo found may be from the one in the tags, as a share.
const TEMPO_SLACK: f64 = 0.02;

/// A track's row, as much as loading it needs.
struct Row {
    path: PathBuf,
    stamp: (i64, i64),
    sample: Option<Vec<u8>>,
    missing: bool,
    error: Option<String>,
    fingerprint: Option<String>,
    changed: bool,
    tag_key: Option<String>,
    duration: f64,
    /// The track without its sound. Its tempo is the one in the tags.
    track: Track,
}

/// What analysis finds in a sound. The waveform isn't kept: it takes some
/// 200 kB or more a track, and drawing it again from the decoded sound takes
/// no longer than checking the fingerprint, which happens at the same time.
#[derive(Default)]
struct Analysis {
    bpm: f64,
    first_beat: f64,
    grid: BeatGrid,
    key: Option<String>,
    phrases: Vec<(f64, String)>,
}

impl Analysis {
    fn of(track: &Track, audio: &Audio) -> Self {
        let hint = |bpm| TempoHint {
            bpm,
            genre: track.genre.clone(),
            mode: GridMode::Auto,
        };
        // Tags often round the tempo, which puts the last beats well off. So
        // they only settle which of the likely tempos is meant.
        let mut a = analysis::analyse(audio, hint(None));
        // It finds beats in silence too, which has no loudness.
        if a.loudness.is_none() {
            return Self::default();
        }
        if track.bpm > 0.0 && (a.bpm / track.bpm - 1.0).abs() > TEMPO_SLACK {
            a = analysis::analyse(audio, hint(Some(track.bpm)));
        }
        let mut t = track.clone();
        t.duration = audio.duration();
        // A damaged sound can hold numbers that aren't numbers.
        let finite = |v: f64| if v.is_finite() { v } else { 0.0 };
        t.bpm = finite(a.bpm);
        t.first_beat = finite(a.first_beat);
        t.set_grid(a.grid);
        // The network is the better of openDJ's two key detectors.
        let key = keynet::overall(&a.waveform.keys).or(a.key);
        t.waveform = Arc::new(a.waveform);
        let phrases = phrases::detect(&t);
        Self {
            bpm: t.bpm,
            first_beat: t.first_beat,
            grid: t.grid,
            key: key.map(|k| k.camelot()),
            phrases: phrases
                .iter()
                .map(|p| (p.start, p.kind.name().into()))
                .collect(),
        }
    }

    /// Gives the track its beats, key and phrases.
    fn give(self, track: &mut Track, tag_key: Option<String>) {
        track.bpm = self.bpm;
        track.first_beat = self.first_beat;
        track.grid = self.grid;
        track.key = tag_key.or(self.key).unwrap_or_default();
        let ends = self.phrases.iter().skip(1).map(|p| p.0);
        let ends: Vec<f64> = ends.chain([track.duration]).collect();
        let marker = |((seconds, name), end)| Marker {
            kind: MarkerKind::Phrase,
            seconds,
            end: Some(end),
            name,
            color: None,
            detected: true,
        };
        track.info.markers = self.phrases.into_iter().zip(ends).map(marker).collect();
    }
}

/// The waveform the analysis would give, without the rest of it.
fn waveform(audio: &Audio) -> Waveform {
    let mut maker = WaveformMaker::new(audio.sample_rate, WAVEFORM_RATE);
    for frame in audio.decoded_chunks().flatten() {
        maker.push(*frame);
    }
    maker.finish()
}

impl Library {
    /// Finds a track's beats, key and phrases and keeps them. Does nothing if
    /// they are known already. Takes a second or so, so call it from a thread.
    pub fn analyse(&self, id: i64) -> Result<Entry, Error> {
        let row = self.row(id)?;
        let same = fs::metadata(&row.path).is_ok_and(|m| stamp(&m) == row.stamp);
        let entry = self.entry(id)?;
        if same && entry.analysed && !entry.missing && entry.error.is_none() {
            return Ok(entry);
        }
        self.load(id)?;
        self.entry(id)
    }

    /// Decodes a track to play it, and gives its fingerprint, which names it in
    /// a mix. It has its beats, key, waveform, phrases and hot cues; they are
    /// worked out now if they aren't known, or if the sound has changed.
    pub fn load(&self, id: i64) -> Result<(String, Track), Error> {
        let row = self.up_to_date(id)?;
        let known = match &row.fingerprint {
            Some(f) => self.analysis(f)?.is_some(),
            None => false,
        };
        let decoded = guard(|| {
            let audio = decode::decode(&row.path)?;
            // Each of these reads all of the sound, so do them side by side.
            let (print, wave, found) = std::thread::scope(|s| {
                let print = s.spawn(|| fingerprint(&audio));
                let wave = s.spawn(|| waveform(&audio));
                let found = (!known).then(|| Analysis::of(&row.track, &audio));
                (print.join(), wave.join(), found)
            });
            match (print, wave) {
                (Ok(print), Ok(wave)) => Ok((audio, print, wave, found)),
                _ => Err("it is damaged".into()),
            }
        });
        let (audio, print, wave, found) = match decoded {
            Ok(d) => d,
            Err(e) => return Err(self.unplayable(id, &row, &e)),
        };
        let analysis = match (self.analysis(&print)?, found) {
            (Some(kept), _) => kept,
            (None, found) => {
                // Without one, the file isn't the sound it was taken for.
                let new = match found {
                    Some(a) => a,
                    None => guard(|| Ok(Analysis::of(&row.track, &audio)))
                        .map_err(|e| self.unplayable(id, &row, &e))?,
                };
                self.keep(&print, &new)?;
                new
            }
        };
        self.heard(id, &row, &print, audio.duration())?;

        let mut track = row.track;
        track.duration = audio.duration();
        track.waveform = Arc::new(wave);
        track.audio = Some(Arc::new(audio));
        analysis.give(&mut track, row.tag_key);
        track.info.hotcues = self.hot_cues(&print)?;
        Ok((print, track))
    }

    /// Notes why a track can't be played.
    fn unplayable(&self, id: i64, row: &Row, error: &str) -> Error {
        let why = reason(&row.path, error);
        let noted = lock(&self.write).execute(
            "UPDATE tracks SET error = ?2 WHERE id = ?1",
            params![id, why],
        );
        match noted {
            Ok(_) => Error::Unreadable(row.path.clone(), why),
            Err(e) => e.into(),
        }
    }

    /// The track's sound, if its file hasn't changed since it was loaded.
    pub(crate) fn known_sound(&self, id: i64) -> Result<Option<String>, Error> {
        let row = self.row(id)?;
        Ok(row.fingerprint.filter(|_| !row.changed))
    }

    fn row(&self, id: i64) -> Result<Row, Error> {
        lock(&self.read)
            .prepare_cached(
                "SELECT path, size, modified, sample, missing, error, fingerprint, changed,
                        tag_key, title, artist, album, genre, tag_bpm, duration
                 FROM tracks WHERE id = ?1",
            )?
            .query_row([id], |r| {
                let path = PathBuf::from(r.get::<_, String>(0)?);
                let mut track = Track::streamed("", "", "", "");
                track.id = id as usize;
                track.title = r.get(9)?;
                track.artist = r.get(10)?;
                track.album = r.get(11)?;
                track.genre = r.get(12)?;
                track.bpm = r.get::<_, Option<f64>>(13)?.unwrap_or(0.0);
                track.source = Source::File(path.clone());
                Ok(Row {
                    path,
                    stamp: (r.get(1)?, r.get(2)?),
                    sample: r.get(3)?,
                    missing: r.get(4)?,
                    error: r.get(5)?,
                    fingerprint: r.get(6)?,
                    changed: r.get(7)?,
                    tag_key: r.get(8)?,
                    duration: r.get(14)?,
                    track,
                })
            })
            .optional()?
            .ok_or(Error::NoSuchTrack)
    }

    /// The track's row, after reading its tags again if the file isn't as the
    /// last scan left it.
    fn up_to_date(&self, id: i64) -> Result<Row, Error> {
        let row = self.row(id)?;
        let now = match fs::metadata(&row.path) {
            Ok(m) => stamp(&m),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                lock(&self.write).execute("UPDATE tracks SET missing = 1 WHERE id = ?1", [id])?;
                return Err(Error::Missing(row.path));
            }
            Err(e) => return Err(Error::Unreadable(row.path, e.to_string())),
        };
        if now == row.stamp && !row.missing && row.sample.is_some() {
            return Ok(row);
        }
        let file = File::read(&row.path, now);
        {
            let db = lock(&self.write);
            // Its folder may have been removed meanwhile.
            db.query_row("SELECT 1 FROM tracks WHERE id = ?1", [id], |_| Ok(()))
                .optional()?
                .ok_or(Error::NoSuchTrack)?;
            file.save(&db, &row.path, Some(id))?;
        }
        let row = self.row(id)?;
        match (&row.sample, &row.error) {
            (None, Some(e)) => Err(Error::Unreadable(row.path, e.clone())),
            _ => Ok(row),
        }
    }

    /// Notes which sound a file has, now that it has been heard.
    fn heard(&self, id: i64, row: &Row, print: &str, duration: f64) -> Result<(), Error> {
        let known = row.fingerprint.as_deref() == Some(print) && !row.changed;
        if known && row.error.is_none() && row.duration == duration {
            return Ok(());
        }
        let mut db = lock(&self.write);
        let tx = db.transaction()?;
        tx.execute(
            "UPDATE tracks SET fingerprint = ?2, duration = ?3, changed = 0, error = NULL
             WHERE id = ?1",
            params![id, print, duration],
        )?;
        tx.execute(
            "INSERT OR REPLACE INTO samples VALUES (?1, ?2)",
            params![row.sample, print],
        )?;
        // A file moved and given new tags is only recognised now.
        tx.execute(
            "DELETE FROM tracks WHERE fingerprint = ?1 AND missing AND id <> ?2",
            params![print, id],
        )?;
        Ok(tx.commit()?)
    }

    fn analysis(&self, print: &str) -> Result<Option<Analysis>, Error> {
        let found = lock(&self.read)
            .prepare_cached(
                "SELECT bpm, first_beat, grid, key, phrases FROM analyses
                 WHERE fingerprint = ?1 AND version = ?2",
            )?
            .query_row(params![print, ANALYSIS], |r| {
                let phrase = |p: &str| {
                    let (seconds, name) = p.split_once(':')?;
                    Some((seconds.parse().ok()?, name.into()))
                };
                Ok(Analysis {
                    bpm: r.get(0)?,
                    first_beat: r.get(1)?,
                    grid: BeatGrid::from_text(r.get_ref(2)?.as_str()?),
                    key: r.get(3)?,
                    phrases: r
                        .get_ref(4)?
                        .as_str()?
                        .split(' ')
                        .filter_map(phrase)
                        .collect(),
                })
            })
            .optional()?;
        Ok(found)
    }

    fn keep(&self, print: &str, a: &Analysis) -> Result<(), Error> {
        let phrases: Vec<String> = a.phrases.iter().map(|(s, n)| format!("{s}:{n}")).collect();
        lock(&self.write).execute(
            "INSERT OR REPLACE INTO analyses VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                print,
                ANALYSIS,
                a.bpm,
                a.first_beat,
                a.grid.to_text(),
                a.key,
                phrases.join(" ")
            ],
        )?;
        Ok(())
    }

    fn hot_cues(&self, print: &str) -> Result<Vec<Hotcue>, Error> {
        let cues = lock(&self.read)
            .prepare_cached(
                "SELECT number, seconds FROM hot_cues WHERE fingerprint = ?1 ORDER BY number",
            )?
            .query_map([print], |r| {
                Ok(Hotcue {
                    number: r.get::<_, i64>(0)? as usize,
                    seconds: r.get(1)?,
                    ..Default::default()
                })
            })?
            .collect::<Result<_, _>>()?;
        Ok(cues)
    }
}
