//! The DJ's own labels for the sections of a track.
//!
//! Each is kept as a stretch of time, not as "the third section", and laid
//! over what was measured. So it stays in place when a later analysis puts the
//! edges somewhere else.

use opendj_engine::Track;
use rusqlite::{params, Connection};

use crate::parts::{measured_sections, Section};
use crate::{lock, Error, Library};

/// What a section can be called, in about the order they come in a track. Also
/// the names openDJ gives them.
pub const SECTION_NAMES: [&str; 7] = [
    "Intro",
    "Verse",
    "Build",
    "Drop",
    "Breakdown",
    "Chorus",
    "Outro",
];

impl Library {
    /// The parts of a track, as the DJ corrected them. `audio` is the track's
    /// fingerprint.
    pub fn sections(&self, audio: &str, track: &Track) -> Result<Vec<Section>, Error> {
        let corrected = corrections(&lock(&self.read), audio)?;
        Ok(overlay(measured_sections(track), corrected, bar(track)))
    }

    /// Keeps the DJ's name for a section and what they hear in it. This
    /// belongs to the sound, so a second copy of the file has it too, and it
    /// wins over every later analysis.
    pub fn correct(&self, audio: &str, track: &Track, section: &Section) -> Result<(), Error> {
        let Section { start, end, .. } = *section;
        if !(start.is_finite() && end.is_finite() && 0.0 <= start && start < end) {
            return Err(Error::BadSection);
        }
        // Changing a label back by hand is the same as undoing the change.
        let measured = measured_sections(track);
        let same = measured.iter().any(|m| {
            *m == Section {
                corrected: false,
                ..section.clone()
            }
        });
        let mut db = lock(&self.write);
        let tx = db.transaction()?;
        forget(&tx, audio, start, end)?;
        if !same {
            tx.execute(
                "INSERT INTO corrections VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    audio,
                    start,
                    end,
                    section.name,
                    section.drums,
                    section.bass,
                    section.melody
                ],
            )?;
        }
        Ok(tx.commit()?)
    }

    /// Goes back to what was measured between these times, in seconds.
    pub fn undo_correction(&self, audio: &str, start: f64, end: f64) -> Result<(), Error> {
        Ok(forget(&lock(&self.write), audio, start, end)?)
    }
}

/// The corrections for a sound, in order. They never overlap.
fn corrections(db: &Connection, audio: &str) -> rusqlite::Result<Vec<Section>> {
    db.prepare_cached(
        "SELECT from_second, to_second, name, drums, bass, melody FROM corrections
         WHERE fingerprint = ?1 ORDER BY from_second",
    )?
    .query_map([audio], |r| {
        Ok(Section {
            start: r.get(0)?,
            end: r.get(1)?,
            name: r.get(2)?,
            drums: r.get(3)?,
            bass: r.get(4)?,
            melody: r.get(5)?,
            corrected: true,
        })
    })?
    .collect()
}

/// Removes every correction that reaches into this stretch.
fn forget(db: &Connection, audio: &str, start: f64, end: f64) -> rusqlite::Result<()> {
    db.execute(
        "DELETE FROM corrections
         WHERE fingerprint = ?1 AND from_second < ?3 AND to_second > ?2",
        params![audio, start, end],
    )?;
    Ok(())
}

/// How long a bar lasts, in seconds.
fn bar(track: &Track) -> f64 {
    if track.bpm > 0.0 {
        240.0 / track.bpm
    } else {
        0.0
    }
}

/// Puts the corrections in place of what was measured there. What is left of a
/// measured section beside one stays, unless it is shorter than `least`
/// seconds: then the edges were meant to be the same, and it joins the
/// correction.
fn overlay(measured: Vec<Section>, mut corrected: Vec<Section>, least: f64) -> Vec<Section> {
    let mut kept = Vec::new();
    for section in measured {
        let mut from = section.start;
        let mut cut = false;
        for c in &mut corrected {
            if c.end <= from || c.start >= section.end {
                continue;
            }
            let before = c.start - from;
            if before > 0.0 && before >= least {
                kept.push(Section {
                    start: from,
                    end: c.start,
                    ..section.clone()
                });
            } else {
                c.start = c.start.min(from);
            }
            from = c.end;
            cut = true;
        }
        let left = section.end - from;
        if !cut || left > 0.0 && left >= least {
            kept.push(Section {
                start: from,
                ..section
            });
        } else if let Some(c) = corrected.iter_mut().find(|c| c.end == from) {
            c.end = c.end.max(section.end);
        }
    }
    kept.append(&mut corrected);
    kept.sort_by(|a, b| a.start.total_cmp(&b.start));
    kept
}

#[cfg(test)]
mod tests {
    use super::*;

    fn section(start: f64, end: f64, name: &str) -> Section {
        Section {
            start,
            end,
            name: name.into(),
            ..Section::default()
        }
    }

    /// Lays corrections over two sections of 32 seconds, with bars of 2.
    fn over(corrected: &[(f64, f64)]) -> Vec<(f64, f64, String)> {
        let measured = vec![section(0.0, 32.0, "A"), section(32.0, 64.0, "B")];
        let mine = corrected.iter().map(|&(a, b)| section(a, b, "mine"));
        let all = overlay(measured, mine.collect(), 2.0);
        all.into_iter().map(|s| (s.start, s.end, s.name)).collect()
    }

    fn is(found: &[(f64, f64, String)], wanted: &[(f64, f64, &str)]) {
        let found: Vec<_> = found.iter().map(|(a, b, n)| (*a, *b, n.as_str())).collect();
        assert_eq!(found, wanted);
    }

    #[test]
    fn a_correction_takes_the_place_of_what_was_there() {
        is(&over(&[]), &[(0.0, 32.0, "A"), (32.0, 64.0, "B")]);
        is(
            &over(&[(0.0, 32.0)]),
            &[(0.0, 32.0, "mine"), (32.0, 64.0, "B")],
        );
        is(&over(&[(0.0, 64.0)]), &[(0.0, 64.0, "mine")]);
        // Inside one, across an edge, and up to one another.
        is(
            &over(&[(8.0, 16.0)]),
            &[
                (0.0, 8.0, "A"),
                (8.0, 16.0, "mine"),
                (16.0, 32.0, "A"),
                (32.0, 64.0, "B"),
            ],
        );
        is(
            &over(&[(24.0, 40.0), (40.0, 48.0)]),
            &[
                (0.0, 24.0, "A"),
                (24.0, 40.0, "mine"),
                (40.0, 48.0, "mine"),
                (48.0, 64.0, "B"),
            ],
        );
    }

    #[test]
    fn less_than_a_bar_is_not_left_over() {
        is(
            &over(&[(0.5, 31.0)]),
            &[(0.0, 32.0, "mine"), (32.0, 64.0, "B")],
        );
        is(
            &over(&[(1.0, 32.5)]),
            &[(0.0, 32.5, "mine"), (32.5, 64.0, "B")],
        );
        is(
            &over(&[(8.0, 20.0), (21.0, 32.0)]),
            &[
                (0.0, 8.0, "A"),
                (8.0, 20.0, "mine"),
                (20.0, 32.0, "mine"),
                (32.0, 64.0, "B"),
            ],
        );
        is(
            &over(&[(31.0, 64.0)]),
            &[(0.0, 31.0, "A"), (31.0, 64.0, "mine")],
        );
        // A whole bar is.
        is(
            &over(&[(2.0, 32.0)]),
            &[(0.0, 2.0, "A"), (2.0, 32.0, "mine"), (32.0, 64.0, "B")],
        );
    }
}
