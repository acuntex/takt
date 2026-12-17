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

The daemon dates an onset and the pulse on the stream's sample clock: an anchor, plus the sample
over 48 000, plus `LEAD`. The anchor is the mean of the hand-over times less the audio handed over
by then. It follows them with a time constant of 10 s, so it keeps up with a player clock that
drifts, and a hand-over more than 200 ms off sets it anew (the player ran dry or paused). One
hand-over alone says little about when its audio is heard. On the host the audio arrives every 96 ms
and goes to the player at once as three writes (8192, 8192 and 2048 bytes), 629 s of hand-overs
spread by 22 ms in three groups. Dating each chunk by its own hand-over therefore put the onsets
into two groups 40 ms apart: the recorded dates less the same onsets replayed on the recorded audio
had a standard deviation of 27.3 ms over 1795 onsets. On the sample clock the same measurement reads
0.7 ms over 505 onsets, in one group.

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
(autocorrelation of the onsets of the last 8 s with a comb and a prior around 120 BPM, folded into
70 to 140 BPM, phase from the circular mean of the onsets) is replayed against Music Assistant's
beats of the same track, so only tracks with beats (a second play) are scored. The variants take the
phase from all onsets or from the low band only, over 8 or 24 s (with a re-lock when the short phase
disagrees for 1 s), on the daemon's onsets (at most four a second before #342) or on a looser cap
(refractory 120 ms):

```sh
cd daemon && TAKT_DUMP_PCM=<dir>/pcm.raw cargo test --locked --release dump_onsets \
  -- --ignored --nocapture | grep ^ONSET | cut -d' ' -f2- > <onsets.txt>
TAKT_DUMP_REFRACTORY=5760 ... > <uncapped.txt>   # the same with the looser cap
node scripts/viz/tempo.js <dir> <onsets.txt> <uncapped.txt>
```

It prints per track and variant: the tempo within 3 %, the median phase error and its bias, the
beats within 50 and 100 ms, the time to a lock, the jitter (standard deviation of the error over 10
s) and how often a predicted beat falls within 80 ms of a low-band onset. A click track gives 22 ms
and 100 %. On music no variant gets the phase within 60 ms: the median error is 59 to 178 ms and at
most 58 % of the beats are within 100 ms. The onsets cluster on the strong hits, which are not
always the beat, and a longer window or the low band alone do not fix that. A looser cap helps the
drum solo only (phase 44 ms, 54 % within 50 ms).

The flux variants (`TAKT_DUMP_FLUX=1` adds the per-hop flux of the three bands to the dump, a fourth
argument of `tempo.js` reads it) take the tempo and the phase from the continuous onset-strength
curve (the band flux minus its 0.5 s moving average) instead of the peak-picked onsets. That is the
variant that works: on the drum solo, flux over all bands and 16 s gives a phase median of 9 ms with
91 % of the beats within 50 ms and a jitter of 13 ms; on a 111 BPM track 15 to 21 ms, 94 % within 50
ms and a jitter of 15 to 27 ms; a click track 1 ms. A 100 BPM track (phase 85 to 132 ms) and a 176
BPM track (tempo 0 %) still fail.

### The daemon's own estimate

The daemon runs the flux estimator itself (`daemon/src/tempo.rs`) and sends the result as the viz
batch's `pulse` field (about four times a second while playing above the quiet floor). The same
estimator is replayed on a recording and scored against Music Assistant's beats:

```sh
cd daemon && TAKT_DUMP_PULSE=1 TAKT_DUMP_PCM=<dir>/pcm.raw cargo test --locked --release \
  dump_onsets -- --ignored --nocapture | grep ^PULSE | cut -d' ' -f2- > <pulse.txt>
node scripts/viz/pulse.js <dir> <pulse.txt>
```

It prints per track how often the estimate is locked, the tempo within 3 % while locked, the phase
error while locked (median, share within 50 ms) and the false lock (share more than 100 ms off) and
the time to the first lock. Its last two columns tell a steady lag from a wandering phase, which the
distance columns cannot: the information gain of the phase errors while locked (after the beat
evaluation of `mir_eval`: 41 bins over the beat interval, log2(41) = 5.36 bit minus the entropy of
their histogram, so one steady error holds all of it and a phase that wanders next to none) and
their signed median (Music Assistant's beat minus the estimate's next beat: positive when the
estimate comes first). The gain does not see how large a steady error is, a steady sit on a wrong
strong point reads as high as a steady lag, and an error of about half a period spreads over the two
end bins and reads up to 1 bit lower; so it stands next to the other columns and the click track
run, not in their place. The estimator is meant for steady, clear rhythms. The gate takes the raw
autocorrelation peak folded into 70 to 140 BPM, finds the phase as the argmax of the envelope on the
beat grid, and locks only if the grid stands out from the half-beat points (contrast at least 1.30)
and the peak ratio, the jitter and the ambiguity rule hold. Off-beat music (reggae: the skank on the
half-beat points) has a clear period and a grid that hardly stands out, so a second, weaker lock
holds a contrast of at least 1.10 with a peak ratio of 0.70, a jitter of at most 20 ms and no rival
period for 2 s (it unlocks below 1.10); its confidence, and with it the swing, is half size at
contrast 1.15 and full from 1.6. Below the clean contrast the phase may sit on the skank, so the low
band (kick, one-drop) is compared at the grid and half a period after it: the phase moves half a
period when the other one leads by 15 % for four updates in a row, and the daemon's log calls that
an off-beat lock (`offbeat` in the gate, `scripts/viz/pulse.js` reports its share). On the recorded
corpus a click track, a drum solo, a 111 BPM and two 120 BPM tracks lock to 94 to 99 % of their
updates with a phase median of 8 to 16 ms and 90 to 100 % of the beats within 50 ms (one of the 120
BPM tracks has 10 % more than 100 ms off). A 100 BPM track locks to 81 % of its updates at the right
period but a steady 75 to 125 ms off Music Assistant's beats: with `scripts/viz/grids.js` the
contrast of Music Assistant's grid (minus the output delay) is 1.41, the estimator's 1.15 and the
estimator's shifted half a period 0.82, so the estimator sits on the wrong strong point and Music
Assistant's dating is not the cause. Its gain is 1.90 bit with a signed median of +122 ms (the
estimate comes first), against 4.96 bit and +12 ms on the click track, 3.43 bit on the drum solo and
3.13 bit on the 111 BPM track: the error has a clear centre but is far less steady than on the
tracks that lock well. Trying the 2:3, 3:2, 3:4 and 4:3 relatives of the raw peak as extra
candidates (scored comb times contrast) made a 120 BPM track worse (locked 24 %, 46 % more than 100
ms off, on 4:3 and 3:2 grids), so only the raw peak is used. Choosing among the four phases a
quarter period apart by the contrast of the low band (the kick) was tried as well: it moved the 100
BPM track from 81 % to 74 % false lock but made a 120 BPM track much worse (false lock 10 % to 79 %,
phase median 8 to 130 ms), so it was not adopted and the 100 BPM track stays a known false lock.
Tempi above 140 BPM are folded and not claimed: the corpus has no long clip of 150 to 180 BPM.

### The estimator per excerpt

`dump_beats` replays the estimator over many excerpts of one recording, each with a fresh onset
detector and a fresh estimator, which is how a set of short clips (a public dataset cut into one
file) is scored without the state of one clip leaking into the next:

```sh
cd daemon && TAKT_DUMP_TRACKER=tempo TAKT_DUMP_PCM=<dir>/pcm.raw TAKT_DUMP_JOBS=<jobs.json> \
  cargo test --locked --release dump_beats -- --ignored --nocapture \
  | grep ^PULSE | cut -d' ' -f2- > <pulse.txt>
```

`TAKT_DUMP_PCM` is 48 kHz S16LE stereo, `TAKT_DUMP_JOBS` a JSON list `[{"startByte":N,"bytes":N}]`
(one entry per excerpt) and `TAKT_DUMP_TRACKER` the estimator (`tempo` or `beat`). The lines are
those of `dump_onsets` but for the `PULSE` line (centre, next beat, period, confidence, locked,
gate), with the centre and the next beat as sample positions in the whole file, and a closing
`TIMING` line gives the time spent in the estimator against the seconds of audio. With
`TAKT_DUMP_NOISE=white` or `pink` (and `TAKT_DUMP_NOISE_SECS`, default 300) the replay runs on
generated noise instead, to check that noise stays unlocked. For the beat tracker, white and pink
noise stay 0 % locked, and a recorded 10-minute pad (a PCM file replayed as one job) 0.00 % (the old
estimator 1.03 %).

In the app (`app/src/tempo.rs`) the pulse is carried on between the messages, a new message moves
the phase by at most a quarter period per beat, and while the estimator says it is locked it rocks
the cover with the same amplitudes as the beats, walks the figure's dot and rings the halo on its
beats (gain: confidence times what the server's beats do not already carry; the onset accents give
way by half). Without a message it fades after 2 s and is gone after 4 s.

## What the daemon sent during a session

`node scripts/viz/plays.js <dir>` turns a `record.js` recording into one line per play (a skip back
to a title heard before is a new play): seconds, beats and the rate, when the first beat came, the
share of the pulse locked and its tempo, onsets, clears and the artwork revision against the bound
one. With `TV_HOST` set it appends what the app logged about beats, clears and covers
(`takt-app: beat ...`, `takt-app: clear ...`), so the daemon's and the app's view of a play sit side
by side.

## Jumps in the figure and the cover

The app's reaction engine is replayed on a recording, and the largest step of the dot's walk, the
cover's tilt and the dot's pop between two frames at 60 Hz is measured; every step beyond a jump's
size is listed with its time (ms from the first viz event):

```sh
cd app && TAKT_VIZ_RECORDING=<dir>/events.jsonl cargo test --locked --release \
  a_recording_is_replayed -- --nocapture | grep -E '^(STEPS|JUMP)'
```

On two recorded sessions the dot stepped up to 1.98 segments in one frame (a clear, the handover
from the pulse to the server's beats); with the dot and the tilt limited to 12 segments and 20
degrees per second the largest step is 0.2 segments and 0.33 degrees.

## A picture of a moment

The app draws the screen at a given second of a recording, without a daemon, a network or the intro,
and the same every time: the recording is played on a clock of its own, in steps of at most 1/60 s,
and each line takes effect at its own time. `app/fixtures/session` is a made-up recording of two
tracks of 14 s each (a first play without beats and a locked pulse from 6 s, then a track with known
beats); `node scripts/viz/session.js <dir>` writes it again.

```sh
(cd app && cargo build --release --locked)
SDL_VIDEODRIVER=offscreen TAKT_SESSION=app/fixtures/session TAKT_SESSION_AT=20.5 \
  TAKT_SHOT=<out>/moment.png app/target/release/takt-app
```

`TAKT_SESSION_TO=<s>` makes a series instead, `TAKT_SESSION_FPS=<n>` frames a second (30 without it)
from `TAKT_SESSION_AT` up to that second, saved beside `TAKT_SHOT` as `moment-0000.png` and on; the
frame at `TAKT_SESSION_TO` is not one of them. Each picture is saved before the next is drawn. A
series becomes a film with `ffmpeg`:

```sh
SDL_VIDEODRIVER=offscreen TAKT_SESSION=app/fixtures/session TAKT_SESSION_AT=13 \
  TAKT_SESSION_TO=16 TAKT_SESSION_FPS=50 TAKT_SHOT=<out>/moment.png app/target/release/takt-app
ffmpeg -framerate 50 -i <out>/moment-%04d.png -c:v libx264 -pix_fmt yuv420p <out>/moment.mp4
```

A second past the recording's end, a `TAKT_SESSION_TO` that is not after `TAKT_SESSION_AT`, a frame
rate of 0 or a value that is no number ends the app with a message and a failure code. With a
session the other `TAKT_SHOT_*` switches, `TAKT_DOCK`, `TAKT_POINTER`, `TAKT_SETTINGS` and
`TAKT_VOLUME` have no effect.

`TAKT_SESSION_FIGURE=1` draws the new screen's figure alone, between sky and floor, instead of the
screen: what it does at that second of the music, for a still or a series.

An own recording of `scripts/viz/record.js` plays as it is. Its covers are not in it: save each by
hand beside `events.jsonl` as `cover-<artwork_revision>.png` or `.jpg` (a revision without a file
shows the sleeve). Nobody presses a key in a recording, so after 30 s (15 s when not playing) the
screen goes idle as it does on the TV. Keep own recordings and their pictures outside the
repository: real covers and titles never go into it.

## The picture test

```sh
(cd app && cargo build --release --locked)
node scripts/picture-test.js app/target/release/takt-app
```

It draws eight stills with Mesa's software renderer (four moments of the made-up session, the new
screen's figure, the shape sheet, the intro and the About card) and fails when the app does not end
well (a shader that does not compile or link ends it with the log), writes no picture, or a picture
is nearly one colour or has far too many colours. The CI job `picture` runs it. It compares no
reference pictures, since a software GL draws different pixels on different CPUs, so it says nothing
about the look. It cannot see what only the TV's GPU does: llvmpipe computes everything in high
precision.

## A scripted session on the TV

`scripts/tv/scenario.js` restarts the app, starts music through Music Assistant, skips, waits for a
title and ends with one report (plays, the engine's largest steps on the recording, the app's trace
lines and frame log). It needs `TAKT_TV_OK=1` (the app is closed and the music replaced; the volume
is never touched), `TV_HOST`, `MA_WS_URL`, `MA_TOKEN_FILE` and `MA_QUEUE`; the steps are listed in
the script's header. The app's trace lines (`beat N since the clear`, `clear after N`,
`title changed`, `artwork`) are in `/tmp/takt-app.log`. Beats due `-2.6 s` right after an app start
are the backlog of a stream the app joined; after a clear they are on time.

## Trying a build on the TV

`scripts/tv/push-app.sh` copies only `takt-app` over the installed one and restarts the app, without
a package or a reboot. It needs `TV_HOST` and the environment of `scripts/tv-ssh.sh` (`TV_PASSWORD`,
or `TV_HELPER` for a helper of your own). The daemon is not touched. The app is closed and launched
again, so ask first if someone is watching.

```sh
(cd app && cargo zigbuild --release --locked --target armv7-unknown-linux-gnueabi.2.24)
TV_HOST=<tv-ip> scripts/tv/push-app.sh
TV_HOST=<tv-ip> scripts/tv/push-app.sh --back   # the installed binary runs again
```

The installed binary stays beside the tried one as `takt-app.installed` in the app's directory, and
`takt-app.tried` lists the hashes of the pushed ones (`takt-app.pushed` is a second name of the last
one). A second push keeps the first backup, and after a new install `--back` keeps the newer binary.
The script prints both hashes. `TAKT_APP_BIN` names another binary.

## What a layer costs in frames

The file `/tmp/takt-layers` on the TV (or the variable `TAKT_LAYERS`) lists layers of the playing
screen to leave out at the next start of the app: `room`, `lights`, `vignette`, `shadow`, `cover`,
`ring`, `sheen`, `texts`, `figure`, `caption`, `progress`, `brand`. Without it every layer is drawn.
`scripts/tv/layer-costs.sh` plays one track per variant (`TRACK` is a Music Assistant URI; the
environment is that of `scenario.js`) and prints the last frame lines of each; without arguments it
takes every name from the table in `app/src/layers.rs`. `draw` in the frame line is the time up to
the swap: when it sits at the panel's period (20 ms at 50 Hz) the app waits for a buffer, so the
frame cost is in the GPU or the compositor and not in the app's CPU.

The room was the layer that cost: with it left out the playing screen ran at the panel's 50 Hz, with
it in about 34 fps. It is now worked out at half the frame's size (960x540) into a texture and
stretched by one quad, and only when something it is made of changes (the picture, the look, the
lights, the veil). The dither's blocks are the texels of that field; the quad adds no noise
(`TAKT_DITHER`: `block`, the default, `pixel` or `off`, see below). `TAKT_ROOM_RES=480` (or the file
`/tmp/takt-room-res`) makes the field a quarter of the frame, the fallback if half does not keep the
budget (`draw` p95 about 21 ms, 240 frames per 5 s or more).

## What the dither does to a gradient

The room's noise is laid in its field, before the field rounds to 8 bits: noise added to a value
that is already rounded blurs the edge of a step but cannot dither the gradient between two levels.
`TAKT_DITHER` (or the file `/tmp/takt-dither` on the TV) picks how:

| Mode    | Noise (triangular)   | Field                                     |
| ------- | -------------------- | ----------------------------------------- |
| `block` | 1.5 levels per texel | half the frame, so a texel is a 2x2 block |
| `pixel` | 1 level per pixel    | the whole frame, whatever `TAKT_ROOM_RES` |
| `off`   | none                 | half the frame                            |

`pixel` is for comparison only: its field has four times the texels of the default.

A host with GL measures the modes on the gradient test (a dark ramp through the room's pass over the
top half of the frame). The app needs a daemon to reach its screen; the fake one will do:

```sh
(cd app && cargo build --release --locked)
node scripts/app-fake-daemon.js empty 39511 &
for mode in off pixel block; do
  TAKT_DAEMON=127.0.0.1:39511 TAKT_GRADIENT_TEST=1 TAKT_DITHER=$mode \
    TAKT_SHOT=/path/$mode.png ./app/target/release/takt-app
done
python3 scripts/dither-ramp.py /path/off.png /path/pixel.png /path/block.png
```

`scripts/dither-ramp.py` prints, per shot, the RMS distance in levels between the mean of every
column of the dithered half and the ideal ramp (the strip as the GPU stretches it, then the floor).
The ideal is worked out in the script from the same formulas as the shader, so a mode whose noise
does not match its constants in `app/src/dither.rs` shows here. Measured on a desktop GPU:

| Mode    | All channels |
| ------- | ------------ |
| `off`   | 0.269        |
| `pixel` | 0.054        |
| `block` | 0.073        |

Rounding alone is about 0.29 (a uniform error of one level); a mode near that value does not dither.
Before the noise moved into the field, `pixel` measured 0.275.

## What a panel may do to the dither

The framebuffer is not what the eye gets: a TV works on the picture after the app, and a stage that
rounds again can bring back the steps the dither removed. `scripts/viz/panel-model.py` passes the
same gradient shots through four models of such a stage and prints the ripple that is left:

```sh
python3 scripts/viz/panel-model.py /path/off.png /path/pixel.png /path/block.png
```

| Stage     | Stands for                                                                |
| --------- | ------------------------------------------------------------------------- |
| `none`    | the shot as it is                                                         |
| `limited` | a second rounding: full to limited range (16 to 235) and back             |
| `smooth`  | a noise filter: the mean of a 9x9 box, which takes the grain, then rounds |
| `quant4`  | fewer bits near black: rounded to steps of 4 levels (6 bits)              |

The ripple is the distance in levels between the mean of every column of the dithered half and the
ideal ramp, as a moving mean over 16 columns (a contour is wide, the grain is not), peak to peak,
for the worst channel. Measured on a desktop GPU:

| Mode    | `none` | `limited` | `smooth` | `quant4` |
| ------- | ------ | --------- | -------- | -------- |
| `off`   | 0.93   | 1.91      | 0.93     | 3.92     |
| `pixel` | 0.09   | 0.90      | 0.77     | 2.34     |
| `block` | 0.16   | 0.83      | 0.61     | 1.73     |

The bar of a stage is its `off` value: what that stage leaves of a gradient with no dither at all. A
mode near the `off` value of a column shows contours after that stage. The stages are models, not
measurements of a TV; which one a panel resembles shows only on the panel.

### What one panel did

Seen once, on the maintainer's webOS 4 TV, from the seat. These are observations of one panel, not
measurements, and nothing in the harness reproduces them:

- The app's frame is not the cause: read back on the TV's GPU, the gradient test measures the same
  as on the host, and the idle room is the host's picture in about 95 % of its pixels (the app's own
  shot on each).
- The panel shows 8 bits: the grey test strip without dither has the steps of the frame, and with
  the dither it is nearly smooth.
- The room's dark violet still shows contour lines, at rest and worse while the lights pulse with
  the music, when the lines move. No picture mode or picture option of the TV changes that.
- A ramp in the room's violet shows steps with the dither where the grey one does not. The likely
  reason, not measured: the noise is the same for red, green and blue, so it is noise in brightness
  only, and a stage that works on colour separately gets no dither there. The models above look at
  one channel at a time and cannot show this.

What was tried on the room, none of it in the code:

| Change                                             | Seen on the panel                           |
| -------------------------------------------------- | ------------------------------------------- |
| Noise of 3 levels in blocks                        | weaker lines, grain too coarse              |
| Noise per pixel (`pixel`)                          | no difference                               |
| An ordered pattern in place of the random noise    | the lines came back                         |
| A room picture of 960x540 in place of 480x270      | a little better                             |
| A noise of its own per colour, standing            | clearly weaker at rest, more flicker played |
| ... new noise every frame                          | smoother, but it flickers                   |
| ... the same noise, its sign turned every frame    | better, and calm                            |
| ... with the 960x540 picture and 3 levels of noise | weaker again, calm; the moving lines stay   |
| ... with 5 levels                                  | as with 3                                   |

The best of these weakens the contours and does not remove them. By the code, the room rounds to 8
bits twice: its picture, then its field, and the dither is built for the second. That a TV rounds a
third time after the frame is assumed from what the panel showed.
