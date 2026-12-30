//! Stopping a replay part way and playing on by hand.

use segue_mixlog::{write_line, Action, Control, Mix};
use segue_player::{demo, proof, record, Replay};

fn same(a: &[f32], b: &[f32]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.to_bits() == b.to_bits())
}

/// The demo's saved mix.
fn mix(tracks: &segue_player::Tracks, ids: &[String; 3]) -> Mix {
    let (header, mut hands, mut live, mut recorded) = record(48_000, tracks.clone()).unwrap();
    let mut saved = Vec::new();
    write_line(&mut saved, &header).unwrap();
    let mut out = [0.0; 960];
    let mut script = demo::performance(ids).into_iter().peekable();
    for part in 0..100 * 30 {
        while let Some((_, action)) = script.next_if(|(at, _)| *at <= f64::from(part) / 100.0) {
            hands.send(action).unwrap();
        }
        live.render(&mut out);
        recorded.write(&mut saved).unwrap();
    }
    Mix::read(saved.as_slice()).unwrap()
}

#[test]
fn skipping_ahead_sounds_the_same_as_playing_there() {
    let (tracks, ids) = demo::tracks().unwrap();
    let mix = mix(&tracks, &ids);
    let mut played = Replay::new(mix.clone(), &tracks).unwrap();
    let mut skipped = Replay::new(mix, &tracks).unwrap();
    // Not on an engine step, and not the end of one.
    let to = 48_000 * 12 + 17;
    played.render(&mut vec![0.0; to * 2]).unwrap();
    skipped.skip_to(to as u64).unwrap();
    assert_eq!(
        (played.position(), skipped.position()),
        (to as u64, to as u64)
    );
    skipped.skip_to(5).unwrap();
    assert_eq!(skipped.position(), to as u64);
    let (mut a, mut b) = (vec![0.0; 96_000], vec![0.0; 96_000]);
    played.render(&mut a).unwrap();
    skipped.render(&mut b).unwrap();
    assert!(same(&a, &b));
}

#[test]
fn taking_over_carries_on_without_a_seam_and_replays_exactly() {
    let (tracks, ids) = demo::tracks().unwrap();
    let mix = mix(&tracks, &ids);
    let from = 48_000 * 14 + 100;

    // With no moves of the DJ's own, nothing changes until the mix would have
    // made its next move.
    let mut replay = Replay::new(mix.clone(), &tracks).unwrap();
    let mut whole = vec![0.0; (from + 48_000 * 10) * 2];
    replay.render(&mut whole[..from * 2]).unwrap();
    let (before, mut hands, mut live, mut recorded) = replay.take_over(tracks.clone());
    let next = mix.moves[before.moves.len()].f as usize;
    assert!(next > from && before.moves.len() > 100, "{next}");
    let mut straight = vec![0.0; next * 2];
    let mut replay = Replay::new(mix, &tracks).unwrap();
    replay.render(&mut straight).unwrap();

    // Then other moves are made.
    let (quiet, rest) = whole[from * 2..].split_at_mut((next - from) * 2);
    live.render(quiet);
    hands
        .send(Action::shared(Control::Crossfader, 0.9))
        .unwrap();
    hands
        .send(Action::deck(1, Control::Load, ids[2].as_str()))
        .unwrap();
    hands.send(Action::deck(1, Control::Play, 1.0)).unwrap();
    live.render(rest);
    assert!(same(&whole[..next * 2], &straight));

    let mut saved = Vec::new();
    before.write(&mut saved).unwrap();
    recorded.write(&mut saved).unwrap();
    let new = Mix::read(saved.as_slice()).unwrap();
    assert_eq!(new.moves.len(), before.moves.len() + 3);
    let mut again = vec![0.0; whole.len()];
    let mut replay = Replay::new(new, &tracks).unwrap();
    replay.render(&mut again).unwrap();
    assert!(replay.finished());
    if let Some(f) = proof::first_difference(&whole, &again) {
        panic!("the new mix differs from frame {f}");
    }
}
