use std::collections::BTreeMap;
use std::sync::Arc;

use opendj_engine::track::MarkerKind;
use opendj_engine::{Audio, BeatGrid, GridMarker, Hotcue, Track};
use segue_mixlog::{Beats, TrackRef};

use crate::controls::HOT_CUES;

/// Names a track by its decoded sound. Changing a title leaves it alone;
/// encoding the file again gives a different one.
pub fn fingerprint(audio: &Audio) -> String {
    let mut hash = blake3::Hasher::new();
    hash.update(&audio.sample_rate.to_le_bytes());
    hash.update(&(audio.len() as u64).to_le_bytes());
    // Hashing in blocks is four times faster than frame by frame.
    let mut block = Vec::with_capacity(1 << 16);
    for i in 0..audio.len() {
        let [l, r] = audio.frame(i);
        block.extend(l.to_le_bytes());
        block.extend(r.to_le_bytes());
        if block.len() == block.capacity() {
            hash.update(&block);
            block.clear();
        }
    }
    hash.update(&block);
    format!("b3:{}", hash.finalize().to_hex())
}

/// The tracks a mix can use, by fingerprint. Cheap to clone.
#[derive(Clone, Default)]
pub struct Tracks(BTreeMap<String, Arc<Track>>);

impl Tracks {
    /// Adds a decoded track and returns its fingerprint.
    ///
    /// Only what a mix writes down is kept: its beats, key and hot cues.
    /// Anything else openDJ's library knows, such as a gain of its own, would
    /// change the sound without the log saying so. Phrases stay too, for the
    /// screen: the engine doesn't play by them.
    pub fn add(&mut self, mut track: Track) -> Result<String, String> {
        let audio = track
            .audio
            .as_ref()
            .filter(|a| a.is_complete() && a.sample_rate > 0)
            .ok_or_else(|| format!("{} isn't decoded yet", track.title))?;
        let id = fingerprint(audio);
        track.duration = audio.len() as f64 / f64::from(audio.sample_rate);
        let cues = saved_cues(&track);
        let mut phrases = std::mem::take(&mut track.info.markers);
        phrases.retain(|m| m.kind == MarkerKind::Phrase);
        track.info = Default::default();
        track.info.markers = phrases;
        track.info.hotcues = cues.iter().map(cue).collect();
        self.0.insert(id.clone(), Arc::new(track));
        Ok(id)
    }

    pub fn get(&self, id: &str) -> Option<&Arc<Track>> {
        self.0.get(id)
    }

    /// A track a mix used, with the beats it had when the mix was played.
    pub fn as_played(&self, r: &TrackRef) -> Result<Arc<Track>, String> {
        let mut track = self
            .get(&r.audio)
            .map(|t| Track::clone(t))
            .ok_or_else(|| format!("{} by {} is missing", r.title, r.artist))?;
        let marker = |&(seconds, bpm)| GridMarker { seconds, bpm };
        track.grid = BeatGrid::new(r.beats.parts.iter().map(marker).collect());
        track.bpm = r.beats.bpm;
        track.first_beat = r.beats.first;
        track.key.clone_from(&r.beats.key);
        track.info.hotcues = r.hot_cues.iter().map(cue).collect();
        Ok(Arc::new(track))
    }
}

/// The plain hot cues on a track, by pad. Its saved loops are left out.
fn saved_cues(t: &Track) -> Vec<(u8, f64)> {
    t.info
        .hotcues
        .iter()
        .filter(|c| c.number < HOT_CUES && c.end.is_none())
        .map(|c| (c.number as u8 + 1, c.seconds))
        .collect()
}

fn cue(&(pad, seconds): &(u8, f64)) -> Hotcue {
    hot_cue(usize::from(pad.max(1)) - 1, seconds)
}

/// A plain hot cue on a pad, counting from 0.
pub fn hot_cue(number: usize, seconds: f64) -> Hotcue {
    Hotcue {
        number,
        seconds,
        ..Default::default()
    }
}

/// A track as a mix writes it down.
pub(crate) fn describe(id: &str, t: &Track) -> TrackRef {
    TrackRef {
        audio: id.into(),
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
        hot_cues: saved_cues(t),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Saved mixes find their tracks by this, so it may never change.
    #[test]
    fn fingerprints_stay_the_same() {
        let frames: Vec<_> = (0..20_000).map(|i| [i as f32, -(i as f32) / 3.0]).collect();
        let mut hash = blake3::Hasher::new();
        hash.update(&48_000u32.to_le_bytes());
        hash.update(&20_000u64.to_le_bytes());
        let audio = Audio::from_frames(48_000, frames);
        for i in 0..audio.len() {
            for v in audio.frame(i) {
                hash.update(&v.to_le_bytes());
            }
        }
        let slowly = format!("b3:{}", hash.finalize().to_hex());
        assert_eq!(fingerprint(&audio), slowly);
    }
}
