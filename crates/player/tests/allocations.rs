//! The sound card's thread must never wait for memory: that is heard as a gap.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use segue_mixlog::{write_line, Action, Control::*, Mix};
use segue_player::{demo, record, Replay, STEP};

thread_local! {
    static WATCHING: Cell<bool> = const { Cell::new(false) };
    static USES: Cell<u64> = const { Cell::new(0) };
}

struct Counting;

fn note() {
    if WATCHING.get() {
        USES.set(USES.get() + 1);
    }
}

// SAFETY: passes everything on to the system allocator unchanged.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        note();
        System.alloc(layout)
    }

    unsafe fn dealloc(&self, p: *mut u8, layout: Layout) {
        note();
        System.dealloc(p, layout)
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

/// How often `f` took or gave back memory.
fn uses(f: impl FnOnce()) -> u64 {
    USES.set(0);
    WATCHING.set(true);
    f();
    WATCHING.set(false);
    USES.get()
}

#[test]
fn playing_and_replaying_never_touch_the_allocator() {
    let (tracks, ids) = demo::tracks().unwrap();
    let (header, mut hands, mut live, mut recorded) = record(48_000, tracks.clone()).unwrap();
    let mut out = Vec::new();
    write_line(&mut out, &header).unwrap();
    let mut sound = [0.0; STEP * 2];

    // Moves that are refused must be as cheap as any other.
    let mut actions = vec![
        Action::deck(1, Seek, 3.0),
        Action::deck(1, Load, "b3:nope"),
        Action::shared(FxType, "nope"),
    ];
    actions.extend(demo::performance(&ids).into_iter().map(|(_, a)| a));
    let mut total = 0;
    for a in actions {
        hands.send(a).unwrap();
        total += uses(|| live.render(&mut sound));
    }
    assert_eq!(total, 0, "while playing");

    recorded.write(&mut out).unwrap();
    assert_eq!(recorded.refused(), 3);
    let mut replay = Replay::new(Mix::read(out.as_slice()).unwrap(), &tracks).unwrap();
    let mut total = 0;
    while !replay.finished() {
        total += uses(|| replay.render(&mut sound).unwrap());
    }
    assert_eq!(total, 0, "while replaying");
}
