//! Choosing another take of a mix's blends, and seeing the two side by side.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use segue_coach::{Change, Retake, Row as Measured};
use slint::{ComponentHandle, Model, VecModel};

use super::ui::{CompareLine, Hands, TakeLine, Takes, Verdict};
use super::{Inner, MixRow, Request, Screen, LEAD};
use crate::clock;
use crate::takes::{Found, Take};

/// What the lists of takes show.
#[derive(Default)]
pub(super) struct Compare {
    /// While the list of other takes is open.
    found: RefCell<Option<Found>>,
    /// The two being compared, the older first, and where in each a line is
    /// about.
    open: RefCell<([u64; 2], Vec<[f64; 2]>)>,
    takes: Rc<VecModel<TakeLine>>,
    lines: Rc<VecModel<CompareLine>>,
}

impl Screen {
    /// Looks for other takes of the mix whose notes are open, as its button
    /// does.
    pub fn open_takes(&self) {
        self.0.ui.invoke_open_takes();
    }

    /// Shows the other takes that were found so far, if they are still wanted.
    pub fn set_takes(&self, found: Found) {
        let inner = &self.0;
        let mut open = inner.compare.found.borrow_mut();
        if open.as_ref().is_some_and(|f| f.mix == found.mix) {
            // The two that are open may compare differently now.
            let mixes = inner.compare.open.borrow().0;
            let again = found.takes.iter().find(|t| t.in_order() == mixes).cloned();
            *open = Some(found);
            drop(open);
            inner.show_takes();
            if let Some(take) = again {
                inner.show_comparison(&take);
            }
        }
    }

    /// The other takes in the list, as a screen reader says them.
    pub fn takes(&self) -> Vec<String> {
        let line = |l: TakeLine| format!("{}, {}, {}", l.title, l.when, l.blends);
        self.0.compare.takes.iter().map(line).collect()
    }

    /// Compares with one of the other takes, as a click on it does.
    pub fn open_take(&self, row: usize) {
        self.0.ui.invoke_open_take(row as i32);
    }

    /// The lines of the comparison that is open, as a screen reader says them.
    pub fn comparison(&self) -> Vec<String> {
        let line = |l: CompareLine| format!("{}. {}. {}. {}", l.name, l.older, l.newer, l.change);
        self.0.compare.lines.iter().map(line).collect()
    }

    /// Replays the older take, 0, or the newer, 1, from what a line of the
    /// comparison is about.
    pub fn replay_take(&self, line: usize, take: usize) {
        let hands = self.0.ui.global::<Hands>();
        hands.invoke_replay_take(line as i32, take as i32);
    }
}

impl Inner {
    pub(super) fn listen_for_takes(self: &Rc<Self>) {
        self.ui.set_takes(self.compare.takes.clone().into());
        self.ui.set_compared(self.compare.lines.clone().into());
        let hands = self.ui.global::<Hands>();
        let weak = Rc::downgrade(self);
        hands.on_open_takes(move || {
            let Some(me) = weak.upgrade() else { return };
            let Some(mix) = me.noted.borrow().as_ref().map(|n| n.0) else {
                return;
            };
            *me.compare.found.borrow_mut() = Some(Found {
                mix,
                looking: true,
                ..Found::default()
            });
            me.show_takes();
            if let Some(mix) = me.row_of(mix) {
                me.ask(Request::Takes { mix });
            }
        });
        let weak = Rc::downgrade(self);
        hands.on_close_takes(move || {
            let Some(me) = weak.upgrade() else { return };
            *me.compare.found.borrow_mut() = None;
            *me.compare.open.borrow_mut() = Default::default();
            me.ask(Request::StopTakes);
        });
        let weak = Rc::downgrade(self);
        hands.on_open_take(move |row| {
            let Some(me) = weak.upgrade() else { return };
            let take = me.compare.found.borrow().as_ref().and_then(|f| {
                let row = usize::try_from(row).ok()?;
                f.takes.get(row).cloned()
            });
            if let Some(take) = take {
                me.show_comparison(&take);
            }
        });
        let weak = Rc::downgrade(self);
        hands.on_replay_take(move |line, take| {
            let Some(me) = weak.upgrade() else { return };
            let (Ok(line), Ok(take)) = (usize::try_from(line), usize::try_from(take)) else {
                return;
            };
            let place = {
                let open = me.compare.open.borrow();
                let mix = open.0.get(take).copied();
                mix.zip(open.1.get(line).and_then(|at| at.get(take)).copied())
            };
            // Remarks aren't about any place.
            if let Some((mix, at)) = place.filter(|p| p.1.is_finite()) {
                me.replay_from(mix, at);
            }
        });
    }

    /// Where a mix is in the list now, by its [`MixRow::id`].
    fn row_of(&self, id: u64) -> Option<usize> {
        self.mixes.borrow().iter().position(|m| m.id == id)
    }

    /// Replays a mix from just before something in it.
    pub(super) fn replay_from(&self, id: u64, at: f64) {
        // The list may have changed since it was asked for.
        if let Some(mix) = self.row_of(id) {
            let from = (at - LEAD).max(0.0);
            self.skipping.set(Some((from, Instant::now())));
            self.ask(Request::Replay { mix, from });
        }
    }

    fn mix(&self, id: u64) -> MixRow {
        let row = self.row_of(id);
        row.map_or_else(MixRow::default, |i| self.mixes.borrow()[i].clone())
    }

    /// Fills the list of other takes. Call it when a mix gets another title
    /// too.
    pub(super) fn show_takes(&self) {
        let found = self.compare.found.borrow();
        let Some(found) = found.as_ref() else { return };
        let line = |take: &Arc<Take>| {
            let other = self.mix(take.mixes[1]);
            TakeLine {
                title: other.title.into(),
                when: other.when.into(),
                blends: in_both(&take.comparison.blends).into(),
            }
        };
        let lines: Vec<_> = found.takes.iter().map(line).collect();
        // Only what is new, so that the rows already there stay as they are.
        let shown = &self.compare.takes;
        let same = shown.iter().zip(&lines).take_while(|(a, b)| a == *b);
        let same = same.count();
        while shown.row_count() > same {
            shown.remove(same);
        }
        shown.extend(lines.into_iter().skip(same));

        let mut title = format!("Other takes of {}", self.mix(found.mix).title);
        if found.failed > 0 {
            let mixes = if found.failed == 1 { "mix" } else { "mixes" };
            title = format!("{title}. {} {mixes} couldn't be checked", found.failed);
        } else if found.looking && !found.takes.is_empty() {
            title = format!("{title}, still looking");
        }
        self.ui.set_looking(Takes {
            title: title.into(),
            looking: found.looking,
            help: if found.looking {
                "Segue listens to every mix with the same tracks. You can keep mixing meanwhile."
            } else {
                "Record the same two tracks again, in the same order. Then compare the two mixes here."
            }
            .into(),
            ..self.ui.get_looking()
        });
    }

    fn show_comparison(&self, take: &Take) {
        let mixes = take.in_order();
        let (places, lines): (Vec<_>, Vec<_>) = take
            .comparison
            .blends
            .iter()
            .flat_map(lines)
            .chain(remarks(take.comparison.left))
            .unzip();
        *self.compare.open.borrow_mut() = (mixes, places);
        // The rows already there stay as they are if nothing changed.
        if !self.compare.lines.iter().eq(lines.iter().cloned()) {
            self.compare.lines.set_vec(lines);
        }
        let [older, newer] = mixes.map(|m| self.mix(m));
        self.ui.set_looking(Takes {
            older: older.when.into(),
            newer: newer.when.into(),
            comparing: format!("Comparing {} with {}", older.title, newer.title).into(),
            ..self.ui.get_looking()
        });
    }
}

/// The blends two mixes have in common, such as "Night Bus into Glass Floor".
fn in_both(blends: &[Retake]) -> String {
    match blends {
        [] => String::new(),
        [one] => format!("{} into {}", one.from, one.to),
        [first, rest @ ..] => {
            format!("{} into {} and {} more", first.from, first.to, rest.len())
        }
    }
}

/// A blend as lines of text, and when in each take a line is about.
fn lines(blend: &Retake) -> Vec<([f64; 2], CompareLine)> {
    let heading = CompareLine {
        heading: true,
        name: format!("{} into {}", blend.from, blend.to).into(),
        change: blend.summary.as_str().into(),
        ..CompareLine::default()
    };
    let line = |row: &Measured| {
        let [older, newer] = row.did.each_ref().map(|d| d.as_str().into());
        let [older_at, newer_at] = row.at.map(|at| clock::minutes(at).into());
        let line = CompareLine {
            heading: false,
            name: row.measure.name().into(),
            older,
            newer,
            older_at,
            newer_at,
            change: row.word.into(),
            verdict: match row.change {
                Change::Better => Verdict::Better,
                Change::Worse => Verdict::Worse,
                _ => Verdict::None,
            },
        };
        (row.at, line)
    };
    let mut lines = vec![(blend.at, heading)];
    lines.extend(blend.rows.iter().map(line));
    lines
}

/// Says which blends weren't compared.
fn remarks(left: [usize; 2]) -> Vec<([f64; 2], CompareLine)> {
    let remark = |(n, which): (usize, &str)| {
        let blends = if n == 1 { "blend" } else { "blends" };
        let name = format!("The {which} take has {n} more {blends} like these, not compared");
        let line = CompareLine {
            name: name.into(),
            ..CompareLine::default()
        };
        // There is nowhere to replay it from.
        ([f64::NAN; 2], line)
    };
    let left = left.into_iter().zip(["older", "newer"]);
    left.filter(|l| l.0 > 0).map(remark).collect()
}
