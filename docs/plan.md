# Segue plan

This is the readable copy of the plan. For the clickable design mockup, download [plan.html](plan.html) and open it in a browser.

## Native Rust, built on an engine that already exists

A real desktop app you install and open, with no browser or web page inside. Several open-source DJ apps in Rust already exist. One of them, openDJ, keeps its audio engine separate from its interface, so you may not need to write decks, mixing and FLX4 support yourself.

### Three ways to start

| Route | What you gain | What it costs |
|---|---|---|
| A separate app on openDJ's engine (chosen) | Working decks and controller support early. Your time goes into practice: exact replay, take-over drills, joining and coaching. | You depend on a young project. It is still in beta and changes weekly, so pin one version and update on purpose. |
| Add these features to openDJ itself | Existing users and contributors from the first day. | Its maintainers decide what gets in. New features need an accepted proposal first. |
| Write the engine from scratch | Full control, and the most learning. | Decks, beat grids, key lock, looping and headphones all come before anything new. |

**Why openDJ looks right.** Its engine handles audio output, decoding, tempo stretch and beat tracking with well-known Rust libraries. Its guide lists the DDJ-FLX4 as supported with every control mapped, and its release notes say recordings carry fader and knob moves as automation. Those logs are not exact enough for true replay: they are written about every 5 ms, and openDJ's own task list still has frame-accurate logging to do. So Segue uses the engine and keeps its own log.

### What openDJ already does

openDJ covers part of the same ground. This comes from reading the source and guide of version 0.9.8, not from trying each feature.

- **Recorded sets open as a timeline.** openDJ Studio, a preview app that ships with it, rebuilds a recorded set with one track per deck and your moves as automation. You can change a transition, swap a track and export the result.
- **Some problems can be found automatically.** Its engine has checks for clipping, silence, level jumps, beat drift, effects left on and jumps in the middle of a phrase. They were part of an earlier Mixed Set Editor, which Studio replaced. We found no screen that uses them in 0.9.8, though a panel for them is planned.
- **Tracks are split into phrases.** Intro, Build, Drop, Chorus, Verse, Breakdown and Outro show on the waveforms, and Automix can use them.
- **Pair mixes.** Automix can repeat how you mixed two tracks: the same points and the same length. The moves themselves are not kept.
- **A set builder is planned.** It would pick and order tracks for a set. We found a proposal but no code yet.

**What Segue adds.** Segue is for practice: exact replay, take-over drills, joining saved transitions and tracking your progress. It plans to reuse openDJ's phrase detection where it can.

```mermaid
flowchart LR
  FLX4[DDJ-FLX4, USB MIDI] -->|moves| ENG
  subgraph app [App process]
    UI[Interface: Slint] <-->|commands and state| ENG[Audio engine: Rust, real-time thread]
    ENG -->|events| LOG[Writer thread]
  end
  ENG -->|sound| OUT[Speakers 1-2, headphones 3-4]
  LOG -->|appends| DISK[(SQLite, mix logs, your own music files)]
  DISK -->|decoded audio| ENG
  DISK -->|jobs| AI[Analysis worker: beats, stems, metrics, local model]
```

Your moves reach the engine without passing through the interface. A crash in the AI worker can't stop the music.

| Part | Use | Why |
|---|---|---|
| Interface | Slint | Native windows with a design language suited to custom knobs and decks, and a stable 1.x API. openDJ uses it too. egui is a good second choice but warns of breaking changes, and Iced calls itself experimental. |
| Audio engine | openDJ's engine, pinned to one version | Has no dependency on openDJ's interface, and includes phrase detection. |
| Audio output | cpal (inside the engine) | Talks to macOS CoreAudio directly. Needs macOS 14.2 or later. |
| Controller | midir | Reads MIDI on macOS, Windows and Linux. It can't announce unplugging, so the app checks the port list every second or two. |
| Music files | Symphonia | Decodes in Rust, including gapless MP3. Using one decoder everywhere keeps cue points in place. |
| Tempo without pitch change | Signalsmith Stretch | MIT licence. Its author says it sounds best between 0.75x and 1.5x, far wider than normal DJ tempo changes. |
| Data | SQLite through rusqlite, plus one log file per mix | SQLite answers questions like "every transition into this track". Log files are easy to back up, inspect and delete. |
| Beats, key and stems | Beat This!, libKeyFinder and Demucs | All run offline. The engine already includes Beat This!. Stems are slow, so run them once per track and keep the result. |
| Written coaching | llama.cpp with an open-weight model, in the separate worker | Runs on your Mac and can be forced to answer in a fixed format. |

### Is Rust the right choice?

- **C++ still has the bigger toolbox.** Most commercial DJ software uses it, and JUCE puts audio, MIDI and interface in one package.
- **Rust now has enough.** The working apps above prove it, and MIDI is well covered.
- **Safer to change.** The compiler rejects many memory and threading mistakes before the app runs. That also helps when strangers send you code.
- **Not magic.** Some libraries, including the tempo stretcher, are C++ underneath.

### Will a mistake hurt your Mac?

Very unlikely in either language. macOS isolates apps, so a bug normally closes the app. The real risks here are a burst of loud noise and lost files, so the plan covers both:

- A limiter sits last in the sound path, and the engine goes silent if anything fails.
- Music files are only ever opened for reading.
- Mixes are saved as you play. Edits make new copies.

### How local stays local

- No accounts, telemetry or sync. The app makes no network calls, and an automated test fails the build if it tries. openDJ's streaming, remote and broadcast packages are left out.
- Model files are added by hand or come with the installer.
- Mix logs contain no music. A rendered audio file exists only when you export one.
- Streaming tracks are out of scope. Those services restrict recording, and the app needs the decoded file.

## The DDJ-FLX4 is a good first controller

### What works in your favour

- It needs no driver on macOS. Audio and MIDI both follow the USB standard.
- Speakers use outputs 1 and 2, headphones use 3 and 4. Headphone cueing works through the controller itself.
- Its controls match the Perform screen: two decks, three-band EQ, Beat FX, one colour effect knob per channel, eight pads per deck.
- Mixxx and openDJ both publish FLX4 mappings to check against.

### What the log can't see

- **Master volume.** It is adjusted inside the controller, so replays ignore it. That's fine, because it isn't part of the mix.
- **The microphone.** Its sound never reaches the computer.
- **Knob positions at startup.** Until you touch a knob, the app may not know where it sits. Ask the controller for its state if possible, or show "move to sync".

## A mix is a list of moves with exact times

The engine counts audio frames. Each fader, knob, button and jog move is stored with the frame it took effect on. To hear the mix again, the app feeds those moves back through the same engine with your own files.

### On disk

```text
~/Music/Segue/
  library.db              tracks, takes, sets, metrics
  mixes/
    2026-12-30_a1b2c3/
      manifest.json       versions, track fingerprints
      moves.jsonl.zst     the performance
      keyframes.bin       full state every 5 seconds
  cache/                  safe to delete at any time
    peaks/  stems/  renders/
```

### One move

```text
{"n":412,"f":1620000,"deck":2,"c":"eq_low","v":0.50,"src":"midi"}
{"n":413,"f":1622880,"deck":2,"c":"jog","v":1.5,"src":"midi"}
{"n":431,"f":2340000,"deck":1,"c":"fx_type","v":"echo@1","src":"midi"}
{"n":432,"f":2340000,"deck":1,"c":"fx_beats","v":0.75,"src":"midi"}
{"n":433,"f":2340000,"deck":1,"c":"fx_on","v":1,"src":"midi"}

n    order, breaks ties on the same frame
f    engine frame at 48 kHz (1620000 = 33.75 s)
c    named control, so replay needs no controller
v    resulting value, never a raw MIDI number
src  midi, ui or engine (such as sync)
```

### Rules that keep replays honest

- **Record results, not hardware.** Store "low EQ at 0.50", after the controller mapping. Old mixes then survive a new controller. Raw MIDI is an optional second file for debugging.
- **Record jog moves after the controller mapping.** Raw jog ticks depend on the hardware. The mapping turns them into one unit for every controller.
- **Never write to disk on the audio thread.** It drops moves into a lock-free queue and a second thread saves them. A crash loses at most the last moment.
- **Use one MP3 decoder everywhere.** Decoders can disagree on where an MP3 starts. DJs moving between apps report cue points about 26 ms out, enough to hear. Store the decoder version with each beat grid.
- **Fingerprint the audio, not the file.** Editing a title tag must not break a saved mix. Re-encoding the track should, and the app says so.
- **Version the engine.** If the EQ or stretch code changes, old mixes replay with their old version or carry a visible warning.
- **Keep originals untouched.** Every edit creates a new take that points to its parent.

### Database schema

```text
CREATE TABLE tracks (
  id INTEGER PRIMARY KEY, audio_hash TEXT UNIQUE NOT NULL,
  title TEXT, artist TEXT, frames INTEGER NOT NULL, sample_rate INTEGER NOT NULL
);
CREATE TABLE track_files (              -- where the audio lives, never the audio
  id INTEGER PRIMARY KEY, track_id INTEGER NOT NULL REFERENCES tracks,
  path TEXT UNIQUE NOT NULL, size INTEGER, modified_at INTEGER,
  missing INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE analyses (                 -- beat grid, key, loudness
  track_id INTEGER NOT NULL REFERENCES tracks, kind TEXT NOT NULL,
  tool_version TEXT NOT NULL, decoder_version TEXT NOT NULL,
  user_edited INTEGER NOT NULL DEFAULT 0, data BLOB NOT NULL,
  PRIMARY KEY (track_id, kind, tool_version)
);
CREATE TABLE cues (
  id INTEGER PRIMARY KEY, track_id INTEGER NOT NULL REFERENCES tracks,
  frame INTEGER NOT NULL, kind TEXT NOT NULL, label TEXT
);
CREATE TABLE takes (                    -- one recorded performance
  id INTEGER PRIMARY KEY, title TEXT, started_at INTEGER NOT NULL,
  folder TEXT NOT NULL, log_hash TEXT, frames INTEGER,
  engine_version TEXT NOT NULL,
  source TEXT NOT NULL DEFAULT 'live',  -- live, edited, suggested, estimated
  parent_id INTEGER REFERENCES takes, forked_at_frame INTEGER, notes TEXT
);
CREATE TABLE transitions (              -- a reusable slice of a take
  id INTEGER PRIMARY KEY, take_id INTEGER NOT NULL REFERENCES takes,
  from_track INTEGER NOT NULL REFERENCES tracks,
  to_track INTEGER NOT NULL REFERENCES tracks,
  log_start INTEGER NOT NULL, log_end INTEGER NOT NULL,
  from_start_beat REAL NOT NULL,        -- first touch, in outgoing track beats
  to_clear_beat REAL NOT NULL,          -- incoming track alone, effect tails done
  start_bpm REAL NOT NULL, end_bpm REAL NOT NULL, end_state TEXT NOT NULL,
  effects TEXT,                         -- such as ["trans","echo"], to search by
  rating INTEGER, favourite INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX transitions_from ON transitions(from_track);
CREATE INDEX transitions_pair ON transitions(from_track, to_track);
CREATE TABLE sets ( id INTEGER PRIMARY KEY, title TEXT NOT NULL, created_at INTEGER );
CREATE TABLE set_items (                -- references, no copied mix data
  set_id INTEGER NOT NULL REFERENCES sets ON DELETE CASCADE,
  position INTEGER NOT NULL, transition_id INTEGER NOT NULL REFERENCES transitions,
  join_kind TEXT NOT NULL, join_params TEXT, PRIMARY KEY (set_id, position)
);
CREATE TABLE metrics (                  -- measured facts the coach may cite
  id INTEGER PRIMARY KEY, transition_id INTEGER NOT NULL REFERENCES transitions,
  name TEXT NOT NULL, value REAL NOT NULL, unit TEXT NOT NULL,
  from_frame INTEGER, to_frame INTEGER, tool_version TEXT NOT NULL
);
CREATE TABLE coach_notes (
  id INTEGER PRIMARY KEY, transition_id INTEGER NOT NULL REFERENCES transitions,
  model TEXT, prompt_version TEXT, body TEXT NOT NULL, helpful INTEGER
);
CREATE TABLE reference_mixes (          -- a video or audio file you import
  id INTEGER PRIMARY KEY, path TEXT NOT NULL, take_id INTEGER REFERENCES takes,
  confidence REAL
);
```

## Effects are part of the mix, so they are saved too

The log records which effect was on, for which deck, its beat length and its depth. Replays, joined sets and the coach all use it. Names differ between brands, so the app uses the most common ones.

| Effect | On Pioneer DJ mixers | In Serato DJ Pro | Good for |
|---|---|---|---|
| Echo | Echo, Low Cut Echo | Echo Out, Brake Echo | Leaving a track, or covering a quick change |
| Reverb | Reverb | Epic Reverb | Washing out a breakdown before the drop |
| Trans | Trans | Transform | Chopping the sound in time to build energy |
| Ping pong | Ping Pong | Ping Pong Delay | An echo that moves between left and right |
| Flanger | Flanger | Flanger | A sweeping, jet-like sound over long blends |
| Phaser | Phaser | Phaser | A softer sweep on pads and vocals |
| Roll | Roll, Slip Roll | Roll, Repeater | Repeating a short slice as a fill |
| Brake | Vinyl Brake | Braker | Stopping a track like a turntable |
| Colour effects, one knob per channel | Filter, Dub Echo, Noise, Space, Crush, Sweep | Filter, Dub Echo, Noise, Space | One-handed changes during a blend |

### On your DDJ-FLX4

- **Beat FX section:** choose the effect, send it to channel 1, 2 or both, halve or double its beats, set the depth, switch it on.
- **Shift and On:** releases the effect so its tail rings out.
- **CFX knobs:** one colour effect per channel, neutral in the middle.
- **Pad FX modes:** eight pads that apply a preset while held.
- **Smart CFX and Smart Fader:** the DJ software decides what these do, so leave them for later.

### Keeping replays exact with effects

- **Save the choices, not just the switch.** Type, deck, beats and depth each get their own timed move.
- **Allow for tails.** Echo and reverb depend on earlier sound. When you jump into the middle of one, the app silently plays the seconds before it first.
- **Repeat the randomness.** Noise effects store their starting seed, so every render matches.
- **Version each effect.** If an echo is improved later, old mixes keep the old sound.

openDJ's guide maps the FLX4's Beat FX and CFX controls, and its engine includes a match for each beat effect above. Trans uses its Gate, and ping pong uses its Multi Tap. How close they sound still needs a listen. Missing ones can be written in Rust as small separate packages, which also suit new contributors.

## A phrase map shows what is playing, bar by bar

When you add a track, the app splits it into phrases and labels each one in plain words, such as "drums only" or "bass and melody". You see the labels on the waveforms, in the library and in the coach's suggestions.

**This doesn't start from nothing.** openDJ's engine already splits a track into phrases of whole bars, using the beat grid, the level of the lows, mids and highs, and the chords. It names them too. Segue plans to reuse that where it can. Some of openDJ's phrase work is unfinished, such as searching by phrase. The closest thing we found to labels like "drums only" is a bar on the waveform where someone sings.

1. **Find the bars**: Beat This! marks beats and the first beat of each bar.
2. **Split the sound**: Demucs separates drums, bass, vocals and everything else. The app shows "everything else" as melody.
3. **Measure each bar**: Compare how loud each part is with its own loudest section in the track. That decides whether it counts as playing.
4. **Mark the changes**: Start from openDJ's phrase edges, then adjust them where parts enter or leave. Boundaries prefer 8, 16 and 32-bar steps, but can break the pattern.
5. **Suggest a name**: Start from openDJ's name, such as Intro, Build, Drop or Outro. Rules then check it against the parts, the energy and the position.

### What the labels lead to

| What is playing | Suggestion |
|---|---|
| Drums only | Safest place to blend in or out |
| Drums and bass | Blend, but swap the bass on a phrase change |
| Bass and melody, no drums | Bring in the other track's drums underneath, with its bass cut |
| Melody only | Check the keys match, or use reverb into the next drop |
| Vocals | Keep the other track instrumental until the phrase ends |
| Everything | Let it play, or cut in on the first beat |

### One saved phrase

```text
CREATE TABLE phrases (
  id INTEGER PRIMARY KEY,
  track_id INTEGER NOT NULL REFERENCES tracks,
  start_beat REAL NOT NULL, end_beat REAL NOT NULL,
  name TEXT NOT NULL,           -- intro, build, drop...
  drums REAL, bass REAL,        -- 0 to 1, how present
  melody REAL, vocals REAL,
  confidence REAL,
  user_edited INTEGER NOT NULL DEFAULT 0,
  tool_version TEXT NOT NULL
);
```

A table makes phrases searchable: "tracks that open with 16 bars of drums only" becomes one query.

### Measured and guessed are kept apart

- **What is playing is measured.** It comes from the separated sound, so it is the part to rely on.
- **Names are guesses.** One person's Build is another's Break. Uncertain phrases say so and ask you to check.
- **Your corrections win.** Rename a phrase or drag its edge, and later analysis never overwrites it.

**Built so far.** Click the label beside the playhead to change a section's name, or whether drums, bass and melody play in it. The waveforms, the suggestions and the coach's notes all use the corrected label. A correction is saved for a stretch of time in that sound, in a table of its own, and laid over whatever the analysis finds. Dragging an edge comes later.

### Limits to expect

- Separation leaks. A deep kick can look like bass, and a vocal-like synth can look like vocals.
- Live drumming, tempo changes and odd bar counts will need more correcting.
- It is the slowest analysis, so it runs once per track in the background and saves the result.
- All-In-One, an open model, also names sections. Its default labels are song parts such as verse and chorus, with no "drop", so use it as a second opinion.

**Compared with rekordbox.** It also shows phrases along the waveform and lets you edit them. This map adds which parts are playing in each phrase, and uses that to suggest where to mix.

## Replay shows every move, and lets you step in

Load the last keyframe before the playhead, then apply the moves after it. That gives the exact mixer state at any point, so scrubbing is quick even in a two-hour set.

- **Watch.** On-screen knobs, faders and jog wheels move as yours did, beside the waveforms and a clickable list of moves. Slow it down or step one move at a time.
- **Compare.** Lay another take or a suggested version over this one, lined up by beat.
- **Take over.** Stop anywhere and carry on live. The new take remembers where it branched, so you can drill one eight-bar problem repeatedly.

### Three details to design for

- **Your real knobs won't move.** Most controllers have no motors. After taking over, a control waits until your hand reaches its on-screen position, which prevents a sudden jump.
- **State is exact, sound after a jump is very close.** Tempo stretch, echo and reverb all depend on earlier sound, so the app quietly runs them in after a seek. A full render from the start must be identical every time.
- **A missing track doesn't break the mix.** Moves still play on screen, with a prompt to locate the file.

### What makes a replay exact

- **Fixed steps.** The engine always runs 64 frames at a time, about 1.3 ms. It smooths knob moves once per step, so steps of another size would sound slightly different. Sound cards ask for other sizes, and Segue hides that from the engine.
- **The real frame.** Moves only land between steps. Each one is logged with the frame it really took effect on, not the time its message arrived. Each button press gets a step of its own, because the engine would otherwise handle two at once in its own order.
- **The beats as they were.** A mix keeps each track's tempo and beat grid from the day it was played. Correcting a grid later doesn't change old mixes.
- **No random key lock.** openDJ's key lock started from a random seed. In some mixes, such as when a key-locked deck was dragged backwards, that made replays differ. Segue carries a copy with one change, a fixed seed, in `third_party/signalsmith-stretch`. `SEGUE.md` there explains it.

**Is this new?** Parts of it exist. Density records moves from networked Pioneer DJ gear using paid hardware. openDJ logs fader and knob moves beside each recording, and its Studio rebuilds the set from them for editing. PhairDJ, an early open-source app, lists recording and replaying a transition as a feature. In openDJ 0.9.8 we found no exact move-by-move replay, no way to take over from a point in a replay, no joining of transitions from separate recordings with a check that they fit, and no coaching across your own past mixes. We read its source and did not try everything, and other apps may do some of this.

## Two saved transitions join on the track they share

If you've saved A into B and B into C, both use track B. They fit when the first has finished with B before the second starts touching it. Positions are counted in B's own beats, so the check is simple arithmetic.

Free space = where the second transition starts, minus where the first one lets go.

| Situation | Result | What the app does |
|---|---|---|
| Free space, same tempo | Clean join | Plays B straight through. |
| Free space, different tempo | Tempo ramp | Eases B to the new tempo, at most 0.5% per bar to start with. |
| EQ or effect left on | Reset | Returns controls to neutral across the free bars. |
| Echo or reverb still ringing | Wait | Counts the tail as part of the first transition, so it is never cut off. |
| Overlap | Needs a jump | Offers to jump B back by whole phrases. You must listen before it is accepted. |
| Overlap with no usable phrase, or a missing file | Blocked | Says why, and suggests practising a replacement. |

```text
join(x, y):
  if x.to_track != y.from_track: return BLOCKED
  free = y.from_start_beat - x.to_clear_beat
  if free < 0:
    return find_phrase_jump(track, -free) or BLOCKED
  change = abs(y.start_bpm / x.end_bpm - 1)
  if change / MAX_PER_BAR > free / 4:
    return BLOCKED        # too few bars to ramp
  if change > 0.0005: return RAMP
  return CLEAN if x.end_state.neutral else RESET
```

**Finding a whole set.** Treat each saved transition as a point and each valid join as a link. The app searches for a path between two tracks, or the longest set with no repeats, preferring clean joins and your highest-rated takes.

A set stores only references and join settings. Export renders it to a WAV file faster than real time, using the same engine. It keeps 24 bits a sample, so nothing is lost that can be heard and no noise has to be added to hide the rounding. Compressed files such as FLAC can come later.

## Measure first, then let the AI explain

A language model reading a log can't hear your mix, and will invent confident feedback if asked to judge it alone. So the app measures the facts in code, and the model only puts them into words.

1. **Measure**: Compute each fact below from the log, beat grids and phrase map.
2. **Compare**: Set it against your own past takes, starting with the same pair and similar tempos.
3. **Search**: Start from the phrase map, then simulate other entry points, lengths, EQ swaps and effect exits. Score each with the same measurements.
4. **Explain**: The local model describes the best three. Any claim that cites no measurement is dropped.
5. **Try it**: Each suggestion is a real take. Listen to it, overlay it, or practise against it.

| Measurement | Flag when |
|---|---|
| Beat offset between decks | over 10 ms, serious over 25 ms |
| Both basslines together | over half a second |
| Both vocals together | over 2 seconds |
| Distance from phrase change | 1 bar or more |
| Key distance | over 1 step on the Camelot wheel |
| Tempo change per track | over 6% |
| Loudness change | over 2 LU |
| Echo or reverb tail with its bass still in | over 1 bar |
| Effect or EQ left on after the transition | over 4 bars |
| Clipping | any |

These limits are starting points. Tune them on rated mixes, and make them adjustable: a clash can be deliberate.

**Built so far.** `crates/coach` measures the beats, basslines, phrases, volume, tempo, keys and effects, and writes a note only when it is sure. That made some limits wider than in the table:

- **Beats:** a note from 20 ms apart for 2 seconds. Found beats can be some milliseconds out, so it also checks that both tracks have a hit where their beats should be, and says nothing if not.
- **Basslines:** a note from 2 seconds. Sections are only known to the nearest bar, and a deep kick can pass for bass.
- **Loudness:** a note on drops of 4 dB that the faders made, and on tracks 3 dB apart where the same things play in both.
- **Keys:** a note only if both melodies play for 8 seconds. Vocals can't be told from melody yet.
- **Effects left on:** a note when a beat effect or the filter stays on the new track for more than 8 and a half bars after the old one has gone, with no hand on it. DJs often hold an effect until the next phrase, which is at most 8 bars away. A mix that ends sooner with the effect still on counts as not measured. EQ isn't checked yet.

Every kind of note also says why it matters and how to do what it suggests. Those lines are written by hand, in `crates/coach/src/notes.rs`. We tried the language model that comes with macOS instead: when held to what was measured it only repeated the note, and in its own words it gave wrong advice.

**Comparing two takes.** The notes on a mix lead to every other mix with the same blend: the same two tracks, by their sound, in the same order. The older take is on the left and the newer on the right. A measure is only called better or worse if both of these hold:

- **It is more than the measurement can be wrong by.** That is 20 ms for beats, a bar (at least 2 seconds) for basslines and melodies, half a bar for the start, 3 dB for volume and 0.5% for tempos.
- **A listener could notice it in at least one take.** These are the limits the notes use.

A longer or shorter blend is shown as just that, since neither is better.

Effects are only compared if one of the takes left one on, so that the list stays short.

### "Can these two tracks be mixed?"

No pair is truly impossible, since a hard cut always works. The app answers a narrower question: can they *blend*, using these files?

- **Blends.** At least one simulated version stays inside the limits.
- **Blends with changes.** It works after a named fix, such as a loop, key shift or stem cut.
- **No blend with this file.** Nothing passed. The app names the cause and what would solve it: an extended mix, an instrumental, or a better copy.

It also warns about a drifting beat grid, clipping, or missing high frequencies that suggest a low-quality source. Those are warnings, not refusals.

### Learning from videos

Import a video or recording you already have. The app extracts the sound and matches it against tracks in your library. Published research shows this kind of alignment can recover cue points and transition lengths across more than 1,500 real mixes. The result opens in Replay as an **estimated** take with a confidence level.

Limits: it only recognises tracks you own, and fader and EQ positions are educated guesses. It won't download from YouTube, for copyright and terms-of-service reasons. Reading hand movements from the picture is a research project, so leave it out.

## Familiar decks, with far less on screen

### Kept from DJ software

- Stacked waveforms across the top, with a fixed centre playhead and beat marks.
- Deck 1 on the left, mixer in the middle, deck 2 on the right, matching a two-channel controller.
- Jog wheel, tempo fader, eight pads with modes, Cue, Play and Sync where your hands expect them.
- Beat FX strip and one colour effect knob per channel, as on your FLX4.
- Track browser along the bottom, with load buttons for each deck.

### The look

- Soft charcoal panels with large corners. Raised things can be pressed or turned, and sunken things only display.
- Dimpled jog wheels with the bar count in the centre.
- Knobs with their name on the cap and a ring of dots around them. The pointer is white at centre and green once moved.
- LED dots for level meters and anything switched on.
- One green accent, one narrow typeface for readings, and wide, even spacing.

### What each screen does

| Screen | Its job | Main actions | Empty or broken state |
|---|---|---|---|
| Perform | Play and practise. Records by default, so a good take is never lost. | Load, play, cue, loop, sync, jump to the suggested mix point | No controller: every control works by mouse and keyboard |
| Replay | See what you did and when. | Scrub, step, compare, take over, trim into a transition | Missing file: moves only, with Locate |
| Library | Tracks, phrase maps and saved transitions. | Add folder, fix beat grid, correct phrases, relink, find partners | First run: choose a music folder |
| Sets | Join saved transitions. | Add, reorder, repair a join, auto-build, export | No next transition: practise one now |
| Coach | Explain one transition, or judge a pair before you try it. | Listen to an approach, practise it, dismiss a note | No model installed: measurements still show |

### Design rules

- Deck 1 is always green and deck 2 always white, on every screen. Numbers repeat the meaning for anyone who can't tell the colours apart.
- Coral appears only for recording and for something that needs attention.
- Problems are always written in words, at the moment they happen. Colour only supports them.
- Every on-screen control works by mouse, keyboard and controller. Double-click a knob to centre it.
- No overall score. One number hides what to fix.

### Main flow

1. Pick two tracks and practise. Recording is already on.
2. Press Stop. The app finds the transition and opens it in Replay.
3. Read the coach's notes, placed on the timeline.
4. Take over eight bars before the problem and try again.
5. Star the best take. It becomes available in the set builder.

## Prove exact replay before building anything pretty

Every feature depends on the log reproducing the mix. Test that first, with two fixed tracks and no interface. Move on only when each check passes.

1. **Trial and engine proof.** Try openDJ with your FLX4. Then drive its engine from a small test program that logs every move and plays the log back. *Done when: The same log, with echo and reverb in it, renders twice to identical audio, and live state matches replay at every keyframe.*
2. **Usable decks.** The Perform screen in Slint, on top of the engine: library, beat grids, cueing, loops, key lock, headphones and the listed effects. *Done when: You can practise for an hour with no dropouts and choose it over your current software.*
3. **Save and replay.** Replay screen, scrubbing, compare and take over. *Done when: Quit, reopen, and replay last week's take with every move in place. Publish the first open release here.*
4. **Phrase map.** openDJ's phrases as a start, then stem splitting, "what is playing" labels, corrections and mix points. *Done when: On 30 tracks you mark by ear, nine in ten boundaries land within one bar.*
5. **Set builder.** Find transitions, check joins, build and export sets. *Done when: Three separately recorded transitions export as one mix with no audible seam.*
6. **Measured coach.** Metrics, limits, pair verdicts and simulated approaches. No language model. *Done when: Its flags agree with your own notes on 20 takes you judged first.*
7. **Local AI and video.** Written explanations, then importing recordings as estimated takes. *Done when: Every claim links to a measurement, with the network switched off.*

### Risks to watch

| Risk | Response |
|---|---|
| Replay drifts from the live take | Compare state at every keyframe in automated tests. Use frame counts, never clock time. |
| Wrong beat grids make every coach note wrong | Easy manual grid editing in the usable decks stage. Hide timing notes when grid confidence is low. |
| Other people's controllers differ | Support the FLX4 fully first. Accept others as contributed mappings, tested by someone who owns one. |
| openDJ changes direction or breaks its engine | Pin a version and call it through one small package of your own, so it can be replaced. The licence lets you keep a copy. |
| Waveforms stutter in Slint | Test two scrolling waveforms in stage two, before building other screens. egui is the fallback. |
| Scope | Version one has two decks, three-band EQ and the effects listed above. No four decks, plugins or streaming. |

## Free for everyone, and easy to join

### Licence

Use **GPL-3.0-or-later**. Anyone can use, change and share the app for free, and anyone who distributes a changed version must share their source too. It fits with openDJ's engine, Slint's open-source option and libKeyFinder.

GPL does allow others to charge for copies, but they must still pass on the source. A permissive licence such as MIT would allow closed versions, and GPL parts rule it out for the finished app.

### Copyright rules for the repository

- No music in the repository, issues or test files. Tests use generated tones and drum loops.
- A mix log can be shared because it holds only moves, titles and fingerprints. Exports remove folder paths first.
- Use your own name, icons and artwork. Follow the common DJ layout without copying rekordbox's or Serato's branding.
- The dark, soft-edged look is inspired by a published design concept by Bahur78. Draw every control yourself, and credit the inspiration.

### Repository layout

```text
app/           Slint interface
crates/
  mixlog/      move format, keyframes, replay
  joiner/      transition and set rules
  phrases/     sections, labels, mix points
  metrics/     coach measurements
  library/     SQLite, fingerprints, relinking
  controllers/ FLX4 first, one file each
  worker/      stems and language model
docs/          plan, mix log format, how-tos
fixtures/      generated audio for tests
CONTRIBUTING.md  CODE_OF_CONDUCT.md  LICENSE
```

- **Small packages.** Someone can improve the join rules without knowing audio code.
- **Good first contributions:** controller mappings, effects, translations, coach measurements, beat grid test cases.
- **Checks on every change:** formatting, lints, tests and exact replay, on macOS, Windows and Linux.
- **Publish the mix log format** as its own document, so other DJ apps can read it.

## Next: prove the engine

**Decided:** Segue builds on openDJ's engine. The first job is a small test program that logs every move and plays the log back exactly. Nothing else starts until that passes.

**Done so far:** that test exists as a small Rust library. It plays a minute of generated tracks and replays the log to identical sound. A real controller, real music and any interface are still to come.

**Also settled:** native Rust desktop app, macOS first, DDJ-FLX4 first, GPL-3.0-or-later, all data local.

If the engine can't replay moves exactly, only the engine choice changes. The log format, database, join rules, coach and screens stay as they are.

### Sources

 [openDJ](https://github.com/openwave-studio/opendj), [openDJ engine package](https://github.com/openwave-studio/opendj/blob/main/crates/engine/Cargo.toml), [openDJ releases](https://github.com/openwave-studio/opendj/releases), [openDJ contributing guide](https://github.com/openwave-studio/opendj/blob/main/CONTRIBUTING.md), [openDJ on recorded sets](https://github.com/openwave-studio/opendj/blob/cb430308488354f13f512c328d592da0a093d12d/website/docs/src/content/docs/guide/recorded-sets.md), [openDJ mix checks](https://github.com/openwave-studio/opendj/blob/cb430308488354f13f512c328d592da0a093d12d/crates/engine/src/set_checks.rs), [openDJ phrase detection](https://github.com/openwave-studio/opendj/blob/cb430308488354f13f512c328d592da0a093d12d/crates/engine/src/phrases.rs), [openDJ Studio task list](https://github.com/openwave-studio/opendj/blob/cb430308488354f13f512c328d592da0a093d12d/openspec/changes/add-opendj-studio/tasks.md), [openDJ set builder proposal](https://github.com/openwave-studio/opendj/blob/cb430308488354f13f512c328d592da0a093d12d/openspec/changes/add-set-builder/proposal.md), [openDJ on the DDJ-FLX4](https://opendj.app/docs/controllers/pioneer-ddj-flx4), [DDJ-FLX4 controls in rekordbox](https://cdn.rekordbox.com/files/20221108163821/DDJ-FLX4_Hardware_Diagram_en.pdf), [Pioneer DJ mixer effects](https://www.pioneerdj.com/en/product/features/mixer/pro-fx-djm-750mk2/), [DJM effect list](https://www.delamar.de/dj/dj-effekte-50757), [Serato effect list](https://support.serato.com/hc/en-us/articles/10271055029263-DJ-FX-Channel-FX-list), [PhairDJ](https://github.com/mazer666/PhairDJ), [rust-dj-deck](https://github.com/hectorolisan/rust-dj-deck), [Backspn](https://github.com/suitux/Backspn), [Slint](https://github.com/slint-ui/slint), [Slint licence](https://github.com/slint-ui/slint/blob/master/LICENSE.md), [egui](https://github.com/emilk/egui), [Iced](https://github.com/iced-rs/iced), [cpal](https://docs.rs/crate/cpal/latest), [midir](https://github.com/Boddlnagg/midir), [Symphonia](https://docs.rs/crate/symphonia/latest), [Mixxx on the DDJ-FLX4](https://manual.mixxx.org/2.5/en/hardware/controllers/pioneer_ddj_flx4), [Mixxx FLX4 mapping](https://github.com/mixxxdj/mixxx/blob/main/res/controllers/Pioneer-DDJ-FLX4.midi.xml), [Signalsmith Stretch](https://github.com/Signalsmith-Audio/signalsmith-stretch), [Beat This! paper](https://arxiv.org/html/2407.21658v1), [All-In-One structure analyser](https://github.com/mir-aidj/all-in-one), [rekordbox phrase FAQ](https://rekordbox.com/en/support/faq/rekordbox7/), [libKeyFinder](https://www.github.com/mixxxdj/libkeyfinder), [Demucs ONNX](https://pypi.org/project/demucs-onnx/), [llama.cpp structured output](https://github.com/ggml-org/llama.cpp/blob/master/tools/server/README.md), [the 26 ms cue shift](https://dj-kb.readthedocs.io/dj_collection_converters/), [DJ mix alignment study, ISMIR 2020](https://arxiv.org/abs/2008.10267v1), [Density review](https://www.digitaldjtips.com/density-record-edit-master-dj-sets/), [JUCE](https://juce.com/get-juce/). Licence notes are a developer's reading, not legal advice.
