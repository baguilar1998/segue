use std::collections::BTreeMap;
use std::sync::Arc;

use opendj_engine::{Audio, BeatGrid, GridMarker, Track};
use segue_mixlog::{Beats, TrackRef};

/// Names a track by its decoded sound. Changing a title leaves it alone;
/// encoding the file again gives a different one.
pub fn fingerprint(audio: &Audio) -> String {
    let mut hash = blake3::Hasher::new();
    hash.update(&audio.sample_rate.to_le_bytes());
    hash.update(&(audio.len() as u64).to_le_bytes());
    for i in 0..audio.len() {
        let [l, r] = audio.frame(i);
        hash.update(&l.to_le_bytes());
        hash.update(&r.to_le_bytes());
    }
    format!("b3:{}", hash.finalize().to_hex())
}

/// The tracks a mix can use, by fingerprint. Cheap to clone.
#[derive(Clone, Default)]
pub struct Tracks(BTreeMap<String, Arc<Track>>);

impl Tracks {
    /// Adds a decoded track and returns its fingerprint.
    ///
    /// Only what a mix writes down is kept. Anything else openDJ's library
    /// knows, such as a gain of its own, would change the sound without the
    /// log saying so.
    pub fn add(&mut self, mut track: Track) -> Result<String, String> {
        let audio = track
            .audio
            .as_ref()
            .filter(|a| a.is_complete() && a.sample_rate > 0)
            .ok_or_else(|| format!("{} isn't decoded yet", track.title))?;
        let id = fingerprint(audio);
        track.duration = audio.len() as f64 / f64::from(audio.sample_rate);
        track.info = Default::default();
        self.0.insert(id.clone(), Arc::new(track));
        Ok(id)
    }

    pub fn get(&self, id: &str) -> Option<&Arc<Track>> {
        self.0.get(id)
    }

    /// The tracks as a mix writes them down.
    pub fn refs(&self) -> Vec<TrackRef> {
        self.0
            .iter()
            .map(|(id, t)| TrackRef {
                audio: id.clone(),
                title: t.title.clone(),
                artist: t.artist.clone(),
                beats: Beats {
                    bpm: t.bpm,
                    first: t.first_beat,
                    parts: t
                        .grid
                        .markers()
                        .iter()
                        .map(|m| (m.seconds, m.bpm))
                        .collect(),
                    key: t.key.clone(),
                },
            })
            .collect()
    }

    /// The tracks a mix used, with the beats they had when it was played.
    pub fn as_played(&self, refs: &[TrackRef]) -> Result<Tracks, String> {
        let mut played = Tracks::default();
        for r in refs {
            let mut track = self
                .get(&r.audio)
                .map(|t| Track::clone(t))
                .ok_or_else(|| format!("{} by {} is missing", r.title, r.artist))?;
            track.grid = BeatGrid::new(
                r.beats
                    .parts
                    .iter()
                    .map(|&(seconds, bpm)| GridMarker { seconds, bpm })
                    .collect(),
            );
            track.bpm = r.beats.bpm;
            track.first_beat = r.beats.first;
            track.key.clone_from(&r.beats.key);
            played.0.insert(r.audio.clone(), Arc::new(track));
        }
        Ok(played)
    }
}
