# Contributing to Segue

Thanks for your interest. Segue is at an early stage, so opinions are as useful as code right now.

## Good ways to help today

- **Read the [plan](docs/plan.md)** and open an issue if something looks wrong or missing.
- **Tell us how you practise.** What do you wish you could see after a mix?
- **Own a controller other than the DDJ-FLX4?** Open an issue with its name and any MIDI documentation you know of.
- **Know Rust audio, MIDI or Slint?** See the map below and the build order in the plan.

## Where things are

| Folder | What it does |
|---|---|
| `crates/mixlog` | The format a mix is saved in |
| `crates/player` | Plays, logs and replays moves on openDJ's engine |
| `crates/mixes` | Keeps saved mixes in a folder |
| `crates/joiner` | Joins two saved mixes on the track they share |
| `crates/export` | Saves a mix as an audio file |
| `crates/coach` | Measures the blends in a saved mix, puts them into words and compares two takes |
| `crates/booth` | A practice session: recording, replaying, taking over |
| `crates/controllers` | The DDJ-FLX4 |
| `crates/library` | Finds and analyses music |
| `crates/output` | The sound card |
| `app` | The window, and what joins it to the rest |

## Before you write code

Open an issue first for anything bigger than a small fix, so nobody duplicates work.

Before you open a pull request, run `cargo fmt --check`, `cargo clippy --release --workspace --all-targets -- -D warnings` and `cargo test --release --workspace`.

## Rules

- **Title pull requests** `feat|chore|fix(feature name): description`, for example `feat(decks): add DDJ-FLX4 control and sound output`.
- **Never add music** to the repository, an issue or a test. Tests use generated tones and drum loops.
- **Remove personal details** such as folder paths and usernames from logs you share.
- **No network calls.** Segue works fully offline, so changes that add accounts, telemetry or uploads won't be accepted.
- **Draw original artwork.** Don't copy icons, logos or graphics from other DJ software.
- **Be kind.** Assume good intent, and keep criticism about the work.

## Licence

By contributing, you agree that your work is released under the project's licence, GPL-3.0-or-later.
