<p align="center">
  <img src="docs/assets/icon.png" width="104" height="104" alt="Takt">
</p>

# Takt

A Music Assistant player for a rooted LG TV.

[![CI](https://github.com/acuntex/takt/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/acuntex/takt/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/acuntex/takt?color=17161c)](https://github.com/acuntex/takt/releases/latest)
[![License: MIT](https://img.shields.io/badge/license-MIT-17161c)](LICENSE)
[![MSRV](https://img.shields.io/badge/MSRV-1.89-17161c)](CONTRIBUTING.md)

Takt turns a rooted LG webOS 4 TV into a Music Assistant player: press play, and the TV plays
through its own speakers and draws the music.

<p align="center">
  <img src="docs/assets/figure.gif" width="360" alt="Takt's beat figure: a T-shaped figure with a dot above it that conducts the bar and lands on the plane on every beat">
</p>

## What it does

![The playing screen: a tilted cover standing on a straight edge, the beat figure in the middle, the title in large letters on the right, time, artist and album below, a sky of dots in the cover's colours behind](docs/assets/screen-playing.png)

- A native TV screen built from flat shapes. Cover, beat figure and title stand on a straight edge,
  the plane, in front of a sky of dots; the colours come from Music Assistant's palette for the
  track.
- The screen follows the music; see [What moves, and why](#what-moves-and-why).
- The remote pauses, skips, seeks and changes the volume; the Magic Remote's pointer works too.
- Leaves the volume to the TV. Music Assistant shows 100 and its slider changes nothing; mute works
  from both sides.
- Pauses when you leave the app for another one; the Home overlay alone does not pause.
- Keeps the screensaver and the panel off while the daemon runs.
- Plays in sync with other players, with the audio delay row to trim the rest.
- Finds the server over mDNS if the configured address stops answering at the next start or
  connection rebuild.

The details of volume and mute, the leave rule and `output_delay_ms` are in
[`docs/behaviour.md`](docs/behaviour.md).

### Built in Rust, no browser

The daemon and the TV screen are both written in Rust. The screen draws with the TV's own SDL2 and
GLES2 libraries, and the daemon decodes and plays through the TV's GStreamer and PulseAudio tools.
There is no web view and no browser engine.

### What it costs the TV

Measured over 5 minutes of music on a webOS 4 TV with a 4-core ARM processor:

|                | TV screen | Daemon | Audio helpers (GStreamer, `pacat`) | Total |
| -------------- | --------- | ------ | ---------------------------------- | ----- |
| CPU (one core) | 26 %      | 10 %   | 2.5 %                              | 38 %  |
| Memory (RSS)   | 50 MB     | 7 MB   | 6 MB                               | 65 MB |

All figures are approximate. The total is under 10 % of the whole CPU. The screen draws 50 or 60
frames per second, following the TV's output.

### What moves, and why

![The playing screen in motion: the dot conducts above the T, rings run through the dots, the cover sinks and sways](docs/assets/moving.webp)

| In the music                        | What that means                                                         | On the screen                                                                                     |
| ----------------------------------- | ----------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------- |
| Every beat                          | The steady pulse you tap your foot to                                   | The dot lands on the plane, the T's bar tips (on the one it dips), a ring runs up through the sky |
| Every beat, once the tempo is known | The same pulse, once its speed is known                                 | The cover bends its knees and sways from side to side; the title ticks in colour                  |
| The first beat of a bar             | Beats come in small groups, often counted “1, 2, 3, 4”; this is the “1” | The T flashes and the cover goes deeper; needs a track that marks its downbeats                   |
| A kick (low end)                    | The deep thump of the bass drum                                         | The T's stem gives way, the floor brightens and two runners shoot out along the plane             |
| A hit in the middle range           | A sharp hit, such as a snare drum or a clap                             | The cover pops slightly                                                                           |
| A hit in the highs                  | A short, bright sound, such as a hi-hat or a cymbal                     | A light band flashes across the cover                                                             |
| The spectrum                        | How much deep, middle and high sound there is right now                 | It is the skyline of the floor, bass in the middle and treble at the edges                        |
| The loudest frequency               | The pitch, low or high, that stands out most right now                  | Two markers on the floor point it out                                                             |
| Loudness over a few seconds         | Whether the passage is calm or powerful, not single hits                | The dot's gesture grows and shrinks                                                               |
| A track change                      | The next song starts                                                    | Cover and title sink, the new colours spread from the figure in a hard circle                     |

A track heard for the first time has no beat data yet: until the tempo is found, the kicks move
cover and sky and the dot circles above the T. Where the beats come from is written under the time,
for example **Beats known · 4/4 · 100 BPM**. **Beat reaction** in Settings sets how strongly the
picture answers: **Off** leaves it still, **Subtle** halves it (the dot keeps its full gesture).

## What you need

A rooted LG TV with webOS 4.x, the Homebrew Channel, and Music Assistant 2.10.x on the same network.
No computer, terminal, account or token.

## Install

Takt is a Homebrew Channel app. Add this repository to the channel:

1. Open **Homebrew Channel → Settings → Repositories → Add repository**.
2. Paste `https://raw.githubusercontent.com/acuntex/takt/main/repo/apps.json` (the Channel loads the
   URL verbatim, so it has to be exactly this address).
3. Open the repository list and install **Takt**.

The install never opens the app. On the first start Takt sets up its service; if the daemon does not
answer, the app offers a single reboot.

## First run

1. If Music Assistant asks whether to allow Takt, approve it. The settings live in
   `/media/internal/takt.json`, so the approval survives a reinstall; back that file up only before
   reflashing or resetting the TV.
2. Pick Takt as the player in Music Assistant and press play.

## Settings

![The Settings sheet with the rows Setup PIN, Server, Player name, TV audio delay, Beat reaction and About](docs/assets/screen-settings.png)

Open them with OK when nothing is playing, or from the controls while music plays.

![The screen when nothing plays: the words "Nothing playing", the player's name and server address, and hints for Settings and Exit](docs/assets/screen-idle.png)

| Row            | What it does                                                                     |
| -------------- | -------------------------------------------------------------------------------- |
| Setup PIN      | The boot PIN, hidden until **Reveal**. Only writes from another machine need it. |
| Server         | The Music Assistant address and whether Takt is connected to it.                 |
| Player name    | The name Music Assistant shows. A new name needs a restart of the service.       |
| TV audio delay | Delay for a soundbar or receiver behind ARC/optical; see below.                  |
| Beat reaction  | How strongly the screen moves with the music: **Off**, **Subtle** or **Lively**. |
| About          | The version and credits.                                                         |

Two things to set besides:

- **Auto Power Off off**, in the TV's own settings. The daemon holds a screensaver veto from service
  start, which keeps the panel awake, but the idle-to-standby path is the TV's own: without this the
  TV switches itself off mid-album.
- **Optional: TV audio delay.** If the TV feeds a soundbar or receiver, group playback can be tens
  of milliseconds off. Step in 10 ms while another player runs until both line up. It applies live
  and is stored.

## Known limits and project status

Takt is free-time work: one TV, one network, one person's evenings. There is no support and no
release schedule; issues are read, but nothing is promised. The Sendspin protocol is still a
technical preview, so expect rough edges.

- Music Assistant has beat data for a track only from its second play; on a first play Takt
  estimates the beat from the sound, which works best for steady rhythms. Released Music Assistant
  marks no downbeats ([#337](https://github.com/acuntex/takt/issues/337)).
- In Live TV mode the tuner bypasses the PulseAudio sink, so Takt is inaudible there.
- **Takt does not show up in Music Assistant.** Approve it if asked. After renaming the player,
  restart the TV once so the service reloads.
- **The first start shows “Takt needs one restart”.** Press **Reboot now**; after the reboot the
  daemon starts by itself.

## Build on it

- [`docs/install.md`](docs/install.md): install, uninstall, manual steps
- [`docs/configuration.md`](docs/configuration.md): `takt.json`, PIN, API, server discovery
- [`docs/behaviour.md`](docs/behaviour.md): what happens during playback
- [`CONTRIBUTING.md`](CONTRIBUTING.md): gates and commit conventions
- [`AGENTS.md`](AGENTS.md): repository layout, the TV harnesses and the hard rules

## Why “Takt”

Takt is German for beat, bar and time; the T of the logo is the plane of the beat and the fall of
the one. I built it in the evenings around November 2026 because I wanted the TV in my living room
to be a proper Music Assistant player: no phone in the middle, no cast target, no browser tab that
has to stay awake.

## Credits and license

The Sendspin protocol is published by the Open Home Foundation. Takt is an unofficial client, not
affiliated with or endorsed by the Open Home Foundation, Music Assistant or LG. It builds on
[Music Assistant](https://www.music-assistant.io/), [GStreamer](https://gstreamer.freedesktop.org/)
and [PulseAudio](https://www.freedesktop.org/wiki/Software/PulseAudio/), and speaks
[Sendspin](https://github.com/Sendspin/spec) through the
[`syncspin`](https://github.com/acuntex/syncspin) client library.

The stage typeface is [Anton](https://fonts.google.com/specimen/Anton), Copyright 2020 The Anton
Project Authors, used under the SIL Open Font License 1.1; the licence ships in
[`app/assets/OFL.txt`](app/assets/OFL.txt).

MIT, see [`LICENSE`](LICENSE).
