//! Draws waveforms.
//!
//! The scrolling waveform is cut into tiles, like a map. A tile is drawn once,
//! as it comes into view, and then only moved, so scrolling costs next to
//! nothing. Everything here is in the screen's own pixels: a tile that lands
//! between two of them would shimmer.

use std::ops::RangeInclusive;

use slint::{Rgba8Pixel, SharedPixelBuffer};

use crate::screen::TrackInfo;

pub type Pixels = SharedPixelBuffer<Rgba8Pixel>;

type Rgb = [u8; 3];

/// The colours of a waveform: bass, middle and treble.
#[derive(Clone, Copy)]
struct Look([Rgb; 3]);

const DECKS: [Look; 2] = [
    Look([[0x4c, 0xb8, 0x7e], [0x84, 0xe9, 0xb0], [0xe4, 0xff, 0xf0]]),
    Look([[0x8f, 0x9b, 0x97], [0xcf, 0xd8, 0xd5], [0xff, 0xff, 0xff]]),
];
const PLAYED: Look = Look([[0x3a, 0x43, 0x41], [0x4b, 0x55, 0x53], [0x63, 0x6e, 0x6b]]);

const BEAT: Rgb = [0x5c, 0x68, 0x65];
const DOWNBEAT: Rgb = [0xdf, 0xe6, 0xe3];

/// How the scrolling waveform is drawn: its zoom and the size of its lane.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Zoom {
    /// Pixels for each second of the track. A faster deck covers its track
    /// sooner, so its waveform is squeezed; decks in time then have beats that
    /// line up.
    pub per_second: f64,
    pub width: u32,
    pub height: u32,
    /// Screen pixels in one of the design's.
    pub scale: f64,
}

impl Zoom {
    /// A zoom a little off the exact one, so that a tempo that trembles
    /// doesn't redraw everything.
    pub fn new(per_second: f64, tempo: f64, width: u32, height: u32, scale: f64) -> Self {
        let tempo = if tempo > 0.05 { tempo } else { 1.0 };
        let exact = per_second * scale / tempo;
        Self {
            per_second: (exact * 64.0).round() / 64.0,
            width,
            height,
            scale,
        }
    }

    /// From one bar to the next.
    fn pitch(&self) -> u32 {
        pitch(self.scale)
    }

    /// Tiles hold a whole number of bars.
    pub fn tile_width(&self) -> u32 {
        self.pitch() * (512.0 * self.scale / f64::from(self.pitch())).round() as u32
    }

    /// Where the track's start is, from the lane's left edge, when `seconds`
    /// is under the playhead in the middle.
    pub fn offset(&self, seconds: f64) -> i64 {
        i64::from(self.width / 2) - (seconds * self.per_second).round() as i64
    }

    /// The place in the track `x` pixels from the lane's left edge.
    pub fn seconds_at(&self, now: f64, x: f64) -> f64 {
        now + (x - f64::from(self.width / 2)) / self.per_second
    }

    /// The tiles in view.
    pub fn visible(&self, offset: i64) -> RangeInclusive<i64> {
        let w = i64::from(self.tile_width());
        (-offset).div_euclid(w)..=(i64::from(self.width) - 1 - offset).div_euclid(w)
    }

    /// How many tiles can be in view at once.
    pub fn tiles(&self) -> usize {
        self.width.div_ceil(self.tile_width()) as usize + 1
    }
}

/// From one bar to the next. There is always a gap between them.
fn pitch(scale: f64) -> u32 {
    (3.0 * scale).round().max(3.0) as u32
}

fn bar(scale: f64) -> u32 {
    (pitch(scale) * 2).div_ceil(3)
}

/// The loudest of each band between two times.
fn loudest(track: &TrackInfo, from: f64, to: f64) -> [f32; 4] {
    let bins = &track.waveform;
    let at = |s: f64| (s * track.bins_per_second).max(0.0) as usize;
    if to <= 0.0 || at(from) >= bins.len() {
        return [0.0; 4];
    }
    let (a, b) = (at(from), at(to).max(at(from) + 1).min(bins.len()));
    let mut top = [0u8; 4];
    for bin in &bins[a..b] {
        for (t, v) in top.iter_mut().zip(bin) {
            *t = (*t).max(*v);
        }
    }
    top.map(|v| f32::from(v) / 255.0)
}

struct Canvas {
    pixels: Pixels,
    width: i64,
    height: i64,
}

impl Canvas {
    fn new(width: u32, height: u32) -> Self {
        Self {
            pixels: Pixels::new(width, height),
            width: i64::from(width),
            height: i64::from(height),
        }
    }

    fn dab(row: &mut [Rgba8Pixel], x: usize, c: Rgb, cover: f32) {
        let p = &mut row[x];
        let keep = 1.0 - cover;
        let mix = |old: u8, new: f32| (f32::from(old) * keep + new * cover + 0.5) as u8;
        *p = Rgba8Pixel {
            r: mix(p.r, f32::from(c[0])),
            g: mix(p.g, f32::from(c[1])),
            b: mix(p.b, f32::from(c[2])),
            a: mix(p.a, 255.0),
        };
    }

    /// A block with exact top and bottom edges, however they fall.
    fn block(&mut self, x: i64, width: u32, top: f32, bottom: f32, c: Rgb, cover: f32) {
        let (x0, x1) = (x.max(0), (x + i64::from(width)).min(self.width));
        if x0 >= x1 {
            return;
        }
        let first = (top.floor() as i64).max(0);
        let last = (bottom.ceil() as i64).min(self.height);
        let stride = self.width as usize;
        let all = self.pixels.make_mut_slice();
        for y in first..last {
            let inside = bottom.min(y as f32 + 1.0) - top.max(y as f32);
            if inside <= 0.0 {
                continue;
            }
            let row = &mut all[y as usize * stride..][..stride];
            for x in x0..x1 {
                Self::dab(row, x as usize, c, inside.min(1.0) * cover);
            }
        }
    }

    fn dot(&mut self, cx: f32, cy: f32, r: f32, c: Rgb) {
        let stride = self.width as usize;
        let (x0, x1) = ((cx - r - 1.0).floor() as i64, (cx + r + 1.0).ceil() as i64);
        let (y0, y1) = ((cy - r - 1.0).floor() as i64, (cy + r + 1.0).ceil() as i64);
        let (w, h) = (self.width, self.height);
        let all = self.pixels.make_mut_slice();
        for y in y0.max(0)..y1.min(h) {
            for x in x0.max(0)..x1.min(w) {
                let (dx, dy) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
                let cover = (r + 0.5 - dx.hypot(dy)).clamp(0.0, 1.0);
                if cover > 0.0 {
                    Self::dab(
                        &mut all[y as usize * stride..][..stride],
                        x as usize,
                        c,
                        cover,
                    );
                }
            }
        }
    }

    /// One bar of a waveform: bass at the back, treble in front.
    fn bar(&mut self, x: i64, width: u32, middle: f32, reach: f32, bands: [f32; 4], look: Look) {
        let [low, mid, high, peak] = bands;
        let least = 0.6;
        for (i, (band, c)) in [low.max(peak), mid, high]
            .into_iter()
            .zip(look.0)
            .enumerate()
        {
            let h = band.min(1.0) * reach;
            if i > 0 && h < 1.0 {
                continue;
            }
            let h = h.max(least);
            if width >= 4 {
                // Softens the corners.
                self.block(x, 1, middle - h + 0.8, middle + h - 0.8, c, 1.0);
                self.block(x + 1, width - 2, middle - h, middle + h, c, 1.0);
                let end = x + i64::from(width) - 1;
                self.block(end, 1, middle - h + 0.8, middle + h - 0.8, c, 1.0);
            } else {
                self.block(x, width, middle - h, middle + h, c, 1.0);
            }
        }
    }
}

/// The bands above and below a scrolling waveform, in the layout's pixels:
/// one for cue flags, on the outside, and one for beats, where the decks meet.
pub const FLAGS: f64 = 17.0;
pub const BEATS: f64 = 9.0;

/// Draws one tile as it looks before and after the playhead passes. Deck 2's
/// is upside down, so that both decks' beats sit side by side.
pub fn tile(track: &TrackInfo, deck: usize, zoom: &Zoom, index: i64) -> [Pixels; 2] {
    let width = zoom.tile_width();
    let left = index * i64::from(width);
    let seconds = |x: i64| x as f64 / zoom.per_second;
    let (flags, beats) = ((FLAGS * zoom.scale) as f32, (BEATS * zoom.scale) as f32);
    let height = zoom.height as f32;
    let (top, bottom) = if deck == 0 {
        (flags, height - beats)
    } else {
        (beats, height - flags)
    };
    let (middle, reach) = ((top + bottom) / 2.0, (bottom - top) / 2.0 - 1.0);
    let ticks = if deck == 0 {
        height - beats / 2.0
    } else {
        beats / 2.0
    };
    let scale = zoom.scale as f32;
    let (pitch, bar) = (zoom.pitch(), bar(zoom.scale));
    let end = (track.duration * zoom.per_second) as i64;

    [DECKS[deck], PLAYED].map(|look| {
        let mut canvas = Canvas::new(width, zoom.height);
        let margin = i64::from(pitch) * 2;
        let from = seconds(left - margin);
        let to = seconds(left + i64::from(width) + margin);
        let first = track.beats.partition_point(|&b| b < from);
        let marks = track.beats[first..]
            .iter()
            .enumerate()
            .take_while(|(_, &b)| b <= to)
            .map(|(i, &b)| {
                let x = (b * zoom.per_second).round() as i64 - left;
                (x, (first + i).is_multiple_of(4))
            });
        let line = zoom.scale.round().max(1.0) as u32;
        for (x, down) in marks.clone() {
            canvas.block(
                x,
                line,
                top,
                bottom,
                DOWNBEAT,
                if down { 0.17 } else { 0.07 },
            );
        }
        for n in 0..width / pitch {
            let x = i64::from(n * pitch);
            let at = left + x;
            if at < 0 || at > end {
                continue;
            }
            let bands = loudest(track, seconds(at), seconds(at + i64::from(pitch)));
            canvas.bar(x, bar, middle, reach, bands, look);
        }
        for (x, down) in marks {
            let (r, c) = if down { (2.2, DOWNBEAT) } else { (1.4, BEAT) };
            canvas.dot(x as f32 + line as f32 / 2.0, ticks, r * scale, c);
        }
        canvas.pixels
    })
}

/// Draws a whole track, as it looks before and after the playhead passes.
pub fn overview(track: &TrackInfo, deck: usize, w: u32, h: u32, scale: f64) -> [Pixels; 2] {
    let (pitch, bar) = (pitch(scale), bar(scale));
    let bars = (w / pitch).max(1);
    let each = track.duration / f64::from(bars);
    let middle = h as f32 / 2.0;
    [DECKS[deck], PLAYED].map(|look| {
        let mut canvas = Canvas::new(w, h);
        for n in 0..bars {
            let from = f64::from(n) * each;
            let bands = typical(track, from, from + each);
            // Spread over the full width, which bars rarely divide evenly.
            let x = i64::from(n) * i64::from(w - bar) / i64::from((bars - 1).max(1));
            canvas.bar(x, bar, middle, middle - 0.5, bands, look);
        }
        canvas.pixels
    })
}

/// How loud a stretch is as a whole. Every second of dance music has a kick
/// in it, so the loudest moment would draw a solid block.
fn typical(track: &TrackInfo, from: f64, to: f64) -> [f32; 4] {
    let top = loudest(track, from, to);
    let at = |s: f64| ((s * track.bins_per_second).max(0.0) as usize).min(track.waveform.len());
    let bins = &track.waveform[at(from)..at(to).max(at(from))];
    if bins.is_empty() {
        return top;
    }
    let mut sum = [0f32; 4];
    for bin in bins {
        for (s, v) in sum.iter_mut().zip(bin) {
            *s += f32::from(*v) / 255.0;
        }
    }
    std::array::from_fn(|i| 0.45 * top[i] + 0.55 * (sum[i] / bins.len() as f32) * 1.6)
        .map(|v: f32| v.min(1.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn zoom() -> Zoom {
        Zoom::new(100.0, 1.0, 1400, 80, 1.0)
    }

    fn track() -> TrackInfo {
        TrackInfo {
            title: String::new(),
            artist: String::new(),
            key: String::new(),
            bpm: 120.0,
            duration: 60.0,
            waveform: (0..6000).map(|i| [0, 0, 0, (i % 100) as u8]).collect(),
            bins_per_second: 100.0,
            beats: (0..120).map(|b| f64::from(b) * 0.5).collect(),
            sections: Vec::new(),
        }
    }

    #[test]
    fn the_playhead_is_in_the_middle() {
        let z = zoom();
        assert_eq!(z.offset(0.0), 700);
        assert_eq!(z.offset(10.0), -300);
        assert_eq!(z.seconds_at(10.0, 700.0), 10.0);
        assert_eq!(z.seconds_at(10.0, 800.0), 11.0);
        assert_eq!(z.seconds_at(10.0, 0.0), 3.0);
    }

    #[test]
    fn a_faster_deck_is_squeezed_so_beats_line_up() {
        // 120 BPM played at 126 against 126 played as it is.
        let fast = Zoom::new(100.0, 1.05, 1400, 80, 1.0);
        let own = Zoom::new(100.0, 1.0, 1400, 80, 1.0);
        let (a, b) = (
            fast.per_second * 60.0 / 120.0,
            own.per_second * 60.0 / 126.0,
        );
        assert!((a - b).abs() < 0.01, "{a} {b}");
        assert_eq!(Zoom::new(100.0, 0.0, 1400, 80, 1.0), own);
    }

    #[test]
    fn tiles_cover_the_lane_at_every_place() {
        for scale in [1.0, 1.5, 2.0] {
            let z = Zoom::new(100.0, 1.0, 2532, 100, scale);
            let w = i64::from(z.tile_width());
            assert_eq!(z.tile_width() % z.pitch(), 0);
            for step in 0..4000 {
                let offset = z.offset(f64::from(step) * 0.0371);
                let seen = z.visible(offset);
                assert!(seen.start() * w + offset <= 0);
                assert!((seen.end() + 1) * w + offset >= i64::from(z.width));
                assert!(seen.count() <= z.tiles());
            }
        }
    }

    #[test]
    fn a_slice_takes_the_loudest_bin() {
        let t = track();
        assert_eq!(loudest(&t, 0.0, 0.5)[3], 49.0 / 255.0);
        // Narrower than a bin still finds one.
        assert_eq!(loudest(&t, 0.101, 0.102)[3], 10.0 / 255.0);
        assert_eq!(loudest(&t, -2.0, -1.0), [0.0; 4]);
        assert_eq!(loudest(&t, 60.0, 61.0), [0.0; 4]);
        assert_eq!(loudest(&t, 59.98, 90.0)[3], 99.0 / 255.0);
    }

    #[test]
    fn nothing_is_drawn_outside_the_track() {
        let (t, z) = (track(), zoom());
        let blank = |i| tile(&t, 0, &z, i)[0].as_slice().iter().all(|p| p.a == 0);
        assert!(blank(-2));
        assert!(!blank(0));
        assert!(!blank(11));
        assert!(blank(13));
    }

    #[test]
    fn odd_tracks_do_not_panic() {
        let mut t = track();
        t.waveform.clear();
        t.beats.clear();
        overview(&t, 0, 500, 40, 2.0);
        tile(&t, 1, &zoom(), 0);
        t.duration = 0.0;
        overview(&t, 1, 1, 1, 1.0);
        tile(&t, 1, &zoom(), 0);
    }
}
