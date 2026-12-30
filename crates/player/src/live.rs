use std::io::{self, Write};
use std::sync::{Arc, Weak};

use opendj_engine::Track;
use rtrb::{Consumer, Producer, RingBuffer};
use segue_mixlog::{write_line, Action, Control, Header, Move, Value, FORMAT};

use crate::controls::DECKS;
use crate::{tracks::describe, Monitor, Player, Refusal, Stepper, Tracks, ENGINE};

/// Moves waiting for the next step, or for the disk. Far more than two hands
/// can make in the time either takes.
const QUEUE: usize = 8192;
/// Moves taken in one step. The rest wait 1.3 ms for the next one, which keeps
/// a flood of them from holding up the sound.
const PER_STEP: usize = 256;

/// A move on its way to the engine, with the track if it is a load.
struct Sent {
    action: Action,
    track: Option<Arc<Track>>,
}

/// The controller's end: sends moves from any thread.
pub struct Hands {
    queue: Producer<Sent>,
    tracks: Tracks,
}

impl Hands {
    /// Sends a move to be played as soon as possible. Gives it back if the
    /// sound has stopped taking them.
    pub fn send(&mut self, action: Action) -> Result<(), Action> {
        let track = match (&action.control, &action.value) {
            // A copy of its own for every load, as in a replay: openDJ's sync
            // tells tracks apart by where they are in memory. The sound is
            // shared, not copied.
            (Control::Load, Value::Text(id)) => {
                self.tracks.get(id).map(|t| Arc::new(Track::clone(t)))
            }
            _ => None,
        };
        self.queue
            .push(Sent { action, track })
            .map_err(|rtrb::PushError::Full(sent)| sent.action)
    }

    /// Loads a track without adding it to [`Hands::tracks`], so that only the
    /// deck keeps it in memory. `id` is its fingerprint.
    pub fn load(&mut self, deck: u8, id: &str, track: &Track) -> Result<(), Action> {
        let sent = Sent {
            action: Action::deck(deck, Control::Load, id),
            track: Some(Arc::new(track.clone())),
        };
        self.queue
            .push(sent)
            .map_err(|rtrb::PushError::Full(sent)| sent.action)
    }

    /// The tracks that can be loaded. Add one before sending its load.
    pub fn tracks(&mut self) -> &mut Tracks {
        &mut self.tracks
    }
}

/// What became of a move. Refused ones come back too, and so do loaded
/// tracks, so that everything is freed away from the sound card's thread.
enum Outcome {
    Played(Move, Option<Arc<Track>>),
    Refused(Sent, Refusal),
}

/// The writer's end: moves that have been played, with their times.
pub struct Recorded {
    outcomes: Consumer<Outcome>,
    /// Lines the disk hasn't taken yet.
    pending: Vec<u8>,
    refused: u64,
    last_refused: Option<(Action, Refusal)>,
    /// Tracks the engine may still have. It must never be the last to let go
    /// of one.
    held: Vec<Arc<Track>>,
    /// Keeps the place in memory of every track loaded, though not its sound,
    /// so that no later one can be mistaken for it.
    places: Vec<Weak<Track>>,
    decks: [Option<OnDeck>; DECKS],
}

impl Recorded {
    /// Writes every move played since the last call. After an error, call it
    /// again to carry on from the same place: nothing is lost or repeated.
    pub fn write(&mut self, out: &mut impl Write) -> io::Result<()> {
        while let Ok(outcome) = self.outcomes.pop() {
            match outcome {
                Outcome::Played(mut m, track) => {
                    if let (Some(track), Value::Text(id)) = (track, &m.v) {
                        m.track = Some(describe(id, &track));
                        let deck = usize::from(m.deck.unwrap_or(0)).wrapping_sub(1);
                        if let Some(deck) = self.decks.get_mut(deck) {
                            *deck = Some(OnDeck {
                                audio: id.clone(),
                                track: track.clone(),
                            });
                        }
                        self.places.push(Arc::downgrade(&track));
                        self.held.push(track);
                    }
                    write_line(&mut self.pending, &m)?;
                }
                Outcome::Refused(sent, why) => {
                    self.refused += 1;
                    self.last_refused = Some((sent.action, why));
                }
            }
        }
        self.held.retain(|t| Arc::strong_count(t) > 1);
        let mut done = 0;
        let result = loop {
            if done == self.pending.len() {
                break Ok(());
            }
            match out.write(&self.pending[done..]) {
                Ok(0) => break Err(io::ErrorKind::WriteZero.into()),
                Ok(n) => done += n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => break Err(e),
            }
        };
        self.pending.drain(..done);
        result
    }

    /// The track on a deck, counting from 1, as of the last write.
    pub fn deck(&self, deck: u8) -> Option<&OnDeck> {
        self.decks.get(usize::from(deck).wrapping_sub(1))?.as_ref()
    }

    /// Moves the engine turned down, such as a seek on an empty deck. They
    /// changed nothing, so they are not in the log.
    pub fn refused(&self) -> u64 {
        self.refused
    }

    pub fn last_refused(&self) -> Option<&(Action, Refusal)> {
        self.last_refused.as_ref()
    }
}

/// A mix being played. It belongs to the sound card's thread, so it never
/// touches the disk or the memory allocator: it stamps each move and hands it
/// to [`Recorded`].
pub struct Live {
    player: Box<Player>,
    stepper: Stepper,
    hands: Consumer<Sent>,
    log: Producer<Outcome>,
    moves: u64,
}

/// Starts a mix. Returns the header to save, and the three ends of it.
pub fn record(sample_rate: u32, tracks: Tracks) -> Result<(Header, Hands, Live, Recorded), String> {
    let header = Header {
        segue_mix: FORMAT,
        engine: ENGINE.into(),
        sample_rate,
        step: crate::STEP as u32,
    };
    let player = Player::new(sample_rate)?;
    let (hands, live, recorded) = play_on(
        player,
        Stepper::default(),
        0,
        tracks,
        Vec::new(),
        [None, None],
    );
    Ok((header, hands, live, recorded))
}

/// A track on a deck.
#[derive(Clone)]
pub struct OnDeck {
    /// Its fingerprint.
    pub audio: String,
    pub track: Arc<Track>,
}

/// Lets the DJ play an engine from wherever it has got to, after this many
/// moves which loaded these tracks.
pub(crate) fn play_on(
    player: Box<Player>,
    stepper: Stepper,
    moves: u64,
    tracks: Tracks,
    held: Vec<Arc<Track>>,
    decks: [Option<OnDeck>; DECKS],
) -> (Hands, Live, Recorded) {
    let (to_live, from_hands) = RingBuffer::new(QUEUE);
    let (log, outcomes) = RingBuffer::new(QUEUE);
    let live = Live {
        player,
        stepper,
        hands: from_hands,
        log,
        moves,
    };
    let recorded = Recorded {
        outcomes,
        pending: Vec::new(),
        refused: 0,
        last_refused: None,
        places: held.iter().map(Arc::downgrade).collect(),
        held,
        decks,
    };
    let hands = Hands {
        queue: to_live,
        tracks,
    };
    (hands, live, recorded)
}

impl Live {
    /// Fills a stereo buffer of any length with the main mix.
    pub fn render(&mut self, out: &mut [f32]) {
        self.render_channels(out, 2);
    }

    /// Fills a sound card's buffer of any length. With four channels or more,
    /// the third and fourth are the headphones.
    pub fn render_channels(&mut self, out: &mut [f32], channels: usize) {
        let Self {
            player,
            stepper,
            hands,
            log,
            moves,
        } = self;
        stepper.fill(out, channels, |step| {
            for taken in 0..PER_STEP {
                // With nowhere to write a move down, leave it waiting: a move
                // that is heard but not saved would break the replay.
                if log.is_full() {
                    break;
                }
                let Ok(next) = hands.peek() else { break };
                // The engine loads tracks before it looks at the controls, so
                // moves made before a load have to go first.
                if next.action.control == Control::Load && taken > 0 {
                    break;
                }
                let button = next.action.control.is_button();
                let Ok(Sent { action, track }) = hands.pop() else {
                    break;
                };
                let outcome = match player.apply(
                    action.deck,
                    action.control,
                    &action.value,
                    track.as_ref(),
                ) {
                    Ok(()) => {
                        *moves += 1;
                        Outcome::Played(Move::new(*moves - 1, player.frame(), action), track)
                    }
                    Err(why) => Outcome::Refused(Sent { action, track }, why),
                };
                let pushed = log.push(outcome);
                debug_assert!(pushed.is_ok(), "there was room above");
                // The engine handles buttons in an order of its own, so two
                // in one step could swap or cancel out.
                if button {
                    break;
                }
            }
            player.step(step);
        });
    }

    /// The frame that will be heard next.
    pub fn position(&self) -> u64 {
        self.player.frame() - self.stepper.waiting() as u64
    }

    /// Shows what the decks are doing, from any thread.
    pub fn monitor(&self) -> Monitor {
        self.player.monitor()
    }

    pub fn player(&self) -> &Player {
        &self.player
    }
}
