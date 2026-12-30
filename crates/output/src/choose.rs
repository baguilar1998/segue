use std::ops::RangeInclusive;

use cpal::{BufferSize, SampleFormat, SupportedBufferSize};

/// Frames per buffer: 5 ms, short enough for scratching to feel direct.
const BUFFER: u32 = 256;

/// One way a sound card can play.
#[derive(Clone, Debug)]
pub struct Setup {
    pub channels: u16,
    pub rates: RangeInclusive<u32>,
    pub format: SampleFormat,
    pub buffer: BufferSize,
}

/// Which of these sound cards to use: the one chosen, or else the first with
/// `prefer` in its name.
pub fn pick(names: &[&str], chosen: Option<&str>, prefer: &str) -> Option<usize> {
    let chosen = chosen.and_then(|c| names.iter().position(|n| *n == c));
    chosen.or_else(|| names.iter().position(|n| n.contains(prefer)))
}

/// The buffer size to ask for, if the sound card takes one.
pub fn buffer(offered: &SupportedBufferSize) -> BufferSize {
    match *offered {
        SupportedBufferSize::Range { min, max } if min <= max => {
            BufferSize::Fixed(BUFFER.clamp(min, max))
        }
        _ => BufferSize::Default,
    }
}

/// The best way to play at this sample rate: with headphone outputs if there
/// are any, no more channels than needed, and the format closest to Segue's.
pub fn best(offered: &[Setup], rate: u32) -> Option<Setup> {
    let format = |f| match f {
        SampleFormat::F32 => Some(0),
        SampleFormat::I32 => Some(1),
        SampleFormat::I16 => Some(2),
        _ => None,
    };
    offered
        .iter()
        .filter(|s| s.rates.contains(&rate) && s.channels > 0)
        .filter_map(|s| Some((channel_rank(s.channels), format(s.format)?, s)))
        .min_by_key(|(channels, format, _)| (*channels, *format))
        .map(|(_, _, s)| s.clone())
}

fn channel_rank(channels: u16) -> u16 {
    match channels {
        4.. => channels - 4,
        2 => u16::MAX - 2,
        3 => u16::MAX - 1,
        _ => u16::MAX,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use SampleFormat::{F32, I16, U8};

    fn setup(offered: &[(u16, u32, SampleFormat)], rate: u32) -> Option<(u16, SampleFormat)> {
        let all: Vec<_> = offered
            .iter()
            .map(|&(channels, r, format)| Setup {
                channels,
                rates: r..=r,
                format,
                buffer: BufferSize::Default,
            })
            .collect();
        best(&all, rate).map(|s| (s.channels, s.format))
    }

    #[test]
    fn prefers_headphones_then_fewer_channels_then_better_sound() {
        let flx4 = [(2, 44_100, F32), (4, 44_100, F32), (4, 44_100, I16)];
        assert_eq!(setup(&flx4, 44_100), Some((4, F32)));
        assert_eq!(
            setup(&[(8, 48_000, F32), (6, 48_000, I16)], 48_000),
            Some((6, I16))
        );
        assert_eq!(
            setup(&[(1, 48_000, F32), (2, 48_000, I16)], 48_000),
            Some((2, I16))
        );
        assert_eq!(setup(&[(1, 48_000, F32)], 48_000), Some((1, F32)));
    }

    #[test]
    fn a_choice_goes_first_while_it_is_there() {
        let names = ["MacBook Pro Speakers", "DDJ-FLX4", "AirPods"];
        assert_eq!(pick(&names, None, "FLX4"), Some(1));
        assert_eq!(pick(&names, Some(names[0]), "FLX4"), Some(0));
        assert_eq!(pick(&names[..2], Some("AirPods"), "FLX4"), Some(1));
        assert_eq!(pick(&names[..1], Some("AirPods"), "FLX4"), None);
    }

    #[test]
    fn refuses_other_rates_and_formats() {
        assert_eq!(setup(&[(2, 44_100, F32)], 48_000), None);
        assert_eq!(setup(&[(2, 48_000, U8)], 48_000), None);
        assert_eq!(setup(&[], 48_000), None);
    }

    #[test]
    fn asks_for_a_short_buffer_the_card_allows() {
        let range = |min, max| buffer(&SupportedBufferSize::Range { min, max });
        assert_eq!(range(14, 4096), BufferSize::Fixed(256));
        assert_eq!(range(512, 4096), BufferSize::Fixed(512));
        assert_eq!(range(16, 128), BufferSize::Fixed(128));
        assert_eq!(buffer(&SupportedBufferSize::Unknown), BufferSize::Default);
    }
}
