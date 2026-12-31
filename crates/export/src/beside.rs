//! Writes a file under another name first, so that it is never seen half done.

use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};

use crate::unwritten;

/// A file that goes away again unless it is kept.
struct Part {
    path: PathBuf,
    kept: bool,
}

impl Drop for Part {
    fn drop(&mut self) {
        if !self.kept {
            _ = fs::remove_file(&self.path);
        }
    }
}

/// Has `fill` write a new file in the same folder, then gives it the name
/// `to`, in place of any file that has it. If `fill` fails or comes back with
/// nothing, that one stays and the new one is deleted.
pub fn write<T>(
    to: &Path,
    fill: impl FnOnce(&mut File) -> Result<Option<T>, String>,
) -> Result<Option<T>, String> {
    let (mut file, mut part) = create(to).map_err(|e| unwritten(&e))?;
    let Some(made) = fill(&mut file)? else {
        return Ok(None);
    };
    file.sync_all().map_err(|e| unwritten(&e))?;
    // Windows can't rename an open file.
    drop(file);
    fs::rename(&part.path, to).map_err(|e| unwritten(&e))?;
    part.kept = true;
    Ok(Some(made))
}

/// Makes a file with a name nothing else has.
fn create(to: &Path) -> io::Result<(File, Part)> {
    let mut n = 1;
    loop {
        // Not made from the name in `to`, which may be as long as can be.
        let path = to.with_file_name(format!("Segue export {n}.part"));
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => return Ok((file, Part { path, kept: false })),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => n += 1,
            Err(e) => return Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    /// A folder with a file in it, and what is there after `f`.
    fn after(name: &str, f: impl FnOnce(&Path)) -> Vec<(String, Vec<u8>)> {
        let folder = std::env::temp_dir().join(format!("segue-part-{}-{name}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("mix.wav"), "old").unwrap();
        f(&folder.join("mix.wav"));
        let mut files: Vec<_> = fs::read_dir(&folder)
            .unwrap()
            .map(|e| e.unwrap())
            .map(|e| {
                let name = e.file_name().into_string().unwrap();
                (name, fs::read(e.path()).unwrap())
            })
            .collect();
        files.sort();
        fs::remove_dir_all(folder).unwrap();
        files
    }

    fn only(sound: &str) -> Vec<(String, Vec<u8>)> {
        vec![("mix.wav".into(), sound.into())]
    }

    #[test]
    fn a_whole_file_takes_the_place_of_the_old_one() {
        let files = after("whole", |to| {
            let made = write(to, |f| {
                f.write_all(b"new").unwrap();
                assert_eq!(fs::read(to).unwrap(), b"old", "not before it is whole");
                Ok(Some(()))
            });
            assert_eq!(made, Ok(Some(())));
        });
        assert_eq!(files, only("new"));
    }

    #[test]
    fn half_a_file_goes_and_the_old_one_stays() {
        let files = after("failed", |to| {
            let made = write::<()>(to, |f| {
                f.write_all(b"ne").unwrap();
                Err("the disk is full".into())
            });
            assert_eq!(made, Err("the disk is full".into()));
        });
        assert_eq!(files, only("old"));
        let files = after("stopped", |to| {
            let made = write::<()>(to, |f| {
                f.write_all(b"ne").unwrap();
                Ok(None)
            });
            assert_eq!(made, Ok(None));
        });
        assert_eq!(files, only("old"));
        let files = after("panicked", |to| {
            let panicked = std::panic::catch_unwind(|| {
                _ = write::<()>(to, |_| panic!("on purpose"));
            });
            assert!(panicked.is_err());
        });
        assert_eq!(files, only("old"));
    }

    #[test]
    fn a_file_with_its_name_is_left_alone() {
        let files = after("taken", |to| {
            fs::write(to.with_file_name("Segue export 1.part"), "mine").unwrap();
            write(to, |f| {
                f.write_all(b"new").unwrap();
                Ok(Some(()))
            })
            .unwrap();
        });
        let mine = ("Segue export 1.part".into(), b"mine".to_vec());
        assert_eq!(files, [vec![mine], only("new")].concat());
    }
}
