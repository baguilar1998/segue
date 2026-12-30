//! What reaches the log when moves come fast, or the disk fails.

use std::io::{self, Write};
use std::sync::OnceLock;

use segue_mixlog::{write_line, Action, Control, Control::*, Header, Mix};
use segue_player::{demo, record, Hands, Live, Recorded, Refusal, Replay, State, Tracks};

fn tracks() -> &'static (Tracks, [String; 3]) {
    static TRACKS: OnceLock<(Tracks, [String; 3])> = OnceLock::new();
    TRACKS.get_or_init(|| demo::tracks().unwrap())
}

fn start() -> (Header, Hands, Live, Recorded) {
    record(48_000, tracks().0.clone()).unwrap()
}

fn saved(header: &Header, recorded: &mut Recorded) -> Mix {
    let mut out = Vec::new();
    write_line(&mut out, header).unwrap();
    recorded.write(&mut out).unwrap();
    Mix::read(out.as_slice()).unwrap()
}

fn is_same(live: &Live, sound: &[f32], mix: Mix) {
    let mut replay = Replay::new(mix, &tracks().0).unwrap();
    let mut again = vec![0.0; sound.len()];
    replay.render(&mut again).unwrap();
    assert!(replay.finished());
    let states: [State; 2] = [live.player().state(), replay.player().state()];
    let changed = states[0].differences(&states[1]);
    assert!(changed.is_empty(), "{changed:?}");
    assert!(sound
        .iter()
        .zip(&again)
        .all(|(a, b)| a.to_bits() == b.to_bits()));
}

/// Sends moves all at once, as when several arrive during one sound card
/// buffer, and gives the control asked for.
fn at_once(actions: &[Action], control: &str) -> f64 {
    let (header, mut hands, mut live, mut recorded) = start();
    let mut sound = vec![0.0; 2 * 512 * 8];
    for a in actions {
        hands.send(a.clone()).unwrap();
    }
    live.render(&mut sound);
    let mix = saved(&header, &mut recorded);
    let logged: Vec<Action> = mix
        .moves
        .iter()
        .map(|m| Action {
            deck: m.deck,
            control: m.c,
            value: m.v.clone(),
        })
        .collect();
    assert_eq!(logged, actions, "refused: {:?}", recorded.last_refused());
    is_same(&live, &sound, mix);
    live.player().state().controls[control]
}

#[test]
fn moves_made_together_all_happen_in_order() {
    let load = |i: usize| Action::deck(1, Load, tracks().1[i].as_str());
    let on = |c: Control, v: f64| Action::deck(1, c, v);
    assert_eq!(at_once(&[load(0), on(Play, 1.0)], "[Channel1],play"), 1.0);
    let place = "[Channel1],playposition";
    let at = at_once(&[load(0), load(1), on(Seek, 10.0)], place) * 100.0;
    assert!((at - 10.0).abs() < 0.01, "{at}");
    // A seek on the old track doesn't move the new one.
    let at = at_once(&[load(0), on(Seek, 50.0), load(1)], place) * 100.0;
    assert!(at < 1.0, "{at}");
    let looped = "[Channel1],loop_enabled";
    assert_eq!(
        at_once(&[load(0), on(Loop, 4.0), on(Loop, 0.0)], looped),
        0.0
    );
    assert_eq!(
        at_once(&[load(0), on(Loop, 4.0), on(Loop, 4.0)], looped),
        0.0
    );
    let two = "[Channel1],beatloop_2_enabled";
    assert_eq!(at_once(&[load(0), on(Loop, 8.0), on(Loop, 2.0)], two), 1.0);
    let beats = "[EffectRack1_EffectUnit5_Effect1],beats";
    let shared = |c, v: f64| Action::shared(c, v);
    let reverb_then_trans = [
        load(0),
        Action::shared(FxType, "reverb"),
        Action::shared(FxType, "trans"),
        shared(FxBeats, 1.0),
    ];
    assert_eq!(at_once(&reverb_then_trans, beats), 1.0);
}

#[test]
fn refused_moves_are_reported_and_not_logged() {
    let (header, mut hands, mut live, mut recorded) = start();
    hands.send(Action::deck(1, Seek, 3.0)).unwrap();
    hands.send(Action::deck(1, Volume, 0.5)).unwrap();
    live.render(&mut [0.0; 1024]);
    let mix = saved(&header, &mut recorded);
    assert_eq!(mix.moves.len(), 1);
    assert_eq!(mix.moves[0].c, Volume);
    assert_eq!(recorded.refused(), 1);
    assert_eq!(recorded.last_refused().unwrap().1, Refusal::EmptyDeck);
}

#[test]
fn a_flood_of_moves_waits_for_the_disk_and_loses_none() {
    let (header, mut hands, mut live, mut recorded) = start();
    let mut out = Vec::new();
    write_line(&mut out, &header).unwrap();
    let mut sound = Vec::new();
    let mut sent = 0;
    // Nothing is written until the log is full with more moves waiting.
    for round in 0..80 {
        while sent < 20_000
            && hands
                .send(Action::deck(1, Volume, f64::from(sent % 101) / 100.0))
                .is_ok()
        {
            sent += 1;
        }
        if round == 50 {
            recorded.write(&mut out).unwrap();
            let so_far = Mix::read(out.as_slice()).unwrap().moves.len();
            assert_eq!(so_far, 8192, "the log should have filled up");
        } else if round > 50 {
            recorded.write(&mut out).unwrap();
        }
        let mut part = [0.0; 1024];
        live.render(&mut part);
        sound.extend(part);
    }
    recorded.write(&mut out).unwrap();
    let mix = Mix::read(out.as_slice()).unwrap();
    assert_eq!(sent, 20_000);
    assert_eq!(mix.moves.len(), 20_000);
    // No step is held up by more than its share.
    let most = mix.moves.chunk_by(|a, b| a.f == b.f).map(<[_]>::len).max();
    assert_eq!(most, Some(256));
    is_same(&live, &sound, mix);
}

/// A disk that fails part way through a line, then recovers.
struct Flaky {
    kept: Vec<u8>,
    fail_at: Option<usize>,
}

impl Write for Flaky {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        match self.fail_at {
            Some(at) if self.kept.len() == at => {
                self.fail_at = None;
                Err(io::Error::other("disk full"))
            }
            Some(at) => {
                let n = data.len().min(at - self.kept.len());
                self.kept.extend(&data[..n]);
                Ok(n)
            }
            None => {
                self.kept.extend(data);
                Ok(data.len())
            }
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn a_failed_write_can_be_tried_again() {
    let (header, mut hands, mut live, mut recorded) = start();
    for i in 0..40 {
        hands
            .send(Action::deck(1, Volume, f64::from(i) / 40.0))
            .unwrap();
    }
    live.render(&mut [0.0; 1024]);
    let mut disk = Flaky {
        kept: Vec::new(),
        fail_at: None,
    };
    write_line(&mut disk, &header).unwrap();
    disk.fail_at = Some(disk.kept.len() + 300);
    assert!(recorded.write(&mut disk).is_err());
    recorded.write(&mut disk).unwrap();
    assert_eq!(Mix::read(disk.kept.as_slice()).unwrap().moves.len(), 40);
}

#[test]
fn a_mix_can_start_on_a_thread_with_little_stack() {
    std::thread::Builder::new()
        .stack_size(512 * 1024)
        .spawn(|| drop(start()))
        .unwrap()
        .join()
        .unwrap();
}
