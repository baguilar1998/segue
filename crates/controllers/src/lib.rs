//! Turns a DJ controller into moves, and lights its buttons.
//!
//! [`Flx4`] knows what the Pioneer DDJ-FLX4's messages mean and does nothing
//! else, so it can be tested without one. [`Connection`] finds the real thing
//! and keeps the two talking.

mod connect;
mod flx4;

use segue_mixlog::Action;

pub use connect::Connection;
pub use flx4::Flx4;

/// Something done on the controller.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// The controller has been plugged in, for the first time or again. This
    /// comes before anything else from it. It then says where its knobs are,
    /// which may not be where Segue has them.
    Connected,
    /// A move for the mix.
    Action(Action),
    /// Goes this many tracks down the list, or up if below 0.
    Browse(i32),
    /// Presses the browse knob.
    BrowsePress,
    /// Loads the chosen track onto this deck, counting from 1.
    Load(u8),
}
