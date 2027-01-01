//! Made-up mixes with known faults, and some without any.

use std::f64::consts::TAU;
use std::sync::atomic::AtomicBool;

use opendj_engine::analysis::WaveformMaker;
use opendj_engine::track::{Marker, MarkerKind, WAVEFORM_RATE};
use opendj_engine::{Audio, Source, Track};
use segue_coach::{compare, listen, About, Blend, Change, Comparison, Effect, Measure};
use segue_library::{measured_sections, Section};
use segue_mixlog::{write_line, Control::*, Mix};
use segue_player::demo::Script;
use segue_player::{record, OnDeck, Tracks, Walk};

const RATE: u32 = 44_100;
/// Every section of a made-up track, in bars.
const SECTION: usize = 8;

/// What plays in a section: drums, bass and melody.
type Plays = [bool; 3];
const DRUMS: Plays = [true, false, false];
const BASS: Plays = [true, true, false];
const TUNE: Plays = [true, false, true];
const PADS: Plays = [false, false, true];

/// A track with one section after another, starting on its first beat, 0.1
/// seconds in.
fn track(title: &str, bpm: f64, key: &str, level: f64, sections: &[Plays]) -> Track {
    let first = 0.1;
    let beat = 60.0 / bpm;
    let length = (SECTION * 4) as f64 * beat;
    let duration = first + sections.len() as f64 * length;
    let rate = f64::from(RATE);
    let frames: Vec<[f32; 2]> = (0..(duration * rate) as usize)
        .map(|i| {
            let t = i as f64 / rate - first;
            if t < 0.0 {
                return [0.0; 2];
            }
            let [drums, bass, tune] = sections[((t / length) as usize).min(sections.len() - 1)];
            let since = t % beat;
            let sine = |hz: f64| (t * hz * TAU).sin();
            let kick = (-since * 30.0).exp() * (since * 60.0 * TAU).sin();
            // The kick ducks the rest, as it does in most dance music.
            let duck = if drums { (since * 12.0).min(1.0) } else { 1.0 };
            let part = |on: bool, v: f64| if on { v } else { 0.0 };
            let v = part(drums, 0.6 * kick)
                + part(bass, 0.2 * duck * sine(55.0))
                + part(tune, 0.12 * duck * (sine(880.0) + sine(1108.7)));
            [(v * level) as f32; 2]
        })
        .collect();
    let mut maker = WaveformMaker::new(RATE, WAVEFORM_RATE);
    for frame in &frames {
        maker.push(*frame);
    }
    let mut track = Track {
        id: 0,
        artist: "Segue".into(),
        title: title.into(),
        album: String::new(),
        genre: String::new(),
        rating: 0,
        bpm,
        key: key.into(),
        duration,
        first_beat: first,
        grid: Default::default(),
        source: Source::Synth { seed: 1 },
        waveform: maker.finish().into(),
        audio: Some(Audio::from_frames(RATE, frames).into()),
        cover: None,
        info: Default::default(),
    };
    track.info.markers = (0..sections.len())
        .map(|n| Marker {
            kind: MarkerKind::Phrase,
            seconds: first + n as f64 * length,
            end: Some(first + (n + 1) as f64 * length),
            name: "Drop".into(),
            color: None,
            detected: true,
        })
        .collect();
    track
}

struct Crate {
    tracks: Tracks,
    ids: Vec<String>,
}

fn pack(tracks: Vec<Track>) -> Crate {
    let mut all = Tracks::default();
    let ids = tracks.into_iter().map(|t| all.add(t).unwrap()).collect();
    Crate { tracks: all, ids }
}

/// Two tracks at 120 BPM, where a bar lasts two seconds and a section 16. The
/// first has bass until its fourth section.
fn pair() -> Crate {
    pack(vec![
        track(
            "Night Bus",
            120.0,
            "8A",
            1.0,
            &[BASS, BASS, BASS, DRUMS, DRUMS],
        ),
        track(
            "Glass Floor",
            120.0,
            "9A",
            1.0,
            &[DRUMS, BASS, BASS, BASS, BASS],
        ),
    ])
}

/// Plays a script and saves it, all but the first half second.
fn play(tracks: &Tracks, script: Script, to: f64) -> (Mix, u64, u64) {
    let (header, mut hands, mut live, mut recorded) = record(RATE, tracks.clone()).unwrap();
    let mut saved = Vec::new();
    write_line(&mut saved, &header).unwrap();
    let mut out = [0.0; 882];
    let mut script = script.finish().into_iter().peekable();
    for part in 0..(to * 100.0) as u32 {
        while let Some((_, action)) = script.next_if(|(at, _)| *at <= f64::from(part) / 100.0) {
            hands.send(action).unwrap();
        }
        live.render(&mut out);
        recorded.write(&mut saved).unwrap();
    }
    assert_eq!(recorded.refused(), 0, "{:?}", recorded.last_refused());
    let frames = |s: f64| (s * f64::from(RATE)) as u64;
    let mix = Mix::read(saved.as_slice()).unwrap();
    // Not on an engine step, as real ones aren't.
    (mix, frames(0.5) + 17, frames(to) - 5)
}

/// Sections that nobody has corrected.
fn measured(on: &OnDeck) -> Result<Vec<Section>, String> {
    Ok(measured_sections(&on.track))
}

fn hear(from: &Crate, script: Script, to: f64) -> Vec<Blend> {
    let (mix, start, end) = play(&from.tracks, script, to);
    let stop = AtomicBool::new(false);
    listen(&mix, start, end, &from.tracks, measured, &stop).unwrap()
}

fn only(mut blends: Vec<Blend>) -> Blend {
    assert_eq!(blends.len(), 1, "{blends:#?}");
    blends.remove(0)
}

/// The first track from 24 seconds before its bass goes, on deck 1. The bass
/// goes 24 seconds in, and that is where its fourth section starts.
fn first(ids: &[String]) -> Script {
    let mut s = Script::default();
    s.load(0.0, 1, &ids[0]);
    s.load(0.0, 2, &ids[1]);
    s.shared(0.01, Crossfader, 0.5);
    s.deck(0.02, 1, Seek, 24.1);
    s.deck(0.02, 2, Seek, 0.1);
    s.deck(0.02, 2, Volume, 0.0);
    s.deck(0.1, 1, Play, 1.0);
    s
}

/// Where the first track is `seconds` past its 24.1 in the script above.
const AT: f64 = 0.1;

/// The second comes up over four bars, and the first goes down over four more.
fn fades(s: &mut Script, from: f64) {
    s.sweep(Some(2), Volume, (from, from + 8.0), (0.0, 1.0));
    s.sweep(Some(1), Volume, (from + 8.0, from + 16.0), (1.0, 0.0));
}

fn about(blend: &Blend) -> Vec<About> {
    blend.notes.iter().map(|n| n.about).collect()
}

fn told(blend: &Blend) -> Vec<&str> {
    blend.notes.iter().map(|n| n.what.as_str()).collect()
}

#[test]
fn a_clean_blend_gets_no_notes() {
    let c = pair();
    let mut s = first(&c.ids);
    s.deck(AT + 24.0, 2, Play, 1.0);
    fades(&mut s, AT + 24.1);
    let blend = only(hear(&c, s, 46.0));
    assert_eq!(blend.notes, [], "{blend:#?}");
    assert_eq!((&*blend.from, &*blend.to), ("Night Bus", "Glass Floor"));
    // The mix starts half a second into the script. Faders are heard from a
    // little way up.
    assert!((blend.start - 24.5).abs() < 1.0, "{}", blend.start);
    assert!((blend.end - 39.0).abs() < 1.0, "{}", blend.end);
    // And that is because everything was measured, not because nothing was.
    assert!(blend.facts.checked().iter().all(|c| c.1), "{blend:#?}");
    let beats = blend.facts.beats.unwrap();
    assert!(beats.usual.abs() < 0.012, "{beats:?}");
    assert!(blend.facts.tempo.unwrap().fits);
    assert!(blend.facts.keys.unwrap().fit);
}

#[test]
fn beats_that_are_off_are_measured() {
    let c = pair();
    // The faders are up from the start, and the blend lasts eight seconds.
    let late = |late: f64, more: &dyn Fn(&mut Script)| {
        let mut s = first(&c.ids);
        s.deck(0.03, 2, Volume, 1.0);
        s.deck(0.03, 2, Seek, 0.6 - late);
        s.deck(AT + 24.5, 2, Play, 1.0);
        s.deck(AT + 32.5, 1, Play, 0.0);
        more(&mut s);
        only(hear(&c, s, 36.0))
    };
    for by in [0.040, -0.030, 0.120] {
        let blend = late(by, &|_| {});
        let beats = blend.facts.beats.clone().unwrap();
        // Early is above 0.
        assert!((beats.usual + by).abs() < 0.008, "{by}: {beats:?}");
        assert!((beats.apart - 8.0).abs() < 0.3, "{by}: {beats:?}");
        assert!((beats.last - beats.first).abs() < 0.001, "{by}: {beats:?}");
        assert_eq!(about(&blend), [About::Beats], "{blend:#?}");
        let (side, way) = if by > 0.0 {
            ("behind", "forward")
        } else {
            ("ahead of", "back")
        };
        assert!(
            told(&blend)[0].contains(&format!("{side} the old one for 8 s")),
            "{blend:#?}"
        );
        assert!(blend.notes[0].hint.contains(way), "{blend:#?}");
        assert!((blend.notes[0].at - 24.1).abs() < 0.5, "{blend:#?}");
    }
    // Too little to hear.
    assert_eq!(late(0.008, &|_| {}).notes, []);

    // A tempo 1% higher gains 80 ms in eight seconds.
    let drift = late(0.0, &|s| s.deck(0.04, 2, Tempo, 1.01));
    let beats = drift.facts.beats.clone().unwrap();
    assert!(
        (beats.last - beats.first - 0.075).abs() < 0.010,
        "{beats:?}"
    );
    assert!(
        told(&drift)[0].starts_with("The beats slid from "),
        "{drift:#?}"
    );
    assert!(
        told(&drift)[0].ends_with(" ms apart, at 120.0 and 121.2 BPM"),
        "{drift:#?}"
    );

    // The same, to catch up.
    let caught = late(0.090, &|s| {
        s.deck(0.04, 2, Tempo, 1.02);
        s.deck(AT + 24.5 + 4.5, 2, Tempo, 1.0);
    });
    assert!(
        told(&caught)[0].ends_with("until you lined them up"),
        "{caught:#?}"
    );
}

#[test]
fn two_basslines_are_timed() {
    let c = pair();
    // The second starts from its bass, 16 seconds before the first's goes.
    let swap = |more: &dyn Fn(&mut Script)| {
        let mut s = first(&c.ids);
        s.deck(0.03, 2, Volume, 1.0);
        s.deck(0.03, 2, Seek, 16.1);
        s.deck(AT + 8.0, 2, Play, 1.0);
        s.deck(AT + 26.0, 1, Play, 0.0);
        more(&mut s);
        only(hear(&c, s, 29.0))
    };
    let clash = swap(&|_| {});
    let bass = clash.facts.bass.clone().unwrap();
    assert!((bass.longest - 16.0).abs() < 0.4, "{bass:?}");
    assert_eq!(told(&clash), ["Both basslines played together for 16 s"]);
    assert!((clash.notes[0].at - 7.6).abs() < 0.3, "{clash:#?}");

    // Its low knob stays down for the first ten seconds.
    let later = swap(&|s| {
        s.deck(0.04, 2, EqLow, 0.0);
        s.deck(AT + 18.0, 2, EqLow, 0.5);
    });
    let bass = later.facts.bass.unwrap();
    assert!((bass.longest - 6.0).abs() < 0.4, "{bass:?}");
    assert!((bass.at - 17.6).abs() < 0.3, "{bass:?}");

    // Swapped, with half a second of both.
    let swapped = swap(&|s| {
        s.deck(0.04, 2, EqLow, 0.0);
        s.deck(AT + 16.0, 2, EqLow, 0.5);
        s.deck(AT + 16.5, 1, EqLow, 0.0);
    });
    assert_eq!(swapped.notes, [], "{swapped:#?}");
    assert!((swapped.facts.bass.unwrap().together - 0.5).abs() < 0.2);
}

#[test]
fn a_start_off_the_phrase_is_counted_in_bars() {
    let c = pair();
    // Phrases of the first begin at 8 and 24 seconds.
    let start = |at: f64, from: f64| {
        let mut s = first(&c.ids);
        s.deck(0.03, 2, Volume, 1.0);
        s.deck(0.03, 2, EqLow, 0.0);
        s.deck(0.03, 2, Seek, from);
        s.deck(AT + at, 2, Play, 1.0);
        s.deck(AT + at + 6.0, 1, Play, 0.0);
        only(hear(&c, s, at + 9.0))
    };
    let late = start(14.0, 0.1);
    assert_eq!(late.facts.start.as_ref().unwrap().bars, 3);
    assert_eq!(
        told(&late),
        ["The new track started 3 bars after a phrase began"]
    );
    assert_eq!(
        late.notes[0].hint,
        "Start it 3 bars earlier, as the phrase begins"
    );
    assert!((late.notes[0].at - 13.6).abs() < 0.2, "{late:#?}");
    let early = start(20.0, 0.1);
    assert_eq!(
        told(&early),
        ["The new track started 2 bars before a phrase began"]
    );
    // Two bars before the end of its own phrase fits there.
    assert_eq!(start(20.0, 12.1).notes, []);
    // And here it is one bar out.
    let apart = start(18.0, 12.1);
    assert_eq!(
        told(&apart),
        ["The phrases of the two tracks fell 1 bar apart"]
    );
    assert_eq!(apart.notes[0].hint, "Start the new track 1 bar later");
}

#[test]
fn a_dip_and_a_change_of_level_are_heard() {
    // Drums only, so that nothing but the faders changes the level.
    let make = |level| {
        pack(vec![
            track("Night Bus", 120.0, "8A", 1.0, &[DRUMS; 4]),
            track("Glass Floor", 120.0, "8A", level, &[DRUMS; 4]),
        ])
    };
    let blend = |c: &Crate, dip: bool| {
        let mut s = first(&c.ids);
        s.deck(AT + 8.0, 2, Play, 1.0);
        if dip {
            s.sweep(Some(1), Volume, (10.0, 13.0), (1.0, 0.1));
            s.sweep(Some(2), Volume, (10.0, 11.0), (0.0, 0.1));
            s.sweep(Some(2), Volume, (16.0, 18.0), (0.1, 1.0));
        } else {
            s.sweep(Some(2), Volume, (10.0, 14.0), (0.0, 1.0));
        }
        s.sweep(
            Some(1),
            Volume,
            (18.0, 20.0),
            (if dip { 0.1 } else { 1.0 }, 0.0),
        );
        only(hear(c, s, 28.0))
    };
    let c = make(1.0);
    // Two faders at a tenth are 17 dB down.
    let dip = blend(&c, true);
    let volume = dip.facts.volume.clone().unwrap();
    assert!((volume.faders - 17.0).abs() < 1.0, "{volume:?}");
    assert_eq!(about(&dip), [About::Volume]);
    assert!(
        told(&dip)[0].starts_with("The volume dropped by 1"),
        "{dip:#?}"
    );
    assert!((12.0..16.0).contains(&dip.notes[0].at), "{dip:#?}");
    assert_eq!(blend(&c, false).notes, []);

    let quiet = blend(&make(0.5), false);
    assert_eq!(
        told(&quiet),
        ["The new track was 6 dB quieter than the old one"]
    );
    assert!(quiet.notes[0].hint.contains("trim up"), "{quiet:#?}");
}

/// Tracks that sound just the same count as one, so these don't.
fn level(title: &str) -> f64 {
    if title == "A" {
        1.0
    } else {
        0.98
    }
}

/// Both faders up, from 8 seconds in, for this long.
fn both(tracks: Vec<Track>, seconds: f64) -> Blend {
    let c = pack(tracks);
    let mut s = first(&c.ids);
    s.deck(0.03, 2, Volume, 1.0);
    s.deck(AT + 8.0, 2, Play, 1.0);
    s.deck(AT + 8.0 + seconds, 1, Play, 0.0);
    only(hear(&c, s, 11.0 + seconds))
}

#[test]
fn keys_and_tempos_that_do_not_fit_are_named() {
    let song = |title, bpm, key, plays| track(title, bpm, key, level(title), &[plays; 5]);
    let tunes = both(
        vec![song("A", 120.0, "8A", TUNE), song("B", 120.0, "3B", TUNE)],
        12.0,
    );
    assert_eq!(
        told(&tunes),
        ["Both melodies played for 12 s in distant keys, 8A and 3B"]
    );
    // Without a melody on one of them it doesn't matter.
    let drums = both(
        vec![song("A", 120.0, "8A", TUNE), song("B", 120.0, "3B", DRUMS)],
        12.0,
    );
    assert_eq!(drums.notes, [], "{drums:#?}");

    let far = both(
        vec![song("A", 100.0, "", DRUMS), song("B", 147.0, "", DRUMS)],
        6.0,
    );
    assert_eq!(
        told(&far),
        ["The tracks played at 100 and 147 BPM, too far apart to line up"]
    );
    assert_eq!((far.facts.beats, far.facts.start), (None, None));
    // Every beat of the slower one falls on every other of the faster.
    let half = both(
        vec![song("A", 120.0, "", DRUMS), song("B", 60.0, "", DRUMS)],
        14.0,
    );
    assert!(half.facts.tempo.as_ref().unwrap().fits);
    assert!(
        half.facts.beats.as_ref().unwrap().usual.abs() < 0.012,
        "{half:#?}"
    );
}

#[test]
fn what_is_not_sure_is_not_said() {
    let song = |title| track(title, 120.0, "8A", level(title), &[DRUMS; 5]);
    // No beats were found.
    let mut none = song("B");
    none.bpm = 0.0;
    let blend = both(vec![song("A"), none], 9.0);
    assert_eq!(blend.notes, []);
    let missing = |b: &Blend| -> Vec<&str> {
        b.facts
            .checked()
            .iter()
            .filter(|c| !c.1)
            .map(|c| c.0)
            .collect()
    };
    assert_eq!(missing(&blend), ["beats", "basslines", "start"]);

    // The analysis put them where the sound has none.
    let mut wrong = song("B");
    wrong.first_beat += 0.040;
    let blend = both(vec![song("A"), wrong], 9.0);
    assert_eq!(blend.facts.beats, None);
    assert_eq!(blend.notes, []);

    // Nothing hits on them.
    let pads = track("B", 120.0, "8A", 1.0, &[PADS; 5]);
    let blend = both(vec![song("A"), pads], 9.0);
    assert_eq!(blend.facts.beats, None);
    assert_eq!(blend.notes, []);

    // Half a beat out, with hats that fall on what it takes for beats.
    let mut half = song("B");
    drawn(&mut half, |t, bin| {
        let since = (t - 0.1 + 0.25).rem_euclid(0.5);
        if since < 0.03 {
            bin[2] = 200;
            bin[3] = bin[3].max(200);
        }
    });
    let hats = both(vec![half.clone(), half.clone()], 9.0);
    assert!(hats.facts.beats.is_some());
    half.first_beat += 0.25;
    let blend = both(vec![song("A"), half], 9.0);
    assert_eq!(blend.facts.beats, None);
}

/// In a loud track the kick barely stands out from what is around it.
#[test]
fn beats_are_found_in_loud_tracks() {
    let loud = |title, off: f64| {
        let mut track = track(title, 120.0, "8A", level(title), &[DRUMS; 5]);
        drawn(&mut track, |_, bin| {
            for peak in &mut bin[..4] {
                *peak = 180 + *peak / 5;
            }
        });
        track.first_beat += off;
        track
    };
    let blend = both(vec![loud("A", 0.0), loud("B", 0.0)], 9.0);
    let beats = blend.facts.beats.expect("clear beats");
    assert!(beats.usual.abs() < 0.012, "{beats:?}");
    // It still takes hits that are where the beats are said to be.
    let blend = both(vec![loud("A", 0.0), loud("B", 0.04)], 9.0);
    assert_eq!(blend.facts.beats, None);
}

/// Changes what a track's waveform shows, slice by slice.
fn drawn(track: &mut Track, change: impl Fn(f64, &mut [u8])) {
    let mut wave = (*track.waveform).clone();
    for (i, bin) in wave.levels[0].iter_mut().enumerate() {
        change(i as f64 / wave.bins_per_second, bin);
    }
    track.waveform = wave.into();
}

#[test]
fn only_two_decks_heard_together_are_a_blend() {
    let c = pair();
    let mut s = first(&c.ids);
    s.deck(3.0, 2, Play, 1.0);
    // Unheard, then cut in with a moment of both.
    s.deck(6.0, 2, Volume, 1.0);
    s.deck(6.5, 1, Play, 0.0);
    let (mix, start, end) = play(&c.tracks, s, 8.0);
    let go = |stop| {
        listen(
            &mix,
            start,
            end,
            &c.tracks,
            measured,
            &AtomicBool::new(stop),
        )
    };
    assert_eq!(go(false).unwrap(), []);
    assert_eq!(go(true).unwrap_err(), "Stopped");
}

/// The beats are worked out from where the decks say they are. This is what
/// that rests on: with key lock or without, a beat sounds when it is said to.
#[test]
fn decks_are_heard_where_they_say_they_are() {
    let c = pair();
    let lag = |key_lock: f64, tempo: f64| {
        let mut s = Script::default();
        s.load(0.0, 1, &c.ids[0]);
        s.shared(0.01, Crossfader, 0.0);
        s.deck(0.01, 1, KeyLock, key_lock);
        s.deck(0.01, 1, Tempo, tempo);
        s.deck(0.02, 1, Seek, 48.1);
        s.deck(0.05, 1, Play, 1.0);
        let (mix, _, end) = play(&c.tracks, s, 9.0);
        let mut walk = Walk::new(&mix, &c.tracks, 44_100, end).unwrap();
        let (mut lags, mut due, mut loud, mut quiet) = (Vec::new(), None, false, 0.0f32);
        while let Some(m) = walk.next(&AtomicBool::new(false)).unwrap() {
            let at = m.frame as f64 / f64::from(RATE);
            let beat = (m.decks[0].seconds - 0.1) * 2.0;
            // When the beat falls inside this step or the last.
            let since = beat.rem_euclid(1.0) * 0.5 / tempo;
            if since < 64.0 / 44_100.0 {
                due = Some(at - since);
            }
            let peak = m.sound.iter().fold(0.0f32, |a, v| a.max(v.abs()));
            if peak > 0.15 && !loud {
                if let Some(due) = due {
                    lags.push(at - due);
                }
            }
            quiet = if peak < 0.05 { quiet + 1.0 } else { 0.0 };
            loud = peak > 0.15 || loud && quiet < 40.0;
        }
        lags.sort_by(f64::total_cmp);
        lags[lags.len() / 2]
    };
    let plain = lag(0.0, 1.0);
    for (key_lock, tempo) in [(0.0, 1.04), (1.0, 1.0), (1.0, 1.04), (1.0, 0.95)] {
        let this = lag(key_lock, tempo);
        assert!(
            (this - plain).abs() < 0.008,
            "{key_lock} {tempo}: {this} {plain}"
        );
    }
}

/// When the blend below is over: the old track's fader is down. In seconds of
/// the script.
const OVER: f64 = AT + 40.1;

/// A clean blend with half a minute of the second track after it, and an echo
/// on that track ready to be switched on.
fn with_effects(to: f64, more: impl Fn(&mut Script)) -> Blend {
    let c = pair();
    let mut s = first(&c.ids);
    s.effect(0.03, "echo");
    s.shared(0.03, FxDeck, 2.0);
    s.shared(0.03, FxBeats, 0.5);
    s.shared(0.03, FxDepth, 0.6);
    s.deck(AT + 24.0, 2, Play, 1.0);
    fades(&mut s, AT + 24.1);
    more(&mut s);
    only(hear(&c, s, to))
}

/// The only effect that was heard.
fn effect(blend: &Blend) -> &Effect {
    let all = blend.facts.effects.as_ref().expect("measured");
    assert_eq!(all.len(), 1, "{all:?}");
    &all[0]
}

#[test]
fn an_echo_that_stays_on_gets_a_note() {
    let left = with_effects(66.0, |s| s.shared(36.0, FxOn, 1.0));
    assert_eq!(about(&left), [About::Effects], "{left:#?}");
    let note = &left.notes[0];
    assert_eq!(
        note.what,
        "Echo stayed on the new track for 13 bars after the blend"
    );
    // As the old track goes, which is where to switch it off.
    assert_eq!(note.at, left.end);
    assert!((note.at - (OVER - 0.5)).abs() < 1.0, "{note:?}");
    let echo = effect(&left);
    assert!(echo.on_new && (echo.during - 3.7).abs() < 0.6, "{echo:?}");

    // The same, but off again two bars later.
    let off = with_effects(66.0, |s| {
        s.shared(36.0, FxOn, 1.0);
        s.shared(OVER + 4.0, FxOn, 0.0);
    });
    assert_eq!(off.notes, [], "{off:#?}");
    assert!((effect(&off).after - 2.0).abs() < 0.5, "{off:#?}");
}

#[test]
fn an_echo_used_on_purpose_gets_no_note() {
    // Off before the end.
    let during = with_effects(66.0, |s| {
        s.shared(30.0, FxOn, 1.0);
        s.shared(36.0, FxOn, 0.0);
    });
    assert_eq!(during.notes, [], "{during:#?}");
    let echo = effect(&during);
    assert!((echo.during - 6.0).abs() < 0.2, "{echo:?}");
    assert_eq!(echo.after, 0.0);
    // Held for a phrase, and off as the next one begins.
    let phrase = with_effects(66.0, |s| {
        s.shared(36.0, FxOn, 1.0);
        s.shared(OVER + 15.9, FxOn, 0.0);
    });
    assert_eq!(phrase.notes, [], "{phrase:#?}");
    assert!(effect(&phrase).after > 7.0, "{phrase:#?}");
    // Used again later, on purpose.
    let again = with_effects(66.0, |s| s.shared(OVER + 2.0, FxOn, 1.0));
    assert_eq!(again.notes, []);
    assert_eq!(again.facts.effects, Some(Vec::new()));
}

#[test]
fn a_filter_that_stays_turned_gets_a_note() {
    let turned = |to: f64| with_effects(66.0, move |s| s.deck(26.0, 2, Filter, to));
    for (to, missing) in [(0.7, "bass away"), (0.3, "highs away")] {
        let blend = turned(to);
        assert_eq!(
            told(&blend),
            ["The new track stayed filtered for 13 bars after the blend"]
        );
        assert_eq!(blend.notes[0].at, blend.end);
        assert!(blend.notes[0].help.why.contains(missing), "{blend:#?}");
    }
}

#[test]
fn a_centred_filter_gets_no_note() {
    for to in [0.5, 0.45, 0.55] {
        let blend = with_effects(66.0, |s| s.deck(26.0, 2, Filter, to));
        assert_eq!(blend.notes, [], "{to}");
        assert_eq!(blend.facts.effects, Some(Vec::new()), "{to}");
    }
}

#[test]
fn a_filter_with_a_hand_on_it_gets_no_note() {
    // Opened slowly over twelve bars: a hand was on it all the time.
    let opened = with_effects(66.0, |s| {
        s.deck(26.0, 2, Filter, 0.9);
        s.sweep(Some(2), Filter, (OVER, OVER + 24.0), (0.9, 0.62));
        s.deck(OVER + 24.1, 2, Filter, 0.5);
    });
    assert_eq!(opened.notes, [], "{opened:#?}");
    assert!(effect(&opened).after > 10.0, "{opened:#?}");
}

#[test]
fn effects_nobody_hears_are_left_out() {
    type Set = fn(&mut Script);
    let quiet: [(&str, Set); 3] = [
        ("no depth", |s| s.shared(0.04, FxDepth, 0.0)),
        ("the deck that went", |s| s.shared(OVER - 1.0, FxDeck, 1.0)),
        ("no effect", |s| s.shared(36.1, FxOn, 0.0)),
    ];
    for (what, set) in quiet {
        let blend = with_effects(66.0, |s| {
            s.shared(36.0, FxOn, 1.0);
            set(s);
        });
        assert_eq!(blend.notes, [], "{what}: {blend:#?}");
        let all = blend.facts.effects.as_ref().expect(what);
        assert!(all.iter().all(|e| e.after < 0.5), "{what}: {all:?}");
    }
    // On the old track until the end, and still switched on after it.
    let old = with_effects(66.0, |s| {
        s.shared(0.04, FxDeck, 1.0);
        s.shared(30.0, FxOn, 1.0);
        s.deck(30.0, 1, Filter, 0.8);
    });
    assert_eq!(old.notes, [], "{old:#?}");
    let all = old.facts.effects.unwrap();
    let names: Vec<_> = all.iter().map(|e| (e.name, e.on_new, e.after)).collect();
    assert_eq!(names, [("echo", false, 0.0), ("filter", false, 0.0)]);
}

#[test]
fn effects_are_told_from_what_they_do_to_the_sound() {
    // A roll doesn't follow the depth knob.
    let roll = with_effects(66.0, |s| {
        s.effect(0.04, "roll");
        s.shared(0.04, FxDepth, 0.0);
        s.shared(36.0, FxOn, 1.0);
    });
    assert_eq!(about(&roll), [About::Effects], "{roll:#?}");
    // A chopped track is quieter, and its trim has nothing to do with that.
    let trans = with_effects(66.0, |s| {
        s.effect(0.04, "trans");
        s.shared(0.04, FxDepth, 1.0);
        s.shared(36.0, FxOn, 1.0);
    });
    assert_eq!(about(&trans), [About::Effects], "{trans:#?}");
}

#[test]
fn too_little_music_after_a_blend_says_nothing_about_effects() {
    // Four bars, and an echo that is still on.
    let short = with_effects(OVER + 8.0, |s| s.shared(36.0, FxOn, 1.0));
    assert_eq!(short.notes, [], "{short:#?}");
    assert_eq!(short.facts.effects, None);
    assert!(short.facts.checked().contains(&("effects", false)));
}

#[test]
fn an_effect_in_doubt_does_not_hide_a_sure_one() {
    // A filter that was touched late leaves too little to tell.
    let late = |echo: f64| {
        with_effects(66.0, move |s| {
            s.shared(36.0, FxOn, echo);
            s.deck(36.0, 2, Filter, 0.8);
            s.deck(OVER + 12.0, 2, Filter, 0.7);
        })
    };
    assert_eq!(late(0.0).facts.effects, None);
    let echo = late(1.0);
    assert_eq!(about(&echo), [About::Effects], "{echo:#?}");
    assert!(told(&echo)[0].starts_with("Echo stayed on"), "{echo:#?}");
}

#[test]
fn without_effects_there_is_nothing_to_wait_for() {
    let none = with_effects(OVER + 1.0, |_| {});
    assert_eq!(none.facts.effects, Some(Vec::new()));
}

#[test]
fn an_echo_switched_off_sooner_is_better() {
    let take = |off: f64| {
        let blend = with_effects(66.0, |s| {
            s.shared(36.0, FxOn, 1.0);
            s.shared(off, FxOn, 0.0);
        });
        vec![blend]
    };
    let found = compare(&take(OVER + 22.0), &take(OVER + 4.0));
    // How loud the track is by itself can't be told with an echo on it.
    let level = (Measure::Level, Change::Unknown);
    let better = (Measure::Effects, Change::Better);
    assert_eq!(changes(&found), [better, level]);
    assert_eq!(found.blends[0].summary, "Effects switched off sooner");
    let row = &found.blends[0].rows[0];
    assert_eq!(row.did[1], "Echo off 2 bars after the blend");
}

/// How each measure changed in the only blend two takes share.
fn changes(found: &Comparison) -> Vec<(Measure, Change)> {
    assert_eq!(found.blends.len(), 1, "{found:#?}");
    let rows = found.blends[0].rows.iter();
    rows.map(|r| (r.measure, r.change))
        .filter(|r| r.1 != Change::Same)
        .collect()
}

/// A take of the first pair: the second starts from its bass, `late` seconds
/// off the beat, and its low knob comes up at `swap` seconds.
fn take(c: &Crate, late: f64, swap: f64) -> Vec<Blend> {
    let mut s = first(&c.ids);
    s.deck(0.03, 2, Volume, 1.0);
    s.deck(0.03, 2, Seek, 16.1 - late);
    s.deck(0.04, 2, EqLow, 0.0);
    s.deck(AT + 8.0, 2, Play, 1.0);
    s.deck(AT + swap, 2, EqLow, 0.5);
    s.deck(AT + 26.0, 1, Play, 0.0);
    hear(c, s, 29.0)
}

#[test]
fn a_second_take_is_compared_with_the_first() {
    let c = pair();
    // Both basslines for 6 seconds, then for 14.
    let (older, newer) = (take(&c, 0.060, 18.0), take(&c, 0.0, 10.0));
    let found = compare(&older, &newer);
    let better = (Measure::Beats, Change::Better);
    let worse = (Measure::Basslines, Change::Worse);
    assert_eq!(changes(&found), [better, worse], "{found:#?}");
    let blend = &found.blends[0];
    assert_eq!(blend.summary, "Beats closer, basslines overlap longer");
    let [beats, bass] = [&blend.rows[0], &blend.rows[1]];
    let was: u32 = beats.did[0].split(' ').next().unwrap().parse().unwrap();
    assert!((52..=68).contains(&was), "{beats:?}");
    assert_eq!(bass.did, ["Overlapped for 6 s", "Overlapped for 14 s"]);
    assert!((bass.at[0] - 17.6).abs() < 0.3, "{bass:?}");
    assert!((bass.at[1] - 9.6).abs() < 0.3, "{bass:?}");
    // And the other way round.
    let back = compare(&newer, &older);
    assert_eq!(
        back.blends[0].summary,
        "Beats further apart, basslines overlap less"
    );

    // The same moves again change nothing.
    let same = compare(&older, &take(&c, 0.060, 18.0));
    assert_eq!(changes(&same), []);
    assert_eq!(same.blends[0].summary, "About the same");
    // Nor do ones that are too near to tell apart, though they do differ.
    let near = compare(&older, &take(&c, 0.050, 17.0));
    assert_eq!(changes(&near), []);
    assert_ne!(near.blends[0].rows, same.blends[0].rows);
}

#[test]
fn a_dip_that_was_fixed_is_better() {
    let c = pack(vec![
        track("Night Bus", 120.0, "8A", 1.0, &[DRUMS; 4]),
        track("Glass Floor", 120.0, "8A", 0.98, &[DRUMS; 4]),
    ]);
    let take = |low: f64| {
        let mut s = first(&c.ids);
        s.deck(AT + 8.0, 2, Play, 1.0);
        s.sweep(Some(1), Volume, (10.0, 13.0), (1.0, low));
        s.sweep(Some(2), Volume, (10.0, 11.0), (0.0, low));
        s.sweep(Some(2), Volume, (16.0, 18.0), (low, 1.0));
        s.sweep(Some(1), Volume, (18.0, 20.0), (low, 0.0));
        hear(&c, s, 28.0)
    };
    let found = compare(&take(0.15), &take(0.7));
    assert_eq!(
        changes(&found),
        [(Measure::Dip, Change::Better)],
        "{found:#?}"
    );
    assert_eq!(found.blends[0].summary, "Smaller volume dip");
}

#[test]
fn what_one_take_has_no_measure_of_is_left_open() {
    let c = pair();
    // Far too fast for its beats to line up with anything.
    let mut s = first(&c.ids);
    s.deck(0.03, 2, Volume, 1.0);
    s.deck(0.03, 2, Tempo, 1.2);
    s.deck(AT + 24.0, 2, Play, 1.0);
    s.deck(AT + 32.0, 1, Play, 0.0);
    let far = hear(&c, s, 35.0);
    let found = compare(&far, &take(&c, 0.0, 26.0));
    let open: Vec<_> = changes(&found)
        .into_iter()
        .filter(|c| c.1 == Change::Unknown)
        .map(|c| c.0)
        .collect();
    assert!(open.contains(&Measure::Beats), "{found:#?}");
    assert!(open.contains(&Measure::Start), "{found:#?}");
    assert!(changes(&found).contains(&(Measure::Tempos, Change::Better)));
}

#[test]
fn takes_without_a_blend_in_common_have_nothing_to_compare() {
    let one = pair();
    // The same titles, but the second sounds different.
    let other = pack(vec![
        track(
            "Night Bus",
            120.0,
            "8A",
            1.0,
            &[BASS, BASS, BASS, DRUMS, DRUMS],
        ),
        track(
            "Glass Floor",
            120.0,
            "9A",
            0.9,
            &[DRUMS, BASS, BASS, BASS, BASS],
        ),
    ]);
    let (a, b) = (take(&one, 0.0, 18.0), take(&other, 0.0, 18.0));
    assert_eq!((a.len(), b.len()), (1, 1));
    assert_eq!(compare(&a, &b), Comparison::default());
    // Another name for the same sound is no other track.
    let mut renamed = track(
        "Night Bus 2",
        120.0,
        "8A",
        1.0,
        &[BASS, BASS, BASS, DRUMS, DRUMS],
    );
    renamed.artist = "Somebody".into();
    let mut c = pair();
    c.ids[0] = c.tracks.add(renamed).unwrap();
    let c = take(&c, 0.0, 18.0);
    assert_eq!(c[0].from, "Night Bus 2");
    assert_eq!(compare(&a, &c).blends.len(), 1);
}
