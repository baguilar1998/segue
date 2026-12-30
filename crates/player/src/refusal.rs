use std::fmt;

/// Why a move could not be made. Nothing changed, so it isn't in the log.
///
/// A plain value, so that making one on the sound card's thread is free.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    NoSuchDeck,
    NeedsDeck,
    WrongKind,
    OutOfRange,
    EmptyDeck,
    UnknownTrack,
    UnknownEffect,
    UnknownLoop,
    TooManyLoads,
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(match self {
            Refusal::NoSuchDeck => "there is no such deck",
            Refusal::NeedsDeck => "it doesn't say which deck",
            Refusal::WrongKind => "it has a name where a number belongs, or the reverse",
            Refusal::OutOfRange => "the value is out of range",
            Refusal::EmptyDeck => "there is no track on the deck",
            Refusal::UnknownTrack => "the track isn't in the library",
            Refusal::UnknownEffect => "there is no such effect",
            Refusal::UnknownLoop => "there is no loop of that size",
            Refusal::TooManyLoads => "too many tracks were loaded at once",
        })
    }
}

impl std::error::Error for Refusal {}
