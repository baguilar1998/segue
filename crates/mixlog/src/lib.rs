//! The mix log.
//!
//! A saved mix is a list of moves. Each move says which control changed, its
//! new value, and the exact engine frame it took effect on. There is no audio
//! in a mix: tracks are named by a fingerprint of their sound, and replay
//! needs the listener's own files.
//!
//! On disk a mix is JSON Lines: one [`Header`], then one [`Move`] per line in
//! the order they were applied. A line is written as soon as its move happens,
//! so a crash loses at most the last one.

use std::io::{self, BufRead, Write};

use serde::{Deserialize, Serialize};

/// The version of this file format.
pub const FORMAT: u32 = 1;

/// The first line of a mix.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Header {
    /// The format version, [`FORMAT`] when written by this crate.
    pub segue_mix: u32,
    /// The engine that played the mix. Another engine may sound different.
    pub engine: String,
    pub sample_rate: u32,
    /// The engine step in frames. Moves only take effect between steps.
    pub step: u32,
}

/// A track used in a mix, without its audio or where the file is kept.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TrackRef {
    /// Fingerprint of the decoded sound, so editing tags doesn't change it.
    pub audio: String,
    pub title: String,
    pub artist: String,
    /// The beats as they were when the mix was played. Sync, loops and effects
    /// follow them, so correcting a track's beat grid later must not change
    /// its old mixes.
    pub beats: Beats,
    /// The hot cues already set when it was loaded: the pad, from 1 to 8, and
    /// its place in seconds.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hot_cues: Vec<(u8, f64)>,
}

/// Where a track's beats fall.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Beats {
    pub bpm: f64,
    /// In seconds.
    pub first: f64,
    /// For a tempo that changes: the second each part starts on, and its BPM.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parts: Vec<(f64, f64)>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub key: String,
}

/// Something a DJ can move. Values are what the control means, never raw MIDI
/// numbers, so a mix outlives the controller it was played on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Control {
    /// Puts a track on a deck. The value is its fingerprint, and the move
    /// also carries a [`TrackRef`].
    Load,
    /// 1 plays, 0 pauses.
    Play,
    /// The CUE button: 1 when it goes down, 0 when it comes up.
    Cue,
    /// Presses a hot cue pad, from 1 to 8. An empty one is set here, and one
    /// already set jumps to its place.
    HotCue,
    /// Clears a hot cue, from 1 to 8.
    HotCueClear,
    /// Jumps this many beats, forwards or backwards.
    Jump,
    /// Jumps to a place in the track, in seconds. With [`Quantize`] on it
    /// lands on the beat.
    ///
    /// [`Quantize`]: Control::Quantize
    Seek,
    /// Turns the wheel by its rim: units moved, forwards or backwards.
    Jog,
    /// 1 while a hand is on top of the wheel, holding the record.
    Touch,
    /// Turns the held record: degrees, forwards or backwards.
    Scratch,
    /// Presses a loop pad of this many beats. It starts a loop here. If one is
    /// already on, another size changes its length and the same size leaves
    /// it. 0 leaves whatever loop is on.
    Loop,
    /// Marks where a loop starts, by hand.
    LoopIn,
    /// Marks where it ends, and starts looping.
    LoopOut,
    /// Leaves the loop, or goes back into the last one.
    Reloop,
    /// Playback speed from 0.5 to 1.5, where 1 is the track's own tempo.
    Tempo,
    /// 1 follows the other deck's tempo and beat. The engine sets the tempo
    /// itself while this is on.
    Sync,
    /// 1 keeps the key while the tempo changes.
    KeyLock,
    /// 1 makes loops and jumps land on the beat.
    Quantize,
    /// Knobs run from 0 to 1, with 0.5 at the centre.
    Trim,
    EqHigh,
    EqMid,
    EqLow,
    Filter,
    /// The channel fader, 0 to 1.
    Volume,
    /// 0 is deck 1, 1 is deck 2.
    Crossfader,
    /// The beat effect by name, such as `echo`.
    FxType,
    /// Which deck the effect is on. 0 is both.
    FxDeck,
    /// The effect's length in beats. Each effect uses the nearest it can do.
    FxBeats,
    FxDepth,
    FxOn,
    /// 1 sends a deck to the headphones.
    Listen,
    /// What the headphones play: 0 is the decks chosen with `Listen`, 1 is the
    /// main mix.
    HeadMix,
    HeadLevel,
}

impl Control {
    /// Whether this is a button rather than a knob, fader or wheel. Pressing
    /// buttons in a different order does something different, so each one is
    /// given an engine step of its own.
    pub fn is_button(self) -> bool {
        use Control::*;
        match self {
            Load | Play | Cue | HotCue | HotCueClear | Jump | Seek | Touch | Loop | LoopIn
            | LoopOut | Reloop | Sync | KeyLock | Quantize | FxType | FxDeck | FxBeats | FxOn
            | Listen => true,
            Jog | Scratch | Tempo | Trim | EqHigh | EqMid | EqLow | Filter | Volume
            | Crossfader | FxDepth | HeadMix | HeadLevel => false,
        }
    }
}

/// A move's value.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Value {
    Number(f64),
    Text(String),
}

impl From<f64> for Value {
    fn from(v: f64) -> Self {
        Value::Number(v)
    }
}

impl From<&str> for Value {
    fn from(v: &str) -> Self {
        Value::Text(v.into())
    }
}

/// What a DJ did, before the engine has given it a time.
#[derive(Clone, Debug, PartialEq)]
pub struct Action {
    /// From 1. `None` for controls shared by both decks.
    pub deck: Option<u8>,
    pub control: Control,
    pub value: Value,
}

impl Action {
    pub fn deck(deck: u8, control: Control, value: impl Into<Value>) -> Self {
        Self {
            deck: Some(deck),
            control,
            value: value.into(),
        }
    }

    pub fn shared(control: Control, value: impl Into<Value>) -> Self {
        Self {
            deck: None,
            control,
            value: value.into(),
        }
    }
}

/// One line of a mix: an action and when it took effect.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Move {
    /// Counts up from 0. Keeps the order of moves that share a frame.
    pub n: u64,
    /// The engine frame.
    pub f: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deck: Option<u8>,
    pub c: Control,
    pub v: Value,
    /// For a load: which track it was, as it was then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track: Option<TrackRef>,
}

impl Move {
    pub fn new(n: u64, f: u64, action: Action) -> Self {
        Self {
            n,
            f,
            deck: action.deck,
            c: action.control,
            v: action.value,
            track: None,
        }
    }
}

/// A whole mix in memory.
#[derive(Clone, Debug, PartialEq)]
pub struct Mix {
    pub header: Header,
    pub moves: Vec<Move>,
}

fn bad(message: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

/// Writes one header or move as a line.
pub fn write_line(out: &mut impl Write, line: &impl Serialize) -> io::Result<()> {
    serde_json::to_writer(&mut *out, line)?;
    out.write_all(b"\n")
}

impl Mix {
    pub fn write(&self, out: &mut impl Write) -> io::Result<()> {
        write_line(out, &self.header)?;
        for m in &self.moves {
            write_line(out, m)?;
        }
        Ok(())
    }

    /// Reads a mix, refusing one whose moves are missing, out of order or off
    /// the engine's step. A half-written last line, as a crash leaves behind,
    /// is dropped.
    pub fn read(input: impl BufRead) -> io::Result<Mix> {
        let mut lines = input.split(b'\n');
        let first = lines
            .next()
            .ok_or_else(|| bad("the file is empty".into()))??;
        let header: Header = serde_json::from_slice(&first)
            .map_err(|e| bad(format!("line 1 is not a mix header: {e}")))?;
        if header.segue_mix != FORMAT {
            return Err(bad(format!(
                "this mix uses format {}, but this version of Segue reads format {FORMAT}",
                header.segue_mix
            )));
        }
        if header.step == 0 {
            return Err(bad("the engine step can't be 0".into()));
        }
        let lines = lines.collect::<io::Result<Vec<_>>>()?;
        // Every finished line ends in a newline, so the last piece is empty
        // unless writing stopped part way.
        let mut moves: Vec<Move> = Vec::with_capacity(lines.len());
        for (i, line) in lines.iter().enumerate() {
            let number = i + 2;
            if line.is_empty() && i + 1 == lines.len() {
                break;
            }
            let m: Move = match serde_json::from_slice(line) {
                Ok(m) => m,
                Err(_) if i + 1 == lines.len() => break,
                Err(e) => return Err(bad(format!("line {number} is not a move: {e}"))),
            };
            if m.n != moves.len() as u64 {
                return Err(bad(format!(
                    "line {number} is move {}, but move {} should come next",
                    m.n,
                    moves.len()
                )));
            }
            if !m.f.is_multiple_of(u64::from(header.step)) {
                return Err(bad(format!("line {number} is not on an engine step")));
            }
            if moves.last().is_some_and(|last| m.f < last.f) {
                return Err(bad(format!("line {number} goes back in time")));
            }
            moves.push(m);
        }
        Ok(Mix { header, moves })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mix() -> Mix {
        let actions = [
            Action::deck(1, Control::Load, "b3:0011"),
            Action::deck(1, Control::Play, 1.0),
            // A value with no short decimal form.
            Action::deck(2, Control::EqLow, 0.1 + 0.2),
            Action::shared(Control::Crossfader, 1.0 / 3.0),
            Action::shared(Control::FxType, "echo"),
        ];
        Mix {
            header: Header {
                segue_mix: FORMAT,
                engine: "test".into(),
                sample_rate: 48_000,
                step: 64,
            },
            moves: actions
                .into_iter()
                .enumerate()
                .map(|(n, a)| Move::new(n as u64, n as u64 * 64, a))
                .map(|m| Move {
                    track: (m.c == Control::Load).then(track),
                    ..m
                })
                .collect(),
        }
    }

    fn track() -> TrackRef {
        TrackRef {
            audio: "b3:0011".into(),
            title: "Night Bus".into(),
            artist: "Mara Voss".into(),
            beats: Beats {
                bpm: 124.0 + 1.0 / 3.0,
                first: 0.12,
                parts: vec![(0.12, 124.0), (60.0, 125.5)],
                key: "Am".into(),
            },
            hot_cues: vec![(1, 0.12), (8, 61.3)],
        }
    }

    fn text(mix: &Mix) -> String {
        let mut out = Vec::new();
        mix.write(&mut out).unwrap();
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn reads_back_exactly_what_was_written() {
        let m = mix();
        assert_eq!(Mix::read(text(&m).as_bytes()).unwrap(), m);
    }

    #[test]
    fn every_number_survives_the_file_bit_for_bit() {
        // A spread of awkward values, from a simple fixed sequence.
        let mut x = 0x2545_f491_4f6c_dd1du64;
        for _ in 0..20_000 {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            let v = (x >> 11) as f64 / (1u64 << 53) as f64;
            let json = serde_json::to_string(&Value::Number(v)).unwrap();
            let Value::Number(back) = serde_json::from_str(&json).unwrap() else {
                panic!("{json} came back as text");
            };
            assert_eq!(back.to_bits(), v.to_bits(), "{json}");
        }
    }

    #[test]
    fn a_line_looks_like_the_plan_says() {
        let line = text(&mix()).lines().nth(4).unwrap().to_string();
        assert_eq!(
            line,
            r#"{"n":3,"f":192,"c":"crossfader","v":0.3333333333333333}"#
        );
    }

    #[test]
    fn a_crash_part_way_through_a_line_loses_only_that_move() {
        let m = mix();
        let t = text(&m);
        let cut = Mix::read(&t.as_bytes()[..t.len() - 9]).unwrap();
        assert_eq!(cut.moves, m.moves[..m.moves.len() - 1]);
    }

    #[test]
    fn damaged_mixes_are_refused() {
        let good = text(&mix());
        let lines: Vec<&str> = good.lines().collect();
        let without = |skip: usize| {
            let kept: Vec<&str> = (0..lines.len())
                .filter(|&i| i != skip)
                .map(|i| lines[i])
                .collect();
            kept.join("\n") + "\n"
        };
        let error = |t: &str| Mix::read(t.as_bytes()).unwrap_err().to_string();
        assert!(error("").contains("empty"));
        assert!(error(&without(0)).contains("not a mix header"));
        assert!(error(&without(2)).contains("should come next"));
        assert!(error(&good.replace("\"f\":128", "\"f\":100")).contains("engine step"));
        assert!(error(&good.replace("\"f\":128", "\"f\":0")).contains("back in time"));
        assert!(error(&good.replace("\"segue_mix\":1", "\"segue_mix\":9")).contains("format 9"));
        assert!(error(&good.replace("\"play\"", "\"warp\"")).contains("line 3"));
    }
}
