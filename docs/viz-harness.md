# The visualizer harness

The native screen reacts to the `viz` data of Music Assistant (beats, loudness, spectrum). Its
calibration values are not guesses: a host harness records the stream next to the audio it was for,
derives the values, and replays the recording through the real engine against a table of criteria.
Everything here runs on the host; nothing touches the TV.

## Record

1. Start the daemon on the host with the `pacat` and `pactl` stand-ins first in its `PATH`, so the
   audio lands in a file:
   `VIZ_OUT=<dir> PATH=scripts/viz/shim:$PATH TAKT_CONFIG=<dir>/takt.json daemon/target/release/takt`.
2. Record the daemon's events: `TAKT_DAEMON=<host:port> node scripts/viz/record.js <dir>` (Ctrl-C
   stops it). `<dir>` then holds `events.jsonl`, `chunks.jsonl` and `pcm.raw`.
3. Play on a **second player** of Music Assistant that the host daemon registers, never on the TV's
   player: a streaming service allows one stream at a time, so stop the TV player first and leave it
   as it was.
4. **Use short tracks (two minutes at most).** A long track costs minutes of recording and hides
   nothing a short one does not show; the harness handles any length, but you will repeat runs.

## What Music Assistant does with beats

- A **first play** of a track has no beats (the stream's header says `beat: false`, the list is
  empty). The beats come from an analysis that is stored after the track was heard. Four tracks on
  two Music Assistant versions showed it.
- A **second play** has the beats up front (`beat: true`). Record a track twice and use the second
  run for anything about beats.
- The loudness and spectrum frames are sent from the first play on, 3 to 6 seconds ahead of the
  audio, every 33 ms.

## Read a recording

- `node scripts/viz/analyze.js <dir>`: per track the beats against the audio onsets (median, spread
  and how many matched), the beats after the last onset, after quiet and after the end. Its
  cross-correlation column is **unreliable on periodic audio** (a click track reads hundreds of
  milliseconds off); the median over matched onsets is the number to use.
- `node scripts/viz/calibrate.js <dir | features.json>...`: the values the app should start with,
  derived from the recordings and printed next to the constants read from `app/src/calib.rs`: the
  beat offset (with a trusted flag: at least 80 % of the beats matched and a spread of 30 ms or
  less), the loudness 5th and 95th percentile, band means and gains, the quiet share, the share of
  time the dance energy sits at an end, the frame cadence and how far ahead frames are dated.
- `node scripts/viz/calibrate.js --export <dir> <features.json>` keeps the viz events and the audio
  onsets without the audio: a corpus of these is small enough to keep and holds no copyrighted
  material. Keep it outside the repository.

## Dating the daemon's onsets

The daemon detects onsets in the audio it plays (`daemon/src/onset.rs`). On a recorded click track
(its `pcm.raw`, the part that is the click track) an ignored test dates the detector against the
clicks themselves:

```sh
cd daemon && TAKT_CLICK_PCM=<dir>/pcm.raw TAKT_CLICK_FROM=<s> TAKT_CLICK_SECS=<s> \
  cargo test --locked --release click_track_dating -- --ignored --nocapture
```

On the 2.10 release candidate it reads +2 ms median (-1 to +8 ms between the 10th and 90th
percentile) with every click matched, so the detector adds no lead of its own. What stays unmeasured
on the host is `LEAD`, the player's own cushion before a chunk is heard: that needs the TV.

## Replay

`cargo test` in `app/` replays synthetic music, click, fade, pause and clear streams through the
queue and the engine and checks one table of criteria (the module doc of `app/src/replay.rs`). To
judge recorded runs too:

```sh
TAKT_VIZ_CORPUS=<dir of features files> cargo test --locked --release a_recorded_corpus -- --nocapture
```

Files named `music-`, `click-` or `fade-` are held to the matching column of the table; other files
are only printed.

## When Music Assistant changes its version

1. Record a click track (`120bpm Metronome and Click track` or any exact 2 Hz click), twice: it is
   the cheapest exact reference. Record a drum track and a piece of music the same way.
2. `node scripts/viz/calibrate.js` over the new recordings and the corpus. Read the proposed values
   against the constants.
3. The **beat lead** (`BEAT_LEAD_MS` in `app/src/react.rs`) ships only if two independent trusted
   tracks agree within 30 ms and the offset is later than the 45 ms a viewer tolerates for a late
   beat. On the 2.10 release candidate the offset is +26 ms on a click track and a drum solo, so the
   lead stays 0.
4. Change a constant only with a test that fails first, replay the corpus, and put the new
   recordings' features into the corpus.

## What the harness cannot measure

- Look and feel: sizes, easing, how lively a mode reads. That is the design's call.
- The TV's own output latency and audio delay: a slow-motion video of the TV, by a person.
- Whether a lateness is noticed: the tolerances (45 ms late, 20 ms early) are assumptions.

## Tempo and phase from the onsets

How well do the daemon's onsets alone give the tempo and the phase of the music? A causal estimator
(autocorrelation of the onsets of the last 8 s with a comb and a prior around 120 BPM, phase from
the circular mean of the onsets) is replayed against Music Assistant's beats of the same track, so
only tracks with beats (a second play) are scored:

```sh
cd daemon && TAKT_DUMP_PCM=<dir>/pcm.raw cargo test --locked --release dump_onsets \
  -- --ignored --nocapture | grep ^ONSET | cut -d' ' -f2- > <onsets.txt>
node scripts/viz/tempo.js <dir> <onsets.txt>
```

On the three recorded runs the tempo is right (within 6 %) for 63 to 100 % of the beats on four of
five tracks, and the phase is weak on music: a median error of 77 to 139 ms against Music
Assistant's beats and 7 to 41 % of the beats within 50 ms. A click track gives 100 % and 22 ms. The
onsets cluster on the strong hits, which are not always the beat (a snare on 2 and 4 against a kick
on 1 and 3), and at most four a second leaves little to lock onto at fast tempos.
