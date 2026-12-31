//! Writes a saved mix to an audio file, on a thread of its own so that the
//! decks, the screen and everything else go on meanwhile.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use opendj_engine::background;
use segue_booth::Booth;
use segue_export::{Exported, Take};
use segue_library::Library;
use segue_mixes::Saved;

use crate::screen::Exporting;
use crate::studio::{thread, tracks_of};

/// Said where the DJ picks a name for the file.
pub const RIGHTS: &str = "The file contains the music itself. Keep it for yourself unless you have the rights to share it.";
/// How long the screen says where the file is.
const SHOW: Duration = Duration::from_secs(30);
/// The longest name offered for a file, without its ending.
const LONGEST: usize = 80;

/// An export that is going on.
struct Job {
    title: String,
    to: PathBuf,
    stop: Arc<AtomicBool>,
    /// In percent.
    done: Arc<AtomicU8>,
    thread: JoinHandle<Result<Option<Exported>, String>>,
}

/// The export that is going on, if there is one, and how the last one went.
#[derive(Default)]
pub struct Exports {
    job: Option<Job>,
    saved: Option<(String, Instant)>,
}

impl Exports {
    /// Starts one, unless there is one already.
    pub fn start(
        &mut self,
        booth: &Arc<Booth>,
        library: &Arc<Library>,
        saved: Saved,
        to: PathBuf,
    ) -> Result<(), String> {
        if self.job.is_some() {
            return Err("Another mix is still being exported".into());
        }
        let end = saved.end.ok_or("This mix is still being recorded")?;
        self.saved = None;
        let stop = Arc::new(AtomicBool::new(false));
        let done = Arc::new(AtomicU8::new(0));
        let title = saved.title.clone();
        let thread = thread("export", {
            let (booth, library) = (booth.clone(), library.clone());
            let (to, stop, done) = (to.clone(), stop.clone(), done.clone());
            move || {
                // The sound card, the screen and the DJ's moves come first.
                background::lower_priority();
                let tracks = tracks_of(&booth, &library, &[&saved])?;
                let mix = booth.shelf().load(&saved).map_err(|e| e.to_string())?;
                let take = Take {
                    mix: &mix,
                    start: saved.start,
                    end,
                };
                segue_export::export(take, &tracks, &to, &stop, |share| {
                    done.store((share * 100.0) as u8, Ordering::Relaxed);
                })
            }
        })?;
        self.job = Some(Job {
            title,
            to,
            stop,
            done,
            thread,
        });
        Ok(())
    }

    /// Gives up on the one that is going on. It takes a moment to notice.
    pub fn cancel(&self) {
        if let Some(job) = &self.job {
            job.stop.store(true, Ordering::Relaxed);
        }
    }

    /// Notices that one is over. Returns what went wrong, if anything did.
    pub fn catch_up(&mut self) -> Option<String> {
        if self.saved.as_ref().is_some_and(|s| s.1.elapsed() > SHOW) {
            self.saved = None;
        }
        let job = self.job.take_if(|job| job.thread.is_finished())?;
        match job.thread.join() {
            Ok(Ok(Some(exported))) => {
                self.saved = Some((saved(&job.to, exported.clipped), Instant::now()));
                None
            }
            Ok(Ok(None)) => None,
            Ok(Err(problem)) => Some(problem),
            Err(_) => Some("The export stopped. No file was written".into()),
        }
    }

    /// What the screen shows.
    pub fn now(&self) -> Option<Exporting> {
        let Some(job) = &self.job else {
            return self.saved.as_ref().map(|(words, _)| Exporting {
                words: words.clone(),
                done: None,
            });
        };
        let done = job.done.load(Ordering::Relaxed);
        let words = if job.stop.load(Ordering::Relaxed) {
            "Cancelling the export".into()
        } else {
            format!("Exporting {}, {done}%", job.title)
        };
        Some(Exporting {
            words,
            done: Some(done),
        })
    }

    /// Stops and waits until it has.
    pub fn close(&mut self) {
        self.cancel();
        if let Some(job) = self.job.take() {
            _ = job.thread.join();
        }
    }
}

/// Says where a finished file is.
fn saved(to: &Path, clipped: u64) -> String {
    let name = |p: Option<&std::ffi::OsStr>| p.unwrap_or_default().to_string_lossy().into_owned();
    let file = name(to.file_name());
    let place = match to.parent().and_then(Path::file_name) {
        Some(folder) => format!("the folder {}", name(Some(folder))),
        None => "the top folder of the disk".into(),
    };
    let mut words = format!("Saved as {file} in {place}");
    if clipped > 0 {
        words += ". Its loudest peaks were cut off";
    }
    words
}

/// A name for a mix's file that any computer takes.
pub fn file_name(title: &str) -> String {
    let plain = |c: char| {
        if c.is_control() || r#"/\:*?"<>|"#.contains(c) {
            '-'
        } else {
            c
        }
    };
    let name: String = title.chars().map(plain).take(LONGEST).collect();
    // A dot at the start hides a file.
    let name = name.trim_matches(|c: char| c == '.' || c.is_whitespace());
    format!("{}.wav", if name.is_empty() { "Mix" } else { name })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_become_file_names() {
        assert_eq!(file_name("Mix, 31 Dec 14:04"), "Mix, 31 Dec 14-04.wav");
        assert_eq!(file_name(" ../AC/DC? "), "-AC-DC-.wav");
        assert_eq!(file_name("Été 夏"), "Été 夏.wav");
        assert_eq!(file_name(" . "), "Mix.wav");
        assert_eq!(file_name(&"é".repeat(300)).chars().count(), LONGEST + 4);
    }

    #[test]
    fn it_says_where_the_file_is_and_if_it_clipped() {
        let to = Path::new("/Users/dj/Music/Warm-up.wav");
        assert_eq!(saved(to, 0), "Saved as Warm-up.wav in the folder Music");
        assert_eq!(
            saved(to, 3),
            "Saved as Warm-up.wav in the folder Music. Its loudest peaks were cut off"
        );
        assert_eq!(
            saved(Path::new("/a.wav"), 0),
            "Saved as a.wav in the top folder of the disk"
        );
    }
}
