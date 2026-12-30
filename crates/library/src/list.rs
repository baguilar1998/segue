use std::cmp::Ordering;
use std::path::PathBuf;

use opendj_engine::key::Key;
use rusqlite::{Params, Row};
use unicode_normalization::UnicodeNormalization;

use crate::{lock, sound, Error, Library};

/// A track as the list shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub id: i64,
    pub path: PathBuf,
    /// From the file's tags, or else its name.
    pub title: String,
    pub artist: String,
    pub album: String,
    pub genre: String,
    /// From the analysis, or until then from the tags.
    pub bpm: Option<f64>,
    /// In Camelot notation, such as "8A". The tags' key wins.
    pub key: Option<String>,
    /// Seconds.
    pub duration: f64,
    /// Whether its beats are known, so that it loads quickly.
    pub analysed: bool,
    /// The file isn't where it was.
    pub missing: bool,
    /// Why it couldn't be played. Loading it tries again.
    pub error: Option<String>,
}

/// What a list of tracks can be sorted by.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Column {
    #[default]
    Title,
    Artist,
    Album,
    Genre,
    Bpm,
    Key,
    Duration,
}

/// The order of a list. Tracks with nothing in the column always come last.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sort {
    pub by: Column,
    pub descending: bool,
}

/// `text` as it is searched and sorted: without case, accents or spare spaces.
pub fn fold(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.nfkd().flat_map(char::to_lowercase) {
        match c {
            // Accents, and the mark that asks for a colour emoji.
            '\u{300}'..='\u{36f}' | '\u{fe0f}' => {}
            // Letters that Unicode doesn't count as accented.
            'ø' => out.push('o'),
            'ł' => out.push('l'),
            'đ' | 'ð' => out.push('d'),
            'ħ' => out.push('h'),
            'ı' => out.push('i'),
            'æ' => out.push_str("ae"),
            'œ' => out.push_str("oe"),
            'ß' => out.push_str("ss"),
            'þ' => out.push_str("th"),
            'ς' => out.push('σ'),
            c if c.is_whitespace() => {
                if !out.is_empty() && !out.ends_with(' ') {
                    out.push(' ');
                }
            }
            c => out.push(c),
        }
    }
    out.truncate(out.trim_end().len());
    out
}

/// What the `search` column holds.
pub fn searchable(title: &str, artist: &str, album: &str) -> String {
    [title, artist, album].map(fold).join("\n")
}

struct Listed {
    entry: Entry,
    search: String,
}

/// What a row is sorted by.
enum By {
    Nothing,
    Number(f64),
    Text(String),
}

impl Listed {
    fn read(r: &Row) -> rusqlite::Result<Self> {
        Ok(Self {
            entry: Entry {
                id: r.get(0)?,
                path: PathBuf::from(r.get::<_, String>(1)?),
                title: r.get(2)?,
                artist: r.get(3)?,
                album: r.get(4)?,
                genre: r.get(5)?,
                bpm: r.get(6)?,
                key: r.get(7)?,
                duration: r.get(8)?,
                analysed: r.get(9)?,
                missing: r.get(10)?,
                error: r.get(11)?,
            },
            search: r.get(12)?,
        })
    }

    fn by(&self, column: Column) -> By {
        let e = &self.entry;
        let part = |i| self.search.split('\n').nth(i).unwrap_or("").to_string();
        let by = match column {
            Column::Title => By::Text(part(0)),
            Column::Artist => By::Text(part(1)),
            Column::Album => By::Text(part(2)),
            Column::Genre => By::Text(fold(&e.genre)),
            Column::Bpm => e.bpm.map_or(By::Nothing, By::Number),
            // Round the Camelot wheel: 1A, 1B, 2A...
            Column::Key => match e.key.as_deref().and_then(Key::parse) {
                Some(k) => {
                    By::Number(f64::from(k.camelot_number()) + if k.minor { 0.0 } else { 0.5 })
                }
                None => By::Nothing,
            },
            Column::Duration if e.duration > 0.0 => By::Number(e.duration),
            Column::Duration => By::Nothing,
        };
        match by {
            By::Text(t) if t.is_empty() => By::Nothing,
            by => by,
        }
    }
}

fn compare(a: &By, b: &By, descending: bool) -> Ordering {
    let order = match (a, b) {
        (By::Nothing, By::Nothing) => return Ordering::Equal,
        (By::Nothing, _) => return Ordering::Greater,
        (_, By::Nothing) => return Ordering::Less,
        (By::Number(a), By::Number(b)) => a.total_cmp(b),
        (By::Text(a), By::Text(b)) => a.cmp(b),
        // A column is all numbers or all text.
        _ => Ordering::Equal,
    };
    if descending {
        order.reverse()
    } else {
        order
    }
}

impl Library {
    /// The tracks with every word of `search` in their title, artist or album,
    /// whatever the case and accents. An empty search gives them all.
    pub fn tracks(&self, search: &str, sort: Sort) -> Result<Vec<Entry>, Error> {
        let search = fold(search);
        let words: Vec<&str> = search.split(' ').collect();
        let wanted = |text: &str| words.iter().all(|w| text.contains(w));
        let mut rows: Vec<(By, Listed)> = self
            .listed("", [], wanted)?
            .into_iter()
            .map(|l| (l.by(sort.by), l))
            .collect();
        rows.sort_by(|(a, x), (b, y)| {
            compare(a, b, sort.descending)
                .then_with(|| x.search.cmp(&y.search))
                .then(x.entry.id.cmp(&y.entry.id))
        });
        Ok(rows.into_iter().map(|(_, l)| l.entry).collect())
    }

    /// The track with this sound, for replaying a mix. A file that was moved
    /// or renamed is found once a scan has seen it.
    ///
    /// A file changed since it was last loaded, by new tags for instance, is
    /// given if there is nothing surer. Loading it tells whether the sound is
    /// still the same.
    pub fn find(&self, fingerprint: &str) -> Result<Option<Entry>, Error> {
        let found = self.listed(
            "WHERE t.fingerprint = ?1 ORDER BY t.missing, t.changed, t.id LIMIT 1",
            [fingerprint],
            |_| true,
        )?;
        Ok(found.into_iter().next().map(|l| l.entry))
    }

    pub(crate) fn entry(&self, id: i64) -> Result<Entry, Error> {
        let found = self.listed("WHERE t.id = ?1", [id], |_| true)?;
        found
            .into_iter()
            .next()
            .map(|l| l.entry)
            .ok_or(Error::NoSuchTrack)
    }

    /// The rows `filter` picks whose search text is `wanted`.
    fn listed(
        &self,
        filter: &str,
        params: impl Params,
        wanted: impl Fn(&str) -> bool,
    ) -> Result<Vec<Listed>, Error> {
        let db = lock(&self.read);
        let mut query = db.prepare_cached(&format!(
            "SELECT t.id, t.path, t.title, t.artist, t.album, t.genre,
                    coalesce(nullif(a.bpm, 0), t.tag_bpm), coalesce(t.tag_key, a.key),
                    t.duration, a.fingerprint IS NOT NULL, t.missing, t.error, t.search
             FROM tracks t LEFT JOIN analyses a
             ON a.fingerprint = t.fingerprint AND NOT t.changed AND a.version = {}
             {filter}",
            sound::ANALYSIS
        ))?;
        let mut rows = query.query(params)?;
        let mut out = Vec::new();
        while let Some(r) = rows.next()? {
            if wanted(r.get_ref(12)?.as_str().unwrap_or("")) {
                out.push(Listed::read(r)?);
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folding_drops_case_accents_and_spare_spaces() {
        for (from, to) in [
            ("  Björk \t Jóga ", "bjork joga"),
            ("Røyksopp", "royksopp"),
            ("STRASSE straße", "strasse strasse"),
            ("İstanbul ışık", "istanbul isik"),
            ("ΟΔΟΣ οδός", "οδοσ οδοσ"),
            ("ＦＵＬＬ ｗｉｄｔｈ", "full width"),
            ("I ❤️ 🔥", "i ❤ 🔥"),
            ("100% \"it's\" a_b\nc", "100% \"it's\" a_b c"),
        ] {
            assert_eq!(fold(from), to);
        }
    }
}
