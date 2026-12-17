---
name: sendspin-player-runtime
description:
  Use when touching the native Sendspin daemon - protocol/noise handshake, playback state, sink,
  volume or mute handling, reconnect, screensaver veto, or pause/stop behaviour on the LG TV.
---

# Sendspin player runtime

`daemon/` is a native Rust player: Noise-encrypted Sendspin over WebSocket -> FLAC decode
(GStreamer) -> PulseAudio sink `pcm_output`. The TV app (`app/`) only talks to the daemon's HTTP
API/SSE. The Sendspin protocol itself (Noise handshake, session, volume messages, reconnect) lives
in the external `syncspin` crate, pinned to an exact crates.io version; the daemon only maps its
events onto the TV and the sink. Bumping it means changing that version in `daemon/Cargo.toml` after
reviewing the upstream changelog.

## Non-negotiables

- **Encrypted only.** Noise `KKpsk2` with Music Assistant's Sentinel guest mode (`client/hello`
  includes the X25519 identity). No unencrypted/legacy fallback; MA 2.10+ refuses it anyway.
- **Stable identity.** The client ID and secret live in `/media/internal/takt.json` (0600, atomic
  writes). Keep the keypair across rebuilds and reinstalls; MA would see a new player and need
  re-approval.
- **Volume is the TV's.** The daemon never writes the TV volume. MA is always told 100 (`MA_VOLUME`
  in `app.rs`, sent with `ControlHandle::report_volume`), also in answer to a volume command; the
  client always advertises `volume`, so MA keeps its slider. The TV level is only read, for the UI
  and `/api/status`.
- **Mute is user intent.** An MA `mute` command or a mute pressed on the remote sets and records the
  TV mute, is reported to MA while playing, and survives track changes, seeks, pause/resume and
  reconnects. A `setMuted` that fails or gets no reply is taken back in the daemon and reported to
  MA as the previous state. The daemon never mutes the TV on its own: on `stream/end` it stops the
  sink, and killing `pacat` discards the audio still buffered in its pipe and in PulseAudio (`pacat`
  has no flush API; its buffer dies with the process). `Action::FlushSink` stays as the client's
  barrier and is a no-op here; the stop is what makes a pause silent. The next `stream/start` opens
  a fresh pipeline, and `[takt] pipeline open <n> ms` in the log measures that resume cost.
- **A gap of dropped frames is made up.** The client drops late frames and reports the gap
  (`Sink::skipped`). Up to 200 ms the sink queues that much silence, so `pacat`'s buffer keeps its
  fill. A longer gap may have run the player dry (it holds under 500 ms), so the sink restarts the
  children and the new player prebuffers back onto the timeline; onset and tempo state start over. A
  new player that was given no audio yet gets neither.
- **The sink stays at full scale.** `pcm_output` is set to 100 % at every stream start and never
  follows the TV volume. A missing `pactl` logs and degrades, never stops audio.
- **App leave is the daemon's.** A held Luna subscription
  (`com.webos.applicationManager/getForegroundAppInfo` with `{"subscribe":true}`) pushes every
  foreground change; `daemon/src/watchdog.rs` pauses once per departure while `Playing` through an
  ordinary `pause` (`ControlHandle::pause`), and falls back to a 5 s query when no push arrives.
  There is no app-leave special case in the pause path: the pause stops the sink and never touches
  the TV mute. Our app, the launcher overlay raised by Back and Home (`com.webos.app.home`,
  `com.webos.app.launcher`) and an unnamed foreground do not pause; only another app or TV input
  does. The app has no leave rule; `GET /api/foreground` stays as the readout of what the watchdog
  sees.
- **Reconnect is the client's.** A drop shows `connecting` in the UI (the client retries 1/2/4 … 30
  s on its own); the daemon shows `error` only after 30 s of failed retries. A fatal sink error ends
  the connection, so the daemon rebuilds sink + client with the same backoff.
- **Screensaver veto** is registered/renewed through Luna; keep the renewal loop when touching the
  worker.

## Where things live

| Path                          | Purpose                                                  |
| ----------------------------- | -------------------------------------------------------- |
| `syncspin-client` (crates.io) | Session, Noise handshake, events, volume reporting       |
| `daemon/src/app.rs`           | Client event -> actions, volume/mute, pause stop         |
| `daemon/src/sink/gst.rs`      | `Sink` impl: gst/pacat pipeline, header priming, flush   |
| `daemon/src/sink/process.rs`  | GStreamer/pacat children, 1.5 s PCM bridge, analyzer tap |
| `daemon/src/luna/`            | TV volume events, screensaver veto                       |
| `daemon/src/http/`            | API, SSE, `no-store` headers                             |
| `daemon/src/visual.rs`        | 3-band PCM analyzer, stale fallback to silence           |

## Verification

```sh
cd daemon
cargo fmt --check
cargo test          # playback/sink/http/luna/config/... suites
```

Hardware checks: `scripts/tv-ssh.sh 'curl -s http://127.0.0.1:3927/api/status'`,
`node scripts/ma/ma.mjs players`, and `cat /tmp/takt.log` on the TV. Takt plays at the TV's volume,
so check it before starting playback.
