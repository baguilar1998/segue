//! Joins two saved mixes on the track they share: the one the first ends with
//! and the second starts with.
//!
//! The result is an ordinary mix. The first one is played again up to a point
//! where only the shared track is heard. From there its tempo and knobs are
//! eased to where the second mix had them, the next track is put on the other
//! deck, and the second mix's moves follow from the same place in the shared
//! track. All of it goes through the same code as a DJ's own moves, so a
//! joined mix replays exactly, can be taken over, and can be joined again.
//!
//! The joined mix is checked against the second one while it is made. If a
//! track isn't where it was then, there is no result.

mod splice;
mod trace;

use std::sync::atomic::AtomicBool;

use segue_mixlog::Mix;
use segue_player::Tracks;

/// A saved mix: every move since its session began, and the frames between
/// which it was recorded.
#[derive(Clone, Copy)]
pub struct Take<'a> {
    pub mix: &'a Mix,
    pub start: u64,
    pub end: u64,
}

/// Two mixes made into one.
#[derive(Clone, Debug)]
pub struct Joined {
    pub mix: Mix,
    pub start: u64,
    pub end: u64,
    /// Between these frames the first mix has ended and the second hasn't
    /// started. They are the same if nothing had to be eased.
    pub seam: (u64, u64),
}

/// Joins two mixes, or says in a sentence why they don't fit. `tracks` needs
/// every track of both. This plays both of them through, about thirty times
/// faster than they sound. Set `stop` to give up.
pub fn join(
    first: Take,
    second: Take,
    tracks: &Tracks,
    stop: &AtomicBool,
) -> Result<Joined, String> {
    let (one, two) = (&first.mix.header, &second.mix.header);
    if one != two {
        return Err("These mixes were made with different versions or settings of Segue".into());
    }
    let (a, b) = std::thread::scope(|s| {
        let a = s.spawn(|| trace::trace(first, tracks, stop));
        let b = trace::trace(second, tracks, stop);
        (a.join(), b)
    });
    let a = a.map_err(|_| "The first mix can't be played")??;
    let b = b?;
    let plan = trace::plan(&a, &b)?;
    splice::splice(first, second, &b, plan, tracks, stop)
}
