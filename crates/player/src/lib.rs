//! Plays mixes on openDJ's engine so that a saved mix sounds exactly the same
//! when it is replayed.
//!
//! Three rules make that true:
//!
//! 1. **The engine always runs in steps of [`STEP`] frames.** Its knobs are
//!    smoothed once per call, so the same moves sound slightly different when
//!    the calls are cut differently. Sound cards ask for all sorts of buffer
//!    sizes; [`Stepper`] hides that from the engine.
//! 2. **Moves only land between steps, and each button gets its own.** The
//!    frame written to the log is the frame the engine really used, not the
//!    time the message arrived.
//! 3. **Live playing and replay use the same code**, [`Player::apply`]. Replay
//!    can't drift from what a live move does, because there is no second
//!    version of it.

mod controls;
pub mod demo;
mod live;
mod monitor;
mod player;
pub mod proof;
mod refusal;
mod replay;
mod tracks;
mod walk;
pub mod wav;

pub use live::{record, Hands, Live, OnDeck, Recorded};
pub use monitor::{DeckView, MixerView, Monitor};
pub use player::{Difference, Player, State, Stepper};
pub use refusal::Refusal;
pub use replay::{Replay, ReplayError};
pub use tracks::{fingerprint, hot_cue, Tracks};
pub use walk::{Moment, Walk};

/// Frames per engine step: 1.3 ms at 48 kHz.
pub const STEP: usize = 64;

/// Channels the engine plays: the main mix, then the headphones.
pub const OUTPUTS: usize = 4;

/// The engine named in a mix's header. Change it with the pin in `Cargo.toml`
/// or when [`Player::new`] sets the engine up differently.
pub const ENGINE: &str = "opendj-0.9.8+segue.2";
