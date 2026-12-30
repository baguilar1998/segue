# Segue

**A free, open-source desktop app for practising DJ mixes and learning from them.**

Segue (say "SEG-way") is for the hours between gigs. It records what your hands do while you mix, plays it back move by move, and shows you where a transition could be better.

> **Status: planning.** The design and technical plan are ready. There is no app to install yet.

![Mockup of the Segue decks: two jog wheels, a centre mixer, waveforms and a phrase map](docs/images/perform.jpg)

*A design mockup with invented tracks.*

## What it will do

- **Save a mix as moves, not audio.** Every fader, knob, jog and effect change is stored with its exact time. Your music files stay where they are.
- **Replay it live.** Watch the knobs and faders move as you moved them. Stop anywhere and take over from that point.
- **Join saved transitions into a set.** If you've saved A into B and B into C, Segue checks whether they fit together.
- **Map each track's phrases.** See where a track is drums only, bass and melody, or vocals, and where it's easiest to mix.
- **Coach you with measurements.** Beat offset, clashing basslines and phrase timing are measured first, then explained by an AI model running on your own computer.
- **Include the effects.** Echo, reverb, trans and others are saved as part of the mix.

## Everything stays on your computer

No account, no cloud, no telemetry. Segue never uploads your music or your mixes. A saved mix contains no music, only the moves and a reference to your own files.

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

## Roadmap

- [ ] Prove that a saved mix replays exactly
- [ ] Usable decks with the DDJ-FLX4
- [ ] Save, replay and take over
- [ ] Phrase map
- [ ] Set builder
- [ ] Measured coach
- [ ] Local AI explanations and video import

## Contributing

Ideas, bug-hunting and code are all welcome, and you don't need to know audio programming. Start with [CONTRIBUTING.md](CONTRIBUTING.md).

## Licence and credits

Segue is licensed under the [GNU General Public License](LICENSE), version 3 or any later version.

It plans to build on openDJ's engine. Segue is a separate project and isn't affiliated with openDJ. The look is inspired by a design concept by Bahur78. Pioneer DJ, rekordbox and Serato are trademarks of their owners, and Segue isn't affiliated with them.
