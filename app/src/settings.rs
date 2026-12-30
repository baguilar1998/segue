//! What the DJ chose, kept from one time to the next.

use std::path::Path;
use std::{fs, io};

const OUTPUT: &str = "sound-output.txt";

/// The name of the sound output chosen last, if there is one.
pub fn output(folder: &Path) -> Option<String> {
    let name = fs::read_to_string(folder.join(OUTPUT)).ok()?;
    Some(name.trim().to_owned()).filter(|n| !n.is_empty())
}

pub fn keep_output(folder: &Path, name: &str) -> io::Result<()> {
    fs::write(folder.join(OUTPUT), name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sound_output_is_remembered() {
        let folder = std::env::temp_dir().join(format!("segue-settings-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        assert_eq!(output(&folder), None);
        keep_output(&folder, "MacBook Pro Speakers").unwrap();
        keep_output(&folder, "DDJ-FLX4").unwrap();
        assert_eq!(output(&folder).as_deref(), Some("DDJ-FLX4"));
        fs::remove_dir_all(&folder).unwrap();
    }
}
