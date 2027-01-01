//! Compares two takes of the same blend.
//!
//! A blend is the same in both if it goes from the same track to the same
//! track, by their sound. A difference only counts as a change if it is larger
//! than the measurement can be wrong by, and if a listener could notice either
//! one. Better and worse follow what the notes say: beats that are closer, or
//! less of two basslines at once. What is a matter of taste, such as how long
//! a blend is, is only ever different.

use crate::measure::{Effect, DOUBT, FLAM, LEFT, REACH, SLACK};
use crate::notes::{BRIEF, DROP, MELODIES, STEP, STRETCH};
use crate::Blend;

/// Tempos this much apart, as a share, drift by 20 ms in four seconds. The
/// analysis is several times surer of a tempo.
const GAP: f64 = 0.005;
/// The same for how far a track is from its own tempo.
const OWN: f64 = 0.01;
/// Two takes can seem this many bars apart in how long an effect was left on
/// and be the same.
const BARS: f64 = 1.0;
/// The most changes named in a summary.
const NAMED: usize = 3;

/// Something two takes are compared by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Measure {
    Beats,
    Basslines,
    Start,
    Dip,
    Level,
    Effects,
    Tempos,
    Keys,
    Length,
}

impl Measure {
    pub fn name(self) -> &'static str {
        match self {
            Measure::Beats => "Beats",
            Measure::Basslines => "Basslines",
            Measure::Start => "Start",
            Measure::Dip => "Volume dip",
            Measure::Level => "New track's level",
            Measure::Effects => "Effects",
            Measure::Tempos => "Tempos",
            Measure::Keys => "Keys",
            Measure::Length => "Length",
        }
    }
}

/// What became of a measure from the older take to the newer one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Better,
    Worse,
    /// Neither, such as a longer blend.
    Different,
    /// Not enough to be sure of, or to notice.
    Same,
    /// It couldn't be measured in one of the takes, or in both.
    Unknown,
}

/// One measure in both takes, the older first.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub measure: Measure,
    /// What each take did, such as "41 ms apart".
    pub did: [String; 2],
    /// When, in seconds from the start of each mix.
    pub at: [f64; 2],
    pub change: Change,
    /// The change in a word or two, such as "Better" or "Longer".
    pub word: &'static str,
}

/// A blend that is in both takes.
#[derive(Clone, Debug, PartialEq)]
pub struct Retake {
    /// The titles of the track that was playing and the one that came in.
    pub from: String,
    pub to: String,
    /// When it began in each, in seconds from the start of the mix.
    pub at: [f64; 2],
    /// Such as "Beats closer, basslines overlap longer".
    pub summary: String,
    /// Every measure, those that changed first. Effects are only among them
    /// if one was left on.
    pub rows: Vec<Row>,
}

/// Two takes, the older first.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Comparison {
    pub blends: Vec<Retake>,
    /// How many more times each take has one of these blends. The first is
    /// compared with the first, the second with the second and so on.
    pub left: [usize; 2],
}

/// Compares the blends that both takes have. There may be none.
pub fn compare(older: &[Blend], newer: &[Blend]) -> Comparison {
    let mut found = Comparison::default();
    let mut free: Vec<&Blend> = newer.iter().collect();
    for a in older {
        if let Some(i) = free.iter().position(|b| b.sounds == a.sounds) {
            found.blends.push(retake([a, free.remove(i)]));
        } else if newer.iter().any(|b| b.sounds == a.sounds) {
            found.left[0] += 1;
        }
    }
    let shared = |b: &&&Blend| older.iter().any(|a| a.sounds == b.sounds);
    found.left[1] = free.iter().filter(shared).count();
    found
}

fn retake(takes: [&Blend; 2]) -> Retake {
    let mut judged = vec![
        judge(takes, Measure::Beats, beats),
        judge(takes, Measure::Basslines, basslines),
        judge(takes, Measure::Start, start),
        judge(takes, Measure::Dip, dip),
        judge(takes, Measure::Level, level),
        judge(takes, Measure::Effects, effects),
        judge(takes, Measure::Tempos, tempos),
        judge(takes, Measure::Keys, keys),
        judge(takes, Measure::Length, length),
    ];
    // Most blends leave nothing on, and then there is nothing to say.
    if !takes.iter().any(|b| kept(b).any(Effect::left_on)) {
        judged.retain(|(row, _)| row.measure != Measure::Effects);
    }
    let summary = summary(&judged);
    let mut rows: Vec<Row> = judged.into_iter().map(|(row, _)| row).collect();
    rows.sort_by_key(|row| match row.change {
        Change::Better | Change::Worse => 0,
        Change::Different => 1,
        Change::Same => 2,
        Change::Unknown => 3,
    });
    Retake {
        from: takes[1].from.clone(),
        to: takes[1].to.clone(),
        at: takes.map(|b| b.start),
        summary,
        rows,
    }
}

/// What a take did in one measure.
struct Did {
    at: f64,
    words: String,
    /// What there should be less of.
    values: Vec<Value>,
}

struct Value {
    is: f64,
    /// Two takes can seem this much apart and be the same.
    sure: f64,
    /// Nobody notices less than this.
    heard: f64,
    /// What less and more of it are called in a summary.
    less: &'static str,
    more: &'static str,
}

/// A measure in both takes, and its change as a summary says it.
fn judge(
    takes: [&Blend; 2],
    measure: Measure,
    read: fn(&Blend) -> Option<Did>,
) -> (Row, &'static str) {
    let did = takes.map(read);
    let (mut change, mut says) = (Change::Unknown, "");
    if let [Some(a), Some(b)] = &did {
        change = Change::Same;
        for (a, b) in a.values.iter().zip(&b.values) {
            let sure = a.sure.max(b.sure);
            if (a.is - b.is).abs() <= sure || a.is.max(b.is) < a.heard {
                continue;
            }
            let (this, words) = if b.is < a.is {
                (Change::Better, b.less)
            } else {
                (Change::Worse, b.more)
            };
            (change, says) = match change {
                Change::Same => (this, words),
                before if before == this => (this, says),
                // Better in one way and worse in another.
                _ => (Change::Different, "tempos different"),
            };
        }
    }
    let mut word = match change {
        Change::Better => "Better",
        Change::Worse => "Worse",
        Change::Different => "Different",
        Change::Same => "About the same",
        Change::Unknown => "Can't compare",
    };
    if measure == Measure::Length && change != Change::Same {
        // Only a matter of taste.
        word = if change == Change::Better {
            "Shorter"
        } else {
            "Longer"
        };
        change = Change::Different;
    }
    let at = [0, 1].map(|n| did[n].as_ref().map_or(takes[n].start, |d| d.at));
    let row = Row {
        measure,
        did: did.map(|d| d.map_or("Not measured".into(), |d| d.words)),
        at,
        change,
        word,
    };
    (row, says)
}

fn beats(blend: &Blend) -> Option<Did> {
    let beats = blend.facts.beats.as_ref()?;
    Some(Did {
        at: if beats.apart > 0.0 {
            beats.apart_at
        } else {
            blend.start
        },
        words: format!("{:.0} ms apart", beats.average * 1000.0),
        values: vec![Value {
            is: beats.average,
            // Each take can be out by as much, either way.
            sure: 2.0 * DOUBT,
            heard: FLAM,
            less: "beats closer",
            more: "beats further apart",
        }],
    })
}

/// Where sections start and end is only known to the nearest bar, so this is
/// how sure the seconds that something played for are.
fn bar(blend: &Blend) -> f64 {
    let bpm = blend.facts.tempo.as_ref().map(|t| t.bpm[0].min(t.bpm[1]));
    bpm.map_or(BRIEF, |bpm| (240.0 / bpm).max(BRIEF))
}

fn basslines(blend: &Blend) -> Option<Did> {
    let bass = blend.facts.bass.as_ref()?;
    let some = bass.together >= 0.5;
    Some(Did {
        at: if some { bass.at } else { blend.start },
        words: if some {
            format!("Overlapped for {:.0} s", bass.together)
        } else {
            "Never overlapped".into()
        },
        values: vec![Value {
            is: bass.together,
            sure: bar(blend),
            heard: BRIEF,
            less: "basslines overlap less",
            more: "basslines overlap longer",
        }],
    })
}

fn start(blend: &Blend) -> Option<Did> {
    let start = blend.facts.start.as_ref()?;
    let bars = match start.bars.unsigned_abs() {
        1 => "1 bar".into(),
        n => format!("{n} bars"),
    };
    let words = match (start.bars, start.on_phrase) {
        (0, _) => "On the phrase".into(),
        (_, false) => format!("Phrases {bars} apart"),
        (1.., true) => format!("{bars} late"),
        (_, true) => format!("{bars} early"),
    };
    Some(Did {
        at: start.at,
        words,
        values: vec![Value {
            is: start.beats.abs(),
            sure: SLACK,
            heard: SLACK,
            less: "start nearer the phrase",
            more: "start further from the phrase",
        }],
    })
}

fn dip(blend: &Blend) -> Option<Did> {
    let volume = blend.facts.volume.as_ref()?;
    let dip = volume.dip();
    Some(Did {
        at: volume.lowest_at,
        words: if dip < 1.0 {
            "No dip".into()
        } else {
            format!("Dropped {dip:.0} dB")
        },
        values: vec![Value {
            is: dip,
            sure: STEP,
            heard: DROP,
            less: "smaller volume dip",
            more: "bigger volume dip",
        }],
    })
}

fn level(blend: &Blend) -> Option<Did> {
    let step = blend.facts.volume.as_ref()?.step()?;
    let side = if step > 0.0 { "louder" } else { "quieter" };
    Some(Did {
        at: blend.end,
        words: if step.abs() < 1.0 {
            "Matched".into()
        } else {
            format!("{:.0} dB {side}", step.abs())
        },
        values: vec![Value {
            is: step.abs(),
            sure: STEP,
            heard: STEP,
            less: "levels closer",
            more: "levels further apart",
        }],
    })
}

/// The effects still on the new track as the blend ended.
fn kept(blend: &Blend) -> impl Iterator<Item = &Effect> {
    let all = blend.facts.effects.iter().flatten();
    all.filter(|e| e.after > 0.0)
}

fn effects(blend: &Blend) -> Option<Did> {
    blend.facts.effects.as_ref()?;
    let longest = kept(blend).max_by(|a, b| a.alone.total_cmp(&b.alone));
    let words = match longest {
        Some(e) if e.left_on() => {
            format!("{} on for {} after the blend", e.title(), count(e.after))
        }
        Some(e) => format!("{} off {} after the blend", e.title(), count(e.after)),
        None => "None left on".into(),
    };
    Some(Did {
        at: blend.end,
        words,
        values: vec![Value {
            is: longest.map_or(0.0, |e| e.alone),
            sure: BARS,
            heard: LEFT,
            less: "effects switched off sooner",
            more: "effects left on longer",
        }],
    })
}

/// Bars in words, to the nearest one but never none.
fn count(bars: f64) -> String {
    match bars.round().max(1.0) as u32 {
        1 => "1 bar".into(),
        n => format!("{n} bars"),
    }
}

fn tempos(blend: &Blend) -> Option<Did> {
    let tempo = blend.facts.tempo.as_ref()?;
    let [a, b] = tempo.bpm;
    let own = tempo.stretch[0].abs().max(tempo.stretch[1].abs());
    let mut words = format!("{a:.1} and {b:.1} BPM");
    if own > STRETCH {
        words = format!("{words}, one {:.0}% off its own", own * 100.0);
    }
    Some(Did {
        at: blend.start,
        words,
        values: vec![
            Value {
                // Past this they can't line up, however far it is.
                is: tempo.gap().min(REACH),
                sure: GAP,
                heard: GAP,
                less: "tempos closer",
                more: "tempos further apart",
            },
            Value {
                is: own,
                sure: OWN,
                heard: STRETCH,
                less: "tracks nearer their own tempo",
                more: "tracks further from their own tempo",
            },
        ],
    })
}

fn keys(blend: &Blend) -> Option<Did> {
    let keys = blend.facts.keys.as_ref()?;
    let [a, b] = &keys.keys;
    let clash = if keys.fit { 0.0 } else { keys.melodies };
    let words = match (keys.fit, clash >= 0.5) {
        (true, _) => format!("{a} and {b}, which fit"),
        (_, true) => format!("{a} and {b}, both melodies for {clash:.0} s"),
        (_, false) => format!("{a} and {b}, never both melodies"),
    };
    Some(Did {
        at: if clash >= 0.5 { keys.at } else { blend.start },
        words,
        values: vec![Value {
            is: clash,
            sure: bar(blend),
            heard: MELODIES,
            less: "distant keys clash less",
            more: "distant keys clash longer",
        }],
    })
}

fn length(blend: &Blend) -> Option<Did> {
    let length = blend.end - blend.start;
    Some(Did {
        at: blend.start,
        words: format!("{length:.0} s"),
        values: vec![Value {
            is: length,
            sure: bar(blend),
            heard: 0.0,
            less: "shorter blend",
            more: "longer blend",
        }],
    })
}

/// What changed, in one line. What is only different comes up if nothing got
/// better or worse.
fn summary(judged: &[(Row, &'static str)]) -> String {
    let said = |changes: &[Change]| -> Vec<&str> {
        let rows = judged.iter().filter(|(r, _)| changes.contains(&r.change));
        rows.map(|(_, says)| *says).collect()
    };
    // The length of a blend is always known, and says little.
    let known = |r: &Row| r.measure != Measure::Length && r.change != Change::Unknown;
    if !judged.iter().any(|(r, _)| known(r)) {
        return "Too little could be measured to compare them".into();
    }
    let mut changed = said(&[Change::Better, Change::Worse]);
    let mut rest = String::new();
    if changed.is_empty() {
        changed = said(&[Change::Different]);
        if changed.is_empty() {
            return "About the same".into();
        }
        rest = ", otherwise about the same".into();
    } else if changed.len() > NAMED {
        rest = format!(" and {} more changes", changed.len() - NAMED);
        if changed.len() == NAMED + 1 {
            rest = " and 1 more change".into();
        }
        changed.truncate(NAMED);
    }
    let words = changed.join(", ") + &rest;
    let mut letters = words.chars();
    let first = letters.next().map(|c| c.to_ascii_uppercase());
    first.into_iter().chain(letters).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Bass, Beats, Facts, Keys, Start, Tempo, Volume};

    /// A blend where everything was measured and nothing went wrong.
    fn blend() -> Blend {
        Blend {
            from: "Night Bus".into(),
            to: "Glass Floor".into(),
            sounds: ["b3:1".into(), "b3:2".into()],
            start: 10.0,
            end: 40.0,
            facts: Facts {
                beats: Some(Beats::default()),
                bass: Some(Bass::default()),
                start: Some(Start::default()),
                volume: Some(Volume {
                    before: Some(-10.0),
                    after: Some(-10.0),
                    lowest: -10.0,
                    alike: true,
                    ..Volume::default()
                }),
                tempo: Some(Tempo {
                    bpm: [120.0; 2],
                    stretch: [0.0; 2],
                    fits: true,
                }),
                keys: Some(Keys {
                    keys: ["8A".into(), "9A".into()],
                    fit: true,
                    ..Keys::default()
                }),
                effects: Some(Vec::new()),
            },
            notes: Vec::new(),
        }
    }

    /// The change of one measure, both ways round.
    fn change(measure: Measure, a: &Blend, b: &Blend) -> (Change, Change) {
        let one = |a: &Blend, b: &Blend| {
            let found = compare(std::slice::from_ref(a), std::slice::from_ref(b));
            let mut rows = found.blends[0].rows.iter();
            rows.find(|r| r.measure == measure).unwrap().change
        };
        (one(a, b), one(b, a))
    }

    fn with(change: impl Fn(&mut Facts)) -> Blend {
        let mut blend = blend();
        change(&mut blend.facts);
        blend
    }

    const SAME: (Change, Change) = (Change::Same, Change::Same);
    const WORSE: (Change, Change) = (Change::Worse, Change::Better);

    #[test]
    fn only_what_is_sure_and_can_be_heard_is_a_change() {
        type Set = fn(&mut Facts, f64);
        // A measure, how to set it, and values in it that are the same and
        // that aren't.
        let cases: [(Measure, Set, [f64; 2], [f64; 2]); 7] = [
            (
                Measure::Beats,
                |f, v| f.beats.as_mut().unwrap().average = v,
                [0.030, 0.049],
                [0.030, 0.051],
            ),
            (
                Measure::Basslines,
                |f, v| f.bass.as_mut().unwrap().together = v,
                [4.0, 5.9],
                [4.0, 6.1],
            ),
            (
                Measure::Start,
                // Late or early makes no difference.
                |f, v| f.start.as_mut().unwrap().beats = -v,
                [4.0, 6.0],
                [4.0, 8.0],
            ),
            (
                Measure::Dip,
                |f, v| {
                    let volume = f.volume.as_mut().unwrap();
                    (volume.lowest, volume.faders) = (-10.0 - v, v);
                },
                [0.0, 3.9],
                [0.0, 4.1],
            ),
            (
                Measure::Level,
                |f, v| f.volume.as_mut().unwrap().after = Some(-10.0 - v),
                [2.0, 4.9],
                [2.0, 5.1],
            ),
            (
                Measure::Tempos,
                |f, v| f.tempo.as_mut().unwrap().bpm[1] = v,
                [120.0, 120.5],
                [120.0, 121.0],
            ),
            (
                Measure::Keys,
                |f, v| {
                    let keys = f.keys.as_mut().unwrap();
                    (keys.fit, keys.melodies) = (false, v);
                },
                [0.0, 7.0],
                [4.0, 9.0],
            ),
        ];
        for (measure, set, same, apart) in cases {
            let [a, b] = same.map(|v| with(|f| set(f, v)));
            assert_eq!(change(measure, &a, &b), SAME, "{measure:?} {same:?}");
            let [a, b] = apart.map(|v| with(|f| set(f, v)));
            assert_eq!(change(measure, &a, &b), WORSE, "{measure:?} {apart:?}");
        }
        // The slower the music, the longer a bar.
        let slow = |together| {
            with(|f| {
                f.tempo.as_mut().unwrap().bpm = [80.0; 2];
                f.bass.as_mut().unwrap().together = together;
            })
        };
        assert_eq!(change(Measure::Basslines, &slow(4.0), &slow(6.5)), SAME);
    }

    #[test]
    fn a_longer_blend_is_not_a_better_one() {
        let mut long = blend();
        long.end += 30.0;
        let found = compare(&[blend()], &[long.clone()]);
        let row = &found.blends[0].rows[0];
        assert_eq!(
            (row.measure, row.change),
            (Measure::Length, Change::Different)
        );
        assert_eq!((row.word, &*row.did[1]), ("Longer", "60 s"));
        let summary = &found.blends[0].summary;
        assert_eq!(summary, "Longer blend, otherwise about the same");
        let back = compare(&[long], &[blend()]);
        assert_eq!(back.blends[0].rows[0].word, "Shorter");
    }

    #[test]
    fn what_one_take_misses_is_not_compared() {
        let gone = with(|f| f.beats = None);
        let unknown = (Change::Unknown, Change::Unknown);
        assert_eq!(change(Measure::Beats, &blend(), &gone), unknown);
        let found = compare(&[blend()], &[gone]);
        let retake = &found.blends[0];
        // Last, as it says the least.
        let row = retake.rows.last().unwrap();
        assert_eq!(row.did, ["0 ms apart", "Not measured"]);
        assert_eq!((row.word, row.at), ("Can't compare", [10.0, 10.0]));
        assert_eq!(retake.summary, "About the same");
        assert_eq!(retake.rows.len(), 8);

        // Levels are only alike where the same things play.
        let other = with(|f| f.volume.as_mut().unwrap().alike = false);
        assert_eq!(change(Measure::Level, &blend(), &other), unknown);
        assert_eq!(change(Measure::Dip, &blend(), &other), SAME);

        let nothing = with(|f| *f = Facts::default());
        let found = compare(&[blend()], &[nothing]);
        let summary = &found.blends[0].summary;
        assert_eq!(summary, "Too little could be measured to compare them");
    }

    #[test]
    fn effects_are_only_compared_if_one_was_left_on() {
        let echo = |after| {
            with(|f| {
                f.effects = Some(vec![Effect {
                    name: "echo",
                    on_new: true,
                    after,
                    alone: after,
                    ..Effect::default()
                }]);
            })
        };
        let row = |a: &Blend, b: &Blend| {
            let found = compare(std::slice::from_ref(a), std::slice::from_ref(b));
            let mut rows = found.blends[0].rows.iter();
            rows.find(|r| r.measure == Measure::Effects).cloned()
        };
        assert_eq!(row(&blend(), &blend()), None);
        assert_eq!(row(&blend(), &echo(6.0)), None);
        let unsure = with(|f| f.effects = None);
        assert_eq!(row(&unsure, &unsure), None);

        let better = row(&echo(12.0), &echo(2.0)).unwrap();
        assert_eq!(
            better.did,
            [
                "Echo on for 12 bars after the blend",
                "Echo off 2 bars after the blend"
            ]
        );
        assert_eq!((better.change, better.at), (Change::Better, [40.0; 2]));
        let worse = row(&blend(), &echo(12.0)).unwrap();
        assert_eq!(
            (worse.change, &*worse.did[0]),
            (Change::Worse, "None left on")
        );
        assert_eq!(row(&echo(12.0), &echo(12.9)).unwrap().change, Change::Same);
        let open = row(&unsure, &echo(12.0)).unwrap();
        assert_eq!(
            (open.change, &*open.did[0]),
            (Change::Unknown, "Not measured")
        );
    }

    #[test]
    fn a_tempo_can_be_better_in_one_way_and_worse_in_another() {
        let set = |bpm, stretch| {
            with(|f| {
                let tempo = f.tempo.as_mut().unwrap();
                (tempo.bpm, tempo.stretch) = ([120.0, bpm], [0.0, stretch]);
            })
        };
        let different = (Change::Different, Change::Different);
        let (own, matched) = (set(110.0, 0.0), set(120.0, 0.09));
        assert_eq!(change(Measure::Tempos, &own, &matched), different);
        // Half time counts as the same tempo.
        assert_eq!(change(Measure::Tempos, &set(60.0, 0.0), &blend()), SAME);
    }

    #[test]
    fn a_summary_names_a_few_changes_and_counts_the_rest() {
        let bad = with(|f| {
            f.beats.as_mut().unwrap().average = 0.1;
            f.bass.as_mut().unwrap().together = 20.0;
            f.start.as_mut().unwrap().beats = 12.0;
            f.tempo.as_mut().unwrap().bpm[1] = 124.0;
        });
        let summary = |a: &Blend, b: &Blend| {
            let found = compare(std::slice::from_ref(a), std::slice::from_ref(b));
            found.blends[0].summary.clone()
        };
        assert_eq!(
            summary(&bad, &blend()),
            "Beats closer, basslines overlap less, start nearer the phrase and 1 more change"
        );
        let mixed = with(|f| f.beats.as_mut().unwrap().average = 0.1);
        let other = with(|f| f.bass.as_mut().unwrap().together = 20.0);
        assert_eq!(
            summary(&mixed, &other),
            "Beats closer, basslines overlap longer"
        );
    }

    #[test]
    fn blends_match_by_sound_and_in_order() {
        let at = |start: f64, sounds: [&str; 2]| Blend {
            sounds: sounds.map(String::from),
            start,
            ..blend()
        };
        // Another title for the same sound.
        let mut renamed = at(5.0, ["1", "2"]);
        renamed.from = "Night Bus (Remastered)".into();
        let found = compare(
            &[
                at(1.0, ["1", "2"]),
                at(2.0, ["2", "3"]),
                at(3.0, ["1", "2"]),
            ],
            &[at(4.0, ["2", "1"]), renamed, at(6.0, ["3", "4"])],
        );
        let times: Vec<_> = found.blends.iter().map(|b| b.at).collect();
        assert_eq!(times, [[1.0, 5.0]]);
        assert_eq!(found.blends[0].from, "Night Bus (Remastered)");
        assert_eq!(found.left, [1, 0]);
        // The same titles, but other sounds, or the other way round.
        let other = compare(&[at(1.0, ["1", "2"])], &[at(1.0, ["1", "9"])]);
        assert_eq!(other, Comparison::default());
        let turned = compare(&[at(1.0, ["1", "2"])], &[at(1.0, ["2", "1"])]);
        assert_eq!(turned, Comparison::default());
    }
}
