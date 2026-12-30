# Patched for Segue

This is openDJ 0.9.8's copy of `signalsmith-stretch` 0.1.3 (MIT, see the
licence files; openDJ's own change is described in `OPENDJ.md`). It does key
lock: changing the tempo without changing the key.

Segue changes one thing, in `signalsmith-stretch/signalsmith-stretch.h`: the
random numbers it uses start from a fixed seed, and start again on every
`reset()`. The library uses them when sound is stretched to more than twice its
length, such as when a deck with key lock is dragged backwards. Upstream seeds
them from the system, so the same moves came out as different sound each time
and a saved mix could not be replayed exactly.

`rough_handling_with_key_lock_replays_identically` in `crates/player` fails
without this change.

Drop this copy if openDJ or the library offers a fixed seed.
