//! Finds other takes of the blends in a mix, to compare it with.
//!
//! Only measuring a mix shows which blends are in it, and that takes a while.
//! So a [`Sifter`] first reads which tracks the other mixes use, and leaves
//! out those that can't have the same blend. The coach then measures the rest
//! one by one. Notes that are asked for meanwhile wait for one mix, not all.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::Arc;

use segue_booth::Booth;
use segue_coach::{compare, Blend, Comparison};
use segue_mixes::Saved;

/// Two mixes with a blend in common.
#[derive(Clone, Debug, PartialEq)]
pub struct Take {
    /// The one that was looked for, and the one that was found.
    pub mixes: [u64; 2],
    pub comparison: Comparison,
}

impl Take {
    /// The older mix and the newer one, as the comparison has them. A mix's
    /// number is when it was recorded.
    pub fn in_order(&self) -> [u64; 2] {
        let [a, b] = self.mixes;
        [a.min(b), a.max(b)]
    }
}

/// What a search has come to so far.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Found {
    /// The mix that others are looked for to compare with.
    pub mix: u64,
    /// The newest first.
    pub takes: Vec<Arc<Take>>,
    /// There may be more.
    pub looking: bool,
    /// Mixes that couldn't be read or measured.
    pub failed: usize,
}

/// Which of these mixes load both tracks of one of these blends?
pub(crate) struct Sift {
    mix: u64,
    sounds: Vec<[String; 2]>,
    others: Vec<Saved>,
}

pub(crate) struct Sifted {
    mix: u64,
    left: VecDeque<Saved>,
    failed: usize,
}

/// Reads the logs of mixes, on a thread of its own.
pub(crate) struct Sifter {
    pub booth: Arc<Booth>,
    pub closing: Arc<AtomicBool>,
}

impl Sifter {
    pub fn run(self, jobs: &Receiver<Sift>, tell: impl Fn(Sifted)) {
        while let Ok(mut job) = jobs.recv() {
            // Only the last one is still wanted.
            while let Ok(newer) = jobs.try_recv() {
                job = newer;
            }
            tell(self.sift(job));
        }
    }

    fn sift(
        &self,
        Sift {
            mix,
            sounds,
            others,
        }: Sift,
    ) -> Sifted {
        let mut sifted = Sifted {
            mix,
            left: VecDeque::new(),
            failed: 0,
        };
        for saved in others {
            if self.closing.load(Ordering::Relaxed) {
                break;
            }
            let Ok(needs) = self.booth.needs(&saved) else {
                sifted.failed += 1;
                continue;
            };
            let has = |sound: &String| needs.iter().any(|n| n.audio == *sound);
            if sounds.iter().any(|both| both.iter().all(has)) {
                sifted.left.push_back(saved);
            }
        }
        sifted
    }
}

/// What a search needs done next.
pub(crate) enum Next {
    Sift(Sift),
    Measure(Saved),
}

/// The search for mixes to compare one with.
pub(crate) struct Search {
    others: Vec<Saved>,
    /// What was measured in the mix itself.
    blends: Option<Arc<Vec<Blend>>>,
    sifting: bool,
    left: VecDeque<Saved>,
    /// The mix that is being measured for this.
    asked: Option<u64>,
    found: Found,
    /// What the search before this one found, until this one gets there.
    before: Vec<Arc<Take>>,
}

impl Search {
    /// Starts one. The mix itself has to be measured first.
    pub fn new(mix: &Saved, all: &[Saved]) -> Self {
        let other = |m: &&Saved| m.id != mix.id && m.end.is_some();
        Self {
            others: all.iter().filter(other).cloned().collect(),
            blends: None,
            sifting: false,
            left: VecDeque::new(),
            asked: None,
            found: Found {
                mix: mix.id,
                looking: true,
                ..Found::default()
            },
            before: Vec::new(),
        }
    }

    /// Starts over, as the mixes may measure differently now.
    pub fn again(&self, mix: &Saved, all: &[Saved]) -> Self {
        Self {
            before: self.found().takes,
            ..Self::new(mix, all)
        }
    }

    /// The mix that others are looked for to compare with.
    pub fn mix(&self) -> u64 {
        self.found.mix
    }

    pub fn found(&self) -> Found {
        let mut found = self.found.clone();
        if found.looking {
            // Both have the newest first, and this search is that far along.
            let new = |old: &&Arc<Take>| self.found.takes.iter().all(|t| t.mixes != old.mixes);
            found.takes.extend(self.before.iter().filter(new).cloned());
        }
        found
    }

    pub fn looking(&self) -> bool {
        self.found.looking
    }

    /// Whether this mix was only measured for the search, so that the DJ
    /// needn't hear if it went wrong.
    pub fn asked_for(&self, mix: u64) -> bool {
        self.asked == Some(mix)
    }

    /// Takes in a measured mix, which may have nothing to do with this.
    pub fn measured(&mut self, mix: u64, blends: Option<&Arc<Vec<Blend>>>) -> Option<Next> {
        if mix == self.found.mix && self.blends.is_none() {
            let Some(blends) = blends else {
                self.found.looking = false;
                return None;
            };
            self.blends = Some(blends.clone());
            self.sifting = true;
            return Some(Next::Sift(Sift {
                mix,
                sounds: blends.iter().map(|b| b.sounds.clone()).collect(),
                others: std::mem::take(&mut self.others),
            }));
        }
        if !self.asked_for(mix) {
            return None;
        }
        match (&self.blends, blends) {
            (Some(own), Some(other)) => {
                let comparison = if mix < self.found.mix {
                    compare(other, own)
                } else {
                    compare(own, other)
                };
                if !comparison.blends.is_empty() {
                    self.found.takes.push(Arc::new(Take {
                        mixes: [self.found.mix, mix],
                        comparison,
                    }));
                }
            }
            _ => self.found.failed += 1,
        }
        self.next()
    }

    pub fn sifted(&mut self, sifted: Sifted) -> Option<Next> {
        // It may be left over from a search the DJ gave up on.
        if sifted.mix != self.found.mix || !self.sifting {
            return None;
        }
        self.sifting = false;
        self.left = sifted.left;
        self.found.failed = sifted.failed;
        self.next()
    }

    fn next(&mut self) -> Option<Next> {
        let next = self.left.pop_front();
        self.asked = next.as_ref().map(|m| m.id);
        self.found.looking = next.is_some();
        next.map(Next::Measure)
    }
}
