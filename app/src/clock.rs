//! Times, tempos and beat counts as text.

use std::time::Duration;

/// Minutes and seconds, such as `3:05`. An hour or more reads `1:02:05`.
pub fn minutes(seconds: f64) -> String {
    let s = if seconds.is_finite() {
        seconds.max(0.0) as u64
    } else {
        0
    };
    let (h, m, s) = (s / 3600, s / 60 % 60, s % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// What is left of a track, such as `-1:10`. It reaches zero when the track
/// ends, so it rounds up where [`minutes`] rounds down.
pub fn left(seconds: f64, duration: f64) -> String {
    format!("-{}", minutes((duration - seconds).max(0.0).ceil()))
}

pub fn recorded(time: Duration) -> String {
    minutes(time.as_secs_f64())
}

pub fn bpm(bpm: f64) -> String {
    if bpm.is_finite() && bpm > 0.0 {
        format!("{bpm:.1}")
    } else {
        "-".into()
    }
}

/// How far the tempo is from the track's own, such as `+0.3%`.
pub fn percent(tempo: f64) -> String {
    let p = (tempo - 1.0) * 100.0;
    if p.abs() < 0.05 {
        "0.0%".into()
    } else {
        format!("{p:+.1}%")
    }
}

/// A length in beats, such as `1/2 beat` or `4 beats`.
pub fn beats(beats: f64) -> String {
    const PARTS: [(f64, &str); 5] = [
        (0.0625, "1/16"),
        (0.125, "1/8"),
        (0.25, "1/4"),
        (0.5, "1/2"),
        (0.75, "3/4"),
    ];
    let size = match PARTS.iter().find(|(part, _)| *part == beats) {
        Some((_, name)) => (*name).to_owned(),
        None => ((beats * 100.0).round() / 100.0).to_string(),
    };
    format!("{size} {}", if beats > 1.0 { "beats" } else { "beat" })
}

/// A count with commas, such as `20,000`.
pub fn count(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Bar and beat, such as `33.1`, counting bars of four from the first beat.
/// Before the first beat it is `0.0`.
pub fn bar(beats: &[f64], seconds: f64) -> String {
    // A hair of slack, so that jumping to a beat doesn't show the one before.
    match beats.partition_point(|&b| b <= seconds + 0.002) {
        0 => "0.0".into(),
        n => format!("{}.{}", (n - 1) / 4 + 1, (n - 1) % 4 + 1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_read_like_a_clock() {
        assert_eq!(minutes(0.0), "0:00");
        assert_eq!(minutes(65.99), "1:05");
        assert_eq!(minutes(3725.0), "1:02:05");
        assert_eq!(minutes(-3.0), "0:00");
        assert_eq!(minutes(f64::NAN), "0:00");
        assert_eq!(left(0.0, 372.0), "-6:12");
        assert_eq!(left(371.2, 372.0), "-0:01");
        assert_eq!(left(400.0, 372.0), "-0:00");
        assert_eq!(recorded(Duration::from_millis(75_900)), "1:15");
    }

    #[test]
    fn tempos_and_beats() {
        assert_eq!(bpm(127.96), "128.0");
        assert_eq!(bpm(0.0), "-");
        assert_eq!(percent(1.0), "0.0%");
        assert_eq!(percent(0.9999), "0.0%");
        assert_eq!(percent(1.0312), "+3.1%");
        assert_eq!(percent(0.94), "-6.0%");
        assert_eq!(beats(0.5), "1/2 beat");
        assert_eq!(beats(1.0), "1 beat");
        assert_eq!(beats(16.0), "16 beats");
    }

    #[test]
    fn counts_have_commas() {
        assert_eq!(count(0), "0");
        assert_eq!(count(999), "999");
        assert_eq!(count(1204), "1,204");
        assert_eq!(count(1_020_000), "1,020,000");
    }

    #[test]
    fn bars_count_from_the_first_beat() {
        let beats: Vec<f64> = (0..16).map(|b| 0.2 + f64::from(b) * 0.5).collect();
        assert_eq!(bar(&beats, 0.0), "0.0");
        assert_eq!(bar(&beats, 0.2), "1.1");
        assert_eq!(bar(&beats, 2.19), "1.4");
        assert_eq!(bar(&beats, 2.2), "2.1");
        assert_eq!(bar(&[], 9.0), "0.0");
    }
}
