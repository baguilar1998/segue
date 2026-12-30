use std::io::{self, Write};

use rtrb::{Consumer, Producer, RingBuffer};
use segue_mixlog::{write_line, Action, Control, Header, Move, FORMAT};

use crate::{Player, Refusal, Stepper, Tracks, ENGINE};

/// Moves waiting for the next step, or for the disk. Far more than two hands
/// can make in the time either takes.
const QUEUE: usize = 8192;
/// Moves taken in one step. The rest wait 1.3 ms for the next one, which keeps
/// a flood of them from holding up the sound.
const PER_STEP: usize = 256;

/// The controller's end: sends moves from any thread.
pub struct Hands(Producer<Action>);

impl Hands {
    /// Sends a move to be played as soon as possible. Gives it back if the
    /// sound has stopped taking them.
    pub fn send(&mut self, action: Action) -> Result<(), Action> {
        self.0
            .push(action)
            .map_err(|rtrb::PushError::Full(action)| action)
    }
}

/// What became of a move. Refused ones come back too, so that they are freed
/// away from the sound card's thread.
enum Outcome {
    Played(Move),
    Refused(Action, Refusal),
}

/// The writer's end: moves that have been played, with their times.
pub struct Recorded {
    outcomes: Consumer<Outcome>,
    /// Lines the disk hasn't taken yet.
    pending: Vec<u8>,
    refused: u64,
    last_refused: Option<(Action, Refusal)>,
}

impl Recorded {
    /// Writes every move played since the last call. After an error, call it
    /// again to carry on from the same place: nothing is lost or repeated.
    pub fn write(&mut self, out: &mut impl Write) -> io::Result<()> {
        while let Ok(outcome) = self.outcomes.pop() {
            match outcome {
                Outcome::Played(m) => write_line(&mut self.pending, &m)?,
                Outcome::Refused(action, why) => {
                    self.refused += 1;
                    self.last_refused = Some((action, why));
                }
            }
        }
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
    hands: Consumer<Action>,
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
        tracks: tracks.refs(),
    };
    let (to_live, hands) = RingBuffer::new(QUEUE);
    let (log, outcomes) = RingBuffer::new(QUEUE);
    let live = Live {
        player: Player::new(sample_rate, tracks)?,
        stepper: Stepper::default(),
        hands,
        log,
        moves: 0,
    };
    let recorded = Recorded {
        outcomes,
        pending: Vec::new(),
        refused: 0,
        last_refused: None,
    };
    Ok((header, Hands(to_live), live, recorded))
}

impl Live {
    /// Fills the sound card's buffer, of any length.
    pub fn render(&mut self, out: &mut [f32]) {
        let Self {
            player,
            stepper,
            hands,
            log,
            moves,
        } = self;
        stepper.fill(out, |step| {
            for taken in 0..PER_STEP {
                // With nowhere to write a move down, leave it waiting: a move
                // that is heard but not saved would break the replay.
                if log.is_full() {
                    break;
                }
                let Ok(next) = hands.peek() else { break };
                // The engine loads tracks before it looks at the controls, so
                // moves made before a load have to go first.
                if next.control == Control::Load && taken > 0 {
                    break;
                }
                let button = next.control.is_button();
                let Ok(action) = hands.pop() else { break };
                let outcome = match player.apply(action.deck, action.control, &action.value) {
                    Ok(()) => {
                        *moves += 1;
                        Outcome::Played(Move::new(*moves - 1, player.frame(), action))
                    }
                    Err(why) => Outcome::Refused(action, why),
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

    pub fn player(&self) -> &Player {
        &self.player
    }
}
