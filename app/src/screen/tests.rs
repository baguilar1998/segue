use i_slint_backend_testing::{
    init_no_event_loop, mock_elapsed_time, AccessibleRole, ElementHandle,
};
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::LogicalPosition;

use segue_coach::compare;
use segue_mixlog::Value;

use crate::takes::{Found, Take};

use super::*;

type Asked = Rc<RefCell<Vec<Request>>>;

/// A screen without a window, and what it has asked for.
fn screen() -> (Screen, Asked) {
    init_no_event_loop();
    let asked = Asked::default();
    let screen = Screen::new({
        let asked = asked.clone();
        move |r| asked.borrow_mut().push(r)
    })
    .unwrap();
    screen
        .window()
        .set_size(slint::LogicalSize::new(1440.0, 900.0));
    screen.0.ui.show().unwrap();
    (screen, asked)
}

fn track() -> Arc<TrackInfo> {
    Arc::new(TrackInfo {
        title: "Night Bus".into(),
        artist: "Mara Voss".into(),
        key: "8A".into(),
        bpm: 120.0,
        duration: 200.0,
        waveform: vec![[90, 60, 30, 100]; 20_000],
        bins_per_second: 100.0,
        beats: (0..400).map(|b| f64::from(b) * 0.5).collect(),
        sections: Vec::new(),
    })
}

fn deck() -> DeckView {
    DeckView {
        loaded: true,
        tempo: 1.0,
        trim: 0.5,
        ..DeckView::default()
    }
}

fn show(screen: &Screen, deck: &DeckView, status: &Status) {
    let decks = [
        deck.clone(),
        DeckView {
            tempo: 1.0,
            ..DeckView::default()
        },
    ];
    screen.update(&decks, &MixerView::default(), status);
    // Lets the window notice, as the event loop would.
    mock_elapsed_time(Duration::from_millis(1));
}

fn find(screen: &Screen, label: &str) -> ElementHandle {
    // Not the words on a button, which can be the same as its name.
    let is_control = |e: &ElementHandle| {
        !matches!(
            e.accessible_role(),
            None | Some(AccessibleRole::None | AccessibleRole::Text)
        )
    };
    let found: Vec<_> = ElementHandle::find_by_accessible_label(&screen.0.ui, label)
        .filter(is_control)
        .collect();
    assert_eq!(found.len(), 1, "elements called {label}");
    found.into_iter().next().unwrap()
}

fn click(screen: &Screen, label: &str) {
    find(screen, label).mock_single_click(PointerEventButton::Left);
}

fn on(deck: u8, control: Control, value: f64) -> Request {
    Request::Action(Action::deck(deck, control, value))
}

#[test]
fn clicking_play_asks_to_play_or_pause() {
    let (screen, asked) = screen();
    screen.set_track(1, Some(track()));
    show(&screen, &deck(), &Status::default());
    click(&screen, "Deck 1 play");
    assert_eq!(asked.take(), [on(1, Control::Play, 1.0)]);

    // It only changes once the engine says so.
    let playing = DeckView {
        playing: true,
        ..deck()
    };
    show(&screen, &playing, &Status::default());
    click(&screen, "Deck 1 pause");
    assert_eq!(asked.take(), [on(1, Control::Play, 0.0)]);
    // Deck 2 is empty, so its buttons do nothing.
    click(&screen, "Deck 2 play");
    assert_eq!(asked.take(), []);
}

#[test]
fn cue_goes_down_and_up() {
    let (screen, asked) = screen();
    screen.set_track(1, Some(track()));
    show(&screen, &deck(), &Status::default());
    click(&screen, "Deck 1 cue");
    assert_eq!(
        asked.take(),
        [on(1, Control::Cue, 1.0), on(1, Control::Cue, 0.0)]
    );
}

#[test]
fn a_dragged_knob_stays_with_the_hand() {
    let (screen, asked) = screen();
    screen.set_track(1, Some(track()));
    show(&screen, &deck(), &Status::default());
    let knob = find(&screen, "Deck 1 trim");
    let (at, size) = (knob.absolute_position(), knob.size());
    let (x, y) = (at.x + size.width / 2.0, at.y + size.height / 2.0);
    let send = |e| screen.window().dispatch_event(e);
    let button = PointerEventButton::Left;
    use slint::platform::WindowEvent::*;
    send(PointerMoved {
        position: LogicalPosition::new(x, y),
    });
    send(PointerPressed {
        position: LogicalPosition::new(x, y),
        button,
    });
    // Up by a fifth of the knob's travel.
    send(PointerMoved {
        position: LogicalPosition::new(x, y - 30.0),
    });
    assert_eq!(asked.take(), [on(1, Control::Trim, 0.7)]);

    // The engine still has the old value, then a controller sends another.
    show(
        &screen,
        &DeckView {
            trim: 0.1,
            ..deck()
        },
        &Status::default(),
    );
    assert_eq!(knob.accessible_value().unwrap(), "70%");
    send(PointerReleased {
        position: LogicalPosition::new(x, y - 30.0),
        button,
    });
    mock_elapsed_time(Duration::from_millis(400));
    assert_eq!(knob.accessible_value().unwrap(), "10%");
}

#[test]
fn space_plays_deck_1() {
    let (screen, asked) = screen();
    screen.set_track(1, Some(track()));
    show(&screen, &deck(), &Status::default());
    screen
        .window()
        .dispatch_event(slint::platform::WindowEvent::WindowActiveChanged(true));
    let space = || {
        let text: SharedString = " ".into();
        let window = screen.window();
        window.dispatch_event(slint::platform::WindowEvent::KeyPressed { text: text.clone() });
        window.dispatch_event(slint::platform::WindowEvent::KeyReleased { text });
    };
    space();
    assert_eq!(asked.take(), [on(1, Control::Play, 1.0)]);
    // In the search box it is a space, until the DJ goes back to the decks.
    let found: Vec<_> =
        ElementHandle::find_by_element_id(&screen.0.ui, "Library::search").collect();
    found[0].mock_single_click(PointerEventButton::Left);
    space();
    assert_eq!(asked.take(), [Request::Search(" ".into())]);
    click(&screen, "Deck 1 sync");
    asked.take();
    space();
    assert_eq!(asked.take(), [on(1, Control::Play, 1.0)]);
}

#[test]
fn clicks_on_waveforms_seek() {
    let (screen, asked) = screen();
    screen.set_track(1, Some(track()));
    show(
        &screen,
        &DeckView {
            seconds: 50.0,
            ..deck()
        },
        &Status::default(),
    );
    show(
        &screen,
        &DeckView {
            seconds: 50.0,
            ..deck()
        },
        &Status::default(),
    );
    // The middle of the overview is the middle of the track.
    click(&screen, "Deck 1 place in the track");
    let [Request::Action(a)] = &asked.take()[..] else {
        panic!()
    };
    let Value::Number(to) = a.value else { panic!() };
    assert_eq!(a.control, Control::Seek);
    assert!((to - 100.0).abs() < 1.0, "{to}");
    // And the middle of the scrolling one is where the deck is.
    click(&screen, "Deck 1 waveform. Click to move.");
    let [Request::Action(a)] = &asked.take()[..] else {
        panic!()
    };
    let Value::Number(to) = a.value else { panic!() };
    assert!((to - 50.0).abs() < 0.05, "{to}");
}

fn rows(n: usize) -> Vec<Row> {
    let row = |i| Row {
        title: format!("Track {i}"),
        bpm: Some(128.0),
        ..Row::default()
    };
    (0..n).map(row).collect()
}

#[test]
fn tracks_load_onto_decks_that_are_not_playing() {
    let (screen, asked) = screen();
    screen.set_track(1, Some(track()));
    screen.set_rows(rows(20_000));
    let playing = DeckView {
        playing: true,
        ..deck()
    };
    show(&screen, &playing, &Status::default());
    click(&screen, "Load Track 2 to deck 2");
    assert_eq!(asked.take(), [Request::Load { deck: 2, row: 2 }]);
    click(&screen, "Load Track 2 to deck 1");
    assert_eq!(asked.take(), []);
    assert_eq!(
        screen.0.ui.get_notice(),
        "Deck 1 is playing. Pause it before loading."
    );
}

#[test]
fn the_browse_knob_moves_the_choice() {
    let (screen, _) = screen();
    assert_eq!(screen.selected(), None);
    screen.move_selection(1);
    assert_eq!(screen.selected(), None);
    screen.set_rows(rows(100));
    screen.move_selection(1);
    assert_eq!(screen.selected(), Some(0));
    screen.move_selection(30);
    assert_eq!(screen.selected(), Some(30));
    screen.move_selection(-500);
    assert_eq!(screen.selected(), Some(0));
    screen.show_mixes();
    assert_eq!(screen.selected(), None);
}

fn mixes() -> Vec<MixRow> {
    // Two mixes may have the same title.
    let mix = |id, title: &str| MixRow {
        id,
        title: title.into(),
        when: "Today".into(),
        tracks: "Night Bus".into(),
        length: Some(100.0),
    };
    vec![mix(7, "Warm-up"), mix(9, "Late one"), mix(4, "Late one")]
}

#[test]
fn a_replay_locks_the_decks_until_taken_over() {
    let (screen, asked) = screen();
    screen.set_track(1, Some(track()));
    screen.set_mixes(mixes());
    screen.show_mixes();
    show(&screen, &deck(), &Status::default());
    click(&screen, "Replay Warm-up");
    assert_eq!(asked.take(), [Request::Replay { mix: 0, from: 0.0 }]);

    let replaying = Status {
        replay: Some(Replaying {
            id: 4,
            title: "Late one".into(),
            at: 10.0,
            length: 100.0,
        }),
        ..Status::default()
    };
    show(&screen, &deck(), &replaying);
    show(&screen, &deck(), &replaying);
    click(&screen, "Deck 1 play");
    find(&screen, "Deck 1 trim").invoke_accessible_increment_action();
    assert_eq!(asked.take(), []);
    assert!(screen.0.ui.get_notice().contains("Take over"));

    click(&screen, "Place in the mix");
    let seek = asked.take();
    let [Request::Replay { mix: 2, from }] = seek[..] else {
        panic!("{seek:?}")
    };
    assert!((from - 50.0).abs() < 1.0, "{from}");
    click(&screen, "Take over from here");
    click(&screen, "Stop replay");
    assert_eq!(asked.take(), [Request::TakeOver, Request::StopReplay]);

    show(&screen, &deck(), &Status::default());
    show(&screen, &deck(), &Status::default());
    click(&screen, "Deck 1 play");
    assert_eq!(asked.take(), [on(1, Control::Play, 1.0)]);
}

#[test]
fn mixes_are_renamed_in_place() {
    let (screen, asked) = screen();
    screen
        .window()
        .dispatch_event(slint::platform::WindowEvent::WindowActiveChanged(true));
    screen.set_mixes(mixes());
    screen.show_mixes();
    show(&screen, &deck(), &Status::default());
    click(&screen, "Rename Warm-up");
    mock_elapsed_time(Duration::from_millis(1));
    for text in ["F", "r", "i", "\n"] {
        let text = SharedString::from(text);
        screen
            .window()
            .dispatch_event(slint::platform::WindowEvent::KeyPressed { text });
    }
    mock_elapsed_time(Duration::from_millis(1));
    assert_eq!(
        asked.take(),
        [Request::RenameMix {
            mix: 0,
            title: "Fri".into()
        }]
    );
}

#[test]
fn the_chosen_mix_is_exported() {
    let (screen, asked) = screen();
    show(&screen, &deck(), &Status::default());
    let button = "Export the chosen mix as an audio file";
    let shown = |label: &str| {
        let mut all = ElementHandle::find_by_accessible_label(&screen.0.ui, label);
        all.any(|e| e.size().width > 0.0)
    };
    screen.show_mixes();
    show(&screen, &deck(), &Status::default());
    assert!(!shown(button), "there is nothing to export");
    let mut list = mixes();
    list[1].title = "Later one".into();
    screen.set_mixes(list);
    show(&screen, &deck(), &Status::default());
    click(&screen, button);
    assert_eq!(asked.take(), []);
    assert!(screen.0.ui.get_notice().contains("Click a mix"));
    click(&screen, "Later one, Today, 1:40");
    click(&screen, button);
    assert_eq!(asked.take(), [Request::Export { mix: 1 }]);

    let with = |words: &str, done| Status {
        export: Some(Exporting {
            words: words.into(),
            done,
        }),
        ..Status::default()
    };
    mock_elapsed_time(NOTICE);
    show(
        &screen,
        &deck(),
        &with("Exporting Later one, 42%", Some(42)),
    );
    assert!(shown("Exporting Later one, 42%"));
    click(&screen, "Cancel the export");
    assert_eq!(asked.take(), [Request::CancelExport]);
    let saved = "Saved as Later one.wav in the folder Music";
    show(&screen, &deck(), &with(saved, None));
    assert!(shown(saved));
    find(&screen, button);
    // Also for a DJ who has gone on to look for a track.
    click(&screen, "Show Tracks");
    show(&screen, &deck(), &with(saved, None));
    assert!(shown(saved) && !shown(button));
}

#[test]
fn a_mix_is_joined_to_the_one_picked_before_it() {
    let (screen, asked) = screen();
    let mut list = mixes();
    list[1].title = "Later one".into();
    screen.set_mixes(list);
    screen.show_mixes();
    show(&screen, &deck(), &Status::default());
    click(&screen, "Join another mix to Warm-up");
    click(&screen, "Cancel joining");
    click(&screen, "Join another mix to Warm-up");
    assert_eq!(asked.take(), []);
    click(&screen, "Add Later one");
    let join = Request::Join {
        first: 0,
        second: 1,
    };
    assert_eq!(asked.take(), [join]);
    // It starts over, and does so too when the list changes.
    click(&screen, "Join another mix to Warm-up");
    screen.set_mixes(mixes()[..2].to_vec());
    show(&screen, &deck(), &Status::default());
    click(&screen, "Join another mix to Warm-up");
    assert_eq!(asked.take(), []);
}

#[test]
fn notes_replay_the_mix_from_just_before() {
    let (screen, asked) = screen();
    screen.set_mixes(mixes());
    screen.show_mixes();
    show(&screen, &deck(), &Status::default());
    // Two mixes have the same title, so by its place.
    screen.open_notes(1);
    assert_eq!(asked.take(), [Request::Notes { mix: 1 }]);
    show(&screen, &deck(), &Status::default());
    assert!(screen.0.ui.get_measuring());

    let note = segue_coach::Note {
        about: segue_coach::About::Bass,
        at: 75.0,
        what: "Both basslines played together for 16 s".into(),
        hint: "Swap them".into(),
        help: segue_coach::Help {
            why: "It sounds muddy.",
            how: "Use the low knobs.",
        },
    };
    let blend = |notes| Blend {
        from: "Night Bus".into(),
        to: "Glass Floor".into(),
        sounds: Default::default(),
        start: 2.0,
        end: 90.0,
        facts: segue_coach::Facts {
            bass: Some(segue_coach::Bass::default()),
            ..segue_coach::Facts::default()
        },
        notes,
    };
    let blends = Arc::new(vec![blend(vec![note]), blend(Vec::new())]);
    // The notes on another mix, asked for before.
    screen.set_notes(7, Some(blends.clone()));
    assert_eq!(screen.0.notes.row_count(), 0);
    screen.set_notes(9, Some(blends));
    show(&screen, &deck(), &Status::default());
    let lines: Vec<_> = screen
        .0
        .notes
        .iter()
        .map(|l| (l.at, l.what, l.hint))
        .collect();
    let line = |at: &str, what: &str, hint: &str| (at.into(), what.into(), hint.into());
    assert_eq!(
        lines,
        [
            line(
                "0:02",
                "Night Bus into Glass Floor",
                "88 s long, beats, start, volume and effects not measured"
            ),
            line(
                "1:15",
                "Both basslines played together for 16 s",
                "Swap them"
            ),
            line(
                "0:02",
                "Night Bus into Glass Floor",
                "88 s long, beats, start, volume and effects not measured"
            ),
            line("0:02", "Nothing stood out in the basslines", ""),
        ]
    );
    let explained: Vec<_> = screen.0.notes.iter().map(|l| (l.why, l.how)).collect();
    let help = ("It sounds muddy.".into(), "Use the low knobs.".into());
    assert_eq!(explained[1], help);
    assert!(explained[2..].iter().all(|l| l.0.is_empty()));
    find(&screen, "1:15, Both basslines played together for 16 s. Swap them. It sounds muddy. Use the low knobs.");
    // The list has changed since, and the mix is now the first.
    screen.set_mixes(mixes()[1..].to_vec());
    show(&screen, &deck(), &Status::default());
    click(
        &screen,
        "Replay from 1:15, Both basslines played together for 16 s",
    );
    assert_eq!(asked.take(), [Request::Replay { mix: 0, from: 71.0 }]);
    // Not from before the start.
    find(&screen, "0:02, Nothing stood out in the basslines").invoke_accessible_default_action();
    assert_eq!(asked.take(), [Request::Replay { mix: 0, from: 0.0 }]);

    click(&screen, "Back to mixes");
    screen.set_mixes(mixes());
    show(&screen, &deck(), &Status::default());
    click(&screen, "Notes on Warm-up");
    assert_eq!(asked.take(), [Request::Notes { mix: 0 }]);
    // It couldn't be measured, so there is nothing to look at.
    screen.set_notes(7, None);
    show(&screen, &deck(), &Status::default());
    click(&screen, "Replay Warm-up");
    assert_eq!(asked.take(), [Request::Replay { mix: 0, from: 0.0 }]);
}

/// The first mix in the list, 7, with an older take, 4, and a newer one, 9.
fn found(looking: bool) -> Found {
    let blend = |start, together| Blend {
        from: "Night Bus".into(),
        to: "Glass Floor".into(),
        sounds: ["1", "2"].map(String::from),
        start,
        end: start + 30.0,
        facts: segue_coach::Facts {
            bass: Some(segue_coach::Bass {
                together,
                longest: together,
                at: start + 5.0,
            }),
            ..segue_coach::Facts::default()
        },
        notes: Vec::new(),
    };
    let own = [blend(20.0, 12.0)];
    let take = |mix, comparison| {
        Arc::new(Take {
            mixes: [7, mix],
            comparison,
        })
    };
    Found {
        mix: 7,
        takes: vec![
            take(9, compare(&own, &[blend(1.0, 0.0), blend(60.0, 0.0)])),
            take(4, compare(&[blend(40.0, 0.0)], &own)),
        ],
        looking,
        failed: 0,
    }
}

#[test]
fn a_take_is_compared_with_another_side_by_side() {
    let (screen, asked) = screen();
    screen.set_mixes(mixes());
    screen.show_mixes();
    screen.open_notes(0);
    show(&screen, &deck(), &Status::default());
    let count = |label: &str| {
        let ui = &screen.0.ui;
        let buttons = ElementHandle::find_by_accessible_label(ui, label);
        let is_button = |e: &ElementHandle| e.accessible_role() == Some(AccessibleRole::Button);
        buttons.filter(is_button).count()
    };
    screen.set_notes(7, Some(Arc::default()));
    show(&screen, &deck(), &Status::default());
    // Without a blend there is nothing to compare.
    assert_eq!(count("Compare with another take"), 0);
    screen.set_notes(7, Some(Arc::new(vec![own_blend()])));
    show(&screen, &deck(), &Status::default());
    asked.take();
    click(&screen, "Compare with another take");
    assert_eq!(asked.take(), [Request::Takes { mix: 0 }]);
    assert!(screen.0.ui.get_looking().looking);

    // What was found for another mix, asked for before.
    screen.set_takes(Found {
        mix: 4,
        ..found(true)
    });
    assert_eq!(screen.takes(), [""; 0]);
    screen.set_takes(found(true));
    show(&screen, &deck(), &Status::default());
    let both = "Night Bus into Glass Floor";
    assert_eq!(
        screen.takes(),
        [
            format!("Late one, Today, {both}"),
            format!("Late one, Today, {both}")
        ]
    );

    let title = |failed| {
        screen.set_takes(Found {
            failed,
            ..found(false)
        });
        screen.0.ui.get_looking().title
    };
    assert_eq!(title(0), "Other takes of Warm-up");
    assert_eq!(
        title(2),
        "Other takes of Warm-up. 2 mixes couldn't be checked"
    );

    // An older one goes on the left, whichever was opened first.
    screen.open_take(1);
    show(&screen, &deck(), &Status::default());
    let looking = screen.0.ui.get_looking();
    assert_eq!(looking.comparing, "Comparing Late one with Warm-up");
    let lines = screen.comparison();
    assert_eq!(
        lines[..2],
        [
            format!("{both}. . . Basslines overlap longer"),
            "Basslines. Never overlapped. Overlapped for 12 s. Worse".into(),
        ]
    );
    assert_eq!(lines.len(), 9);
    find(
        &screen,
        "Basslines. Older: Never overlapped. Newer: Overlapped for 12 s. Worse",
    );
    // More may be found while this is open.
    screen.set_takes(found(false));
    show(&screen, &deck(), &Status::default());
    assert_eq!(screen.0.ui.get_looking().comparing, looking.comparing);

    // Each side replays its own take, though the list has changed since.
    let mut moved = mixes();
    moved.reverse();
    screen.set_mixes(moved);
    show(&screen, &deck(), &Status::default());
    asked.take();
    click(
        &screen,
        "Replay the older take from 0:40, Basslines: Never overlapped",
    );
    click(
        &screen,
        "Replay the newer take from 0:25, Basslines: Overlapped for 12 s",
    );
    let replay = |mix, from| Request::Replay { mix, from };
    assert_eq!(asked.take(), [replay(0, 36.0), replay(2, 21.0)]);

    // One step back at a time, with the button or with Escape.
    click(&screen, "Back to takes");
    show(&screen, &deck(), &Status::default());
    screen.open_take(0);
    show(&screen, &deck(), &Status::default());
    assert!(screen.comparison()[1].ends_with("Overlapped for 12 s. Never overlapped. Better"));
    // The newer take has the blend once more, and that isn't from anywhere.
    let last = screen.comparison().len() - 1;
    assert!(screen.comparison()[last].starts_with("The newer take has 1 more blend"));
    screen.replay_take(last, 1);
    assert_eq!(asked.take(), []);
    press(&screen, Key::Escape);
    assert_eq!(count("Back to notes"), 1);
    press(&screen, Key::Escape);
    assert_eq!(asked.take(), [Request::StopTakes]);
    assert_eq!(count("Back to mixes"), 1);
    // It is too late for these.
    screen.set_takes(found(false));
    press(&screen, Key::Escape);
    assert_eq!(count("Back to mixes"), 0);
}

#[test]
fn the_last_line_of_a_comparison_comes_into_view() {
    let (screen, _) = screen();
    let size = slint::LogicalSize::new(1180.0, 740.0);
    screen.window().set_size(size);
    show(&screen, &deck(), &Status::default());
    screen.set_mixes(mixes());
    screen.show_mixes();
    screen.open_notes(0);
    screen.set_notes(7, Some(Arc::new(vec![own_blend()])));
    screen.open_takes();
    screen.set_takes(found(false));
    screen.open_take(0);
    show(&screen, &deck(), &Status::default());
    let lines = screen.comparison().len() as i32;
    for by in [1, lines - 1] {
        screen.move_selection(by);
        show(&screen, &deck(), &Status::default());
    }
    let last = "The newer take has 1 more blend like these, not compared";
    let last = find(&screen, last);
    let bottom = last.absolute_position().y + last.size().height;
    // There is a margin of a few pixels under the list.
    assert!((700.0..=732.0).contains(&bottom), "{bottom}");
}

#[test]
fn takes_are_compared_with_the_keyboard_alone() {
    let (screen, asked) = screen();
    screen.set_mixes(mixes());
    screen.show_mixes();
    screen.open_notes(0);
    screen.set_notes(7, Some(Arc::new(vec![own_blend()])));
    show(&screen, &deck(), &Status::default());
    asked.take();
    // Backwards from the decks: a button on each of the two notes, their list
    // and the way back.
    for _ in 0..5 {
        press(&screen, Key::Backtab);
    }
    press(&screen, Key::Return);
    assert_eq!(asked.take(), [Request::Takes { mix: 0 }]);
    screen.set_takes(found(false));
    show(&screen, &deck(), &Status::default());
    press(&screen, Key::DownArrow);
    press(&screen, Key::DownArrow);
    press(&screen, Key::Return);
    assert_eq!(screen.comparison().len(), 9);
    show(&screen, &deck(), &Status::default());
    asked.take();
    // The second line, on the newer side and then the older.
    for key in [
        Key::DownArrow,
        Key::DownArrow,
        Key::Return,
        Key::LeftArrow,
        Key::Return,
    ] {
        press(&screen, key);
    }
    let replay = |mix, from| Request::Replay { mix, from };
    assert_eq!(asked.take(), [replay(0, 21.0), replay(2, 36.0)]);
}

/// A blend to have notes on.
fn own_blend() -> Blend {
    Blend {
        from: "Night Bus".into(),
        to: "Glass Floor".into(),
        sounds: Default::default(),
        start: 20.0,
        end: 50.0,
        facts: segue_coach::Facts::default(),
        notes: Vec::new(),
    }
}

fn press(screen: &Screen, key: Key) {
    let text: SharedString = key.into();
    let window = screen.window();
    window.dispatch_event(WindowEvent::WindowActiveChanged(true));
    window.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    window.dispatch_event(WindowEvent::KeyReleased { text });
    mock_elapsed_time(Duration::from_millis(1));
}

#[test]
fn the_sound_output_is_chosen_from_a_list() {
    let (screen, asked) = screen();
    let status = Status {
        output: "DDJ-FLX4".into(),
        outputs: vec!["DDJ-FLX4".into(), "MacBook Pro Speakers".into()],
        ..Status::default()
    };
    show(&screen, &deck(), &status);
    click(&screen, "Sound output");
    // Something else changes while the list is open.
    let scanning = Some("Reading 1 of 2 tracks".into());
    show(&screen, &deck(), &Status { scanning, ..status });
    click(&screen, "Play through MacBook Pro Speakers");
    assert_eq!(
        asked.take(),
        [Request::Output("MacBook Pro Speakers".into())]
    );
    let left =
        ElementHandle::find_by_accessible_label(&screen.0.ui, "Play through MacBook Pro Speakers");
    assert_eq!(left.count(), 0, "the list closes");
}

#[test]
fn sections_say_what_plays_in_them() {
    let (screen, _) = screen();
    let mut track = (*track()).clone();
    let section = |start, end, name: &str, bass| Section {
        start,
        end,
        name: name.into(),
        drums: true,
        bass,
        ..Section::default()
    };
    track.sections = vec![
        section(0.0, 50.0, "Intro", false),
        section(50.0, 200.0, "Drop", true),
    ];
    screen.set_track(1, Some(Arc::new(track)));
    let parts: Vec<_> = screen.0.ui.get_parts_one().iter().collect();
    assert_eq!(parts[0].playing, "Drums only");
    assert_eq!(parts[1].playing, "Drums and bass");
    assert_eq!((parts[1].from, parts[1].share), (0.25, 0.75));
    screen.set_track(1, None);
    assert_eq!(screen.0.ui.get_parts_one().row_count(), 0);
}

#[test]
fn suggestions_show_until_a_replay_starts() {
    let (screen, _) = screen();
    let mut song = (*track()).clone();
    let section = |start, end, bass| Section {
        start,
        end,
        name: "Drop".into(),
        drums: true,
        bass,
        ..Section::default()
    };
    song.sections = vec![section(0.0, 160.0, true), section(160.0, 200.0, false)];
    let song = Arc::new(song);
    screen.set_track(1, Some(song.clone()));
    screen.set_track(2, Some(song));
    let playing = DeckView {
        playing: true,
        seconds: 120.0,
        volume: 1.0,
        ..deck()
    };
    let update = |status: &Status| {
        let decks = [playing.clone(), deck()];
        screen.update(&decks, &MixerView::default(), status);
        screen.0.ui.get_suggestion()
    };
    assert_eq!(
        update(&Status::default()),
        "Start deck 2 in 20 bars, when deck 1 loses its bass"
    );
    let replay = Some(Replaying::default());
    assert_eq!(
        update(&Status {
            replay,
            ..Status::default()
        }),
        ""
    );
    screen.set_track(2, None);
    assert_eq!(update(&Status::default()), "");
}

#[test]
fn meters_light_up_in_steps() {
    assert_eq!(lamps(0.0, 14), 0);
    assert_eq!(lamps(f64::NAN, 14), 0);
    assert_eq!(lamps(1.0, 14), 14);
    assert_eq!(lamps(0.85, 14), 13);
    assert_eq!(lamps(0.5, 14), 12);
    assert_eq!(lamps(0.0001, 14), 0);
}

#[test]
fn loops_match_their_buttons() {
    assert_eq!(loop_size(2.0, 120.0), 4);
    assert_eq!(loop_size(0.125, 120.0), 0);
    assert_eq!(loop_size(1.4, 120.0), -1);
    assert_eq!(loop_size(1.0, 0.0), -1);
}

#[test]
fn effect_lengths_step_and_stop_at_the_ends() {
    assert_eq!(next_beats(0.75, true), 1.0);
    assert_eq!(next_beats(0.75, false), 0.5);
    assert_eq!(next_beats(3.0, true), 4.0);
    assert_eq!(next_beats(16.0, true), 16.0);
    assert_eq!(next_beats(0.0625, false), 0.125);
}

#[test]
fn double_clicked_tracks_go_where_nothing_plays() {
    let (empty, paused, playing) = ((false, false), (true, false), (true, true));
    assert_eq!(free_deck([empty, empty]), Some(1));
    assert_eq!(free_deck([paused, empty]), Some(2));
    assert_eq!(free_deck([paused, paused]), Some(1));
    assert_eq!(free_deck([playing, paused]), Some(2));
    assert_eq!(free_deck([playing, playing]), None);
}

fn songs_with_sections() -> Arc<TrackInfo> {
    let section = |start, end, name: &str, bass| Section {
        start,
        end,
        name: name.into(),
        drums: true,
        bass,
        ..Section::default()
    };
    Arc::new(TrackInfo {
        sections: vec![
            section(0.0, 50.0, "Intro", false),
            section(50.0, 150.0, "Drop", true),
            section(150.0, 200.0, "", false),
        ],
        ..(*track()).clone()
    })
}

/// Whether the panel that corrects a section is open.
fn correcting(screen: &Screen) -> bool {
    ElementHandle::find_by_accessible_label(&screen.0.ui, "Call it Drop").count() > 0
}

#[test]
fn a_section_is_corrected_from_its_label() {
    let (screen, asked) = screen();
    let song = songs_with_sections();
    screen.set_track(1, Some(song.clone()));
    let at = |seconds| DeckView { seconds, ..deck() };
    let look = |seconds| {
        // The first settles the sizes.
        show(&screen, &at(seconds), &Status::default());
        show(&screen, &at(seconds), &Status::default());
    };
    look(60.0);
    click(
        &screen,
        "Deck 1 section: Drop, Drums and bass. Click to correct.",
    );
    assert_eq!(asked.take(), [], "opening it doesn't seek");
    assert!(correcting(&screen));
    find(&screen, "Correct the section from 0:50 to 2:30 on deck 1");
    let shown = |label| find(&screen, label).accessible_checked();
    assert_eq!(shown("Call it Drop"), Some(true));
    assert_eq!(shown("Call it Build"), Some(false));
    assert_eq!(shown("Bass plays in this section"), Some(true));
    let undo = || ElementHandle::find_by_accessible_label(&screen.0.ui, "Undo my change").count();
    assert_eq!(undo(), 0, "there is nothing to undo");

    // The track plays on into the next section, and the panel stays.
    look(160.0);
    find(&screen, "Deck 1 section: Drums only. Click to correct.");
    click(&screen, "Call it Build");
    click(&screen, "Bass plays in this section");
    let mine = |change: &dyn Fn(&mut Section)| {
        let mut section = song.sections[1].clone();
        change(&mut section);
        Request::Correct { deck: 1, section }
    };
    assert_eq!(
        asked.take(),
        [
            mine(&|s| s.name = "Build".into()),
            mine(&|s| s.bass = false)
        ]
    );

    // It only changes once it has been kept.
    let mut sections = song.sections.clone();
    sections[1].name = "Build".into();
    sections[1].corrected = true;
    screen.set_sections(1, sections);
    look(60.0);
    assert!(correcting(&screen));
    assert_eq!(shown("Call it Build"), Some(true));
    find(
        &screen,
        "Deck 1 section: Build, Drums and bass. Click to correct.",
    );
    click(&screen, "Undo my change");
    assert_eq!(
        asked.take(),
        [Request::UndoCorrection {
            deck: 1,
            start: 50.0,
            end: 150.0
        }]
    );
    // A click elsewhere only closes it. The next one seeks.
    click(&screen, "Deck 1 waveform. Click to move.");
    assert!(!correcting(&screen));
    assert_eq!(asked.take(), []);
    click(&screen, "Deck 1 waveform. Click to move.");
    assert_eq!(asked.take().len(), 1);
}

#[test]
fn a_section_is_corrected_with_the_keyboard() {
    let (screen, asked) = screen();
    let send = |e| screen.window().dispatch_event(e);
    send(slint::platform::WindowEvent::WindowActiveChanged(true));
    screen.set_track(1, Some(songs_with_sections()));
    show(&screen, &deck(), &Status::default());
    show(&screen, &deck(), &Status::default());
    let press = |key: SharedString| {
        send(slint::platform::WindowEvent::KeyPressed { text: key.clone() });
        send(slint::platform::WindowEvent::KeyReleased { text: key });
        mock_elapsed_time(Duration::from_millis(1));
    };
    let (tab, enter) = (slint::platform::Key::Tab, slint::platform::Key::Return);
    // The label can be reached with Tab, whatever comes before it.
    for _ in 0..12 {
        press(tab.into());
        press(enter.into());
        if correcting(&screen) {
            break;
        }
        press(slint::platform::Key::Escape.into());
    }
    assert!(correcting(&screen));
    asked.take();
    // The first name is next, then the second.
    press(tab.into());
    press(tab.into());
    press(enter.into());
    let [Request::Correct { deck: 1, section }] = &asked.take()[..] else {
        panic!()
    };
    assert_eq!((section.name.as_str(), section.start), ("Verse", 0.0));
    press(slint::platform::Key::Escape.into());
    assert!(!correcting(&screen));
    press(" ".into());
    assert_eq!(asked.take(), [on(1, Control::Play, 1.0)]);
}

#[test]
fn the_panel_closes_when_its_section_goes() {
    let (screen, _) = screen();
    let song = songs_with_sections();
    let open = |status: &Status| {
        screen.set_track(1, Some(song.clone()));
        screen.set_track(2, Some(song.clone()));
        show(&screen, &deck(), status);
        show(&screen, &deck(), status);
        click(
            &screen,
            "Deck 1 section: Intro, Drums only. Click to correct.",
        );
    };
    open(&Status::default());
    screen.set_track(2, None);
    assert!(
        correcting(&screen),
        "the other deck has nothing to do with it"
    );
    screen.set_track(1, Some(song.clone()));
    assert!(!correcting(&screen));

    open(&Status::default());
    screen.set_sections(1, song.sections[..2].to_vec());
    assert!(!correcting(&screen), "it may be another section now");

    open(&Status::default());
    assert!(correcting(&screen));
    let status = Status {
        replay: Some(Replaying::default()),
        ..Status::default()
    };
    show(&screen, &deck(), &status);
    assert!(!correcting(&screen));
    // A replay shows the label, and that is all.
    click(
        &screen,
        "Deck 1 section: Intro, Drums only. Click to correct.",
    );
    assert!(!correcting(&screen));
}
