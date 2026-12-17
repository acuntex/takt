# How playback behaves

The short version is in the [README](../README.md). This page has the details.

## Volume

**The TV volume rules the loudness.** Takt never writes it: the remote (or the soundbar's own
control) is the only way to change how loud Takt is. Music Assistant is always told 100; a volume
command from it changes nothing and is answered with 100 again. Its slider stays visible because the
Sendspin client always announces volume support.

Takt's own PulseAudio sink `pcm_output` (override with `TAKT_PULSE_SINK`) is set to 100 % at every
stream start, so no level left behind there adds to the TV volume. A missing or failing `pactl` is
logged and affects neither playback nor the daemon.

The TV UI and `/api/status` show the TV's own level. When the sound goes to an external speaker
(ARC, optical) the TV often knows no level: `/api/status` then has `volume: null` (never a
made-up 0) and `volume_scenario` names the route, such as `mastervolume_ext_speaker_arc`. Mute still
follows the TV. With an external speaker the TV screen shows no volume chip, for the level or for
mute.

Mute works from both sides: a Music Assistant mute sets the TV mute, and a mute from the remote is
reported to Music Assistant while playing. A mute or unmute the TV does not take is undone: Takt and
Music Assistant go back to the state from before.

## Pause, mute and leaving the app

Pause stops the decoder and player children instead of muting the TV. Killing `pacat` discards the
audio buffered in its pipe and in PulseAudio, so the pause is silent without a device-wide mute, and
the next stream starts with fresh children. Mute stays user intent: an explicit MA or remote mute is
recorded, reported and survives later stream starts. A pause never leaves a mute behind, because it
never sets one.

The daemon owns the "viewer left" rule. A held foreground subscription pauses on the first foreign
app or input, with a five-second query fallback. The webOS Home overlay alone does not pause.

## Screensaver

A veto is held from service start and renewed every 60 seconds for as long as the daemon runs, so
the panel and the screensaver stay off even when nothing is playing. It does not wake the TV from
standby and does not cover the idle-to-standby path; see the Auto Power Off note in the README.

## Group synchronisation

The client schedules playout itself and writes each frame shortly before its deadline. The **TV
audio delay** row (`output_delay_ms`) compensates a receiver behind the TV's audio port: start at 0,
play the same track on a second player in the group, and step in 10 ms until the two line up by ear.

A server that knows the receiver's chain can correct the same value with the `set_output_delay`
player command, which the client advertises. The last writer wins and the value survives reboots.

## Live TV and other apps

In Live TV mode the tuner audio bypasses the PulseAudio sink, so Takt is not audible there. There is
no ducking in v1: music keeps playing when another app makes a sound.
