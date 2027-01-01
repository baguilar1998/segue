<h1>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/logo-dark.svg">
    <img src="docs/images/logo-light.svg" alt="Segue" width="260">
  </picture>
</h1>

**A free, open-source desktop app for practising DJ mixes and learning from them.**

Segue (say "SEG-way") is for the hours between gigs. It records what your hands do while you mix, plays it back move by move, and shows you where a transition could be better.

> **Status: early.** The decks, music library, recording, replay and take-over work in automated tests, and you can run the app from source. The decks have been tried on a real DDJ-FLX4, but recording and replay have not yet, and there is no installer.

![Segue blending two tracks: labelled waveforms, a suggestion to swap the bass, a deck on each side, the mixer, effects and the track list](docs/images/perform.jpg)

*The app recording a blend of two real tracks, with a suggestion for what to do next.*

## What it will do

- **Save a mix as moves, not audio.** Every fader, knob, jog and effect change is stored with its exact time. Your music files stay where they are.
- **Replay it live.** Watch the knobs and faders move as you moved them. Stop anywhere and take over from that point.
- **Join saved transitions into a set.** If you've saved A into B and B into C, Segue checks whether they fit together.
- **Map each track's phrases.** Start from openDJ's phrase detection, then show where a track is drums only, bass and melody, or vocals, and where it's easiest to mix.
- **Coach you with measurements.** Beat offset, clashing basslines and phrase timing are measured first, then explained by an AI model running on your own computer.
- **Include the effects.** Echo, reverb, trans and others are saved as part of the mix.

## What openDJ already does

Segue is built on the engine of [openDJ](https://github.com/openwave-studio/opendj), an open-source DJ app. openDJ covers part of the same ground:

- It opens a recorded set as a timeline you can edit, in a preview app called openDJ Studio.
- Its engine has checks for problems such as clipping, level jumps and beat drift. We found no screen that uses them in version 0.9.8.
- It splits tracks into phrases such as intro, build and drop.
- It can save where and how long you mixed two tracks, so its Automix can do the same again.

If you want to play or edit sets, use openDJ. Segue is for practice: exact replay, taking over partway through, joining saved transitions and tracking your progress. We found none of these in openDJ 0.9.8, but we read its source and did not try everything.

## Everything stays on your computer

No account, no cloud, no telemetry. Segue never uploads your music or your mixes. A saved mix contains no music, only the moves and a reference to your own files.

The one exception is a file you ask for. **Export**, above the list of mixes, saves the chosen mix as a WAV file where you choose. That file contains the music itself, so keep it for yourself unless you have the rights to share it.

## How it's being built

| Part | Choice |
|---|---|
| Language | Rust |
| Interface | [Slint](https://github.com/slint-ui/slint), a native window rather than a web page |
| Audio engine | [openDJ](https://github.com/openwave-studio/opendj)'s engine, pinned to one version |
| Storage | SQLite, plus one log file per mix |
| First controller | Pioneer DDJ-FLX4 |
| First platform | macOS, then Windows and Linux |

Read the [full plan](docs/plan.md) for the mix log format, database, join rules and build order. To try the clickable mockup, download [docs/plan.html](docs/plan.html) and open it in a browser.

## Run it

You need Rust from [rustup.rs](https://rustup.rs) and, on a Mac, the Xcode command line tools (`xcode-select --install`). Then run this in the project folder:

```sh
cargo run --release -p segue
```

The first build downloads openDJ's source and takes several minutes. In the app, choose **Add folder** to pick some music, and load tracks from the list. If a DDJ-FLX4 is plugged in, the sound goes to the speakers connected to it. To hear it somewhere else, click the output name at the top of the window. Segue reads your music files but never changes, moves or copies them. It keeps its library and your mixes in `~/Library/Application Support/Segue` on a Mac. To try it without touching that, set `SEGUE_HOME` to another folder.

`cargo test --release --workspace` runs the tests. They use generated tracks, never real music.

### Make a Mac app

To open Segue with a double-click instead, run this in the project folder:

```sh
app/mac/make-app.sh
```

It makes `Segue.app` in the `target` folder. Drag it to Applications if you want to keep it. It works without the project folder, on macOS 14.2 or later and the same kind of chip as your Mac's. macOS may ask before Segue reads music in places such as Documents, Downloads or a USB drive. It can ask again after you build a new version.

The app isn't notarised, which means Apple hasn't checked it. A copy you built yourself opens normally. If you send it to someone or they download it, macOS says it can't verify the app and won't open it. If they trust where it came from, they can go to System Settings, then Privacy & Security, and choose **Open Anyway**.

## Roadmap

- [x] Prove that a saved mix replays exactly
- [ ] Usable decks with the DDJ-FLX4 (built and tried on a real one, still to try: hot cue pads)
- [ ] Save, replay and take over (built, still to try: a real recording on the DDJ-FLX4)
- [ ] Phrase map (shows sections, what plays in them and what to do next, and lets you correct a label, still to add: dragging a section's edges)
- [ ] Set builder (joins two saved mixes on a shared track, and saves any mix as an audio file, still to add: phrase jumps and finding a whole set)
- [ ] Measured coach (notes on beats, basslines, phrases, volume, tempo, keys and effects left on, with why each matters and what to do, and what changed between two takes of a blend, still to add: EQ left on and clipping)
- [ ] Local AI explanations and video import

## Contributing

Ideas, bug-hunting and code are all welcome, and you don't need to know audio programming. Start with [CONTRIBUTING.md](CONTRIBUTING.md).

## Licence and credits

Segue is licensed under the [GNU General Public License](LICENSE), version 3 or any later version.

It is built on openDJ's engine and carries a slightly changed copy of the Signalsmith Stretch library (MIT). Segue is a separate project and isn't affiliated with openDJ. The look is inspired by a design concept by Bahur78. Pioneer DJ, rekordbox and Serato are trademarks of their owners, and Segue isn't affiliated with them.
