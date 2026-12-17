---
name: webos-tv-debugging
description:
  Use when the TV screen looks stale or wrong, the picture stutters, a deployed change is not
  visible, the app is not reachable, or leave behaviour must be verified on the real LG webOS TV.
---

# Debugging the TV screen

The screen is the native app `takt-app` (SDL2, GLES2, `app/`). It reads the daemon's HTTP API and
SSE stream from `http://127.0.0.1:3927/`. There is no web page and no browser inspector.

## Read from the host

`TV_HOST` must be set, and `TV_PASSWORD` for SSH (see `webos-tv-manual-install`).

```sh
export TV_HOST=<tv-ip>                 # no default
export TV_PASSWORD=...                 # never commit it
scripts/tv-ssh.sh 'curl -s http://127.0.0.1:3927/api/status'
scripts/tv-ssh.sh 'tail -40 /tmp/takt-app.log'   # the app: title changed, artwork, frame lines
scripts/tv-ssh.sh 'tail -40 /tmp/takt.log'       # the daemon
node scripts/ma/ma.mjs players                   # Music Assistant player states
```

To see a screen state without the TV, draw a still from the app on the host (`TAKT_SHOT`, a recorded
session or `scripts/app-fake-daemon.js`): [`docs/viz-harness.md`](../../../docs/viz-harness.md).

## First questions on a stale screen

1. **Is the running binary the new one?** Compare `sha256sum /proc/$(pgrep -x takt)/exe` and
   `/proc/$(pgrep -x takt-app)/exe` on the TV with the binaries inside the built IPK.
2. **Was the app closed and reopened?** An app that stays open keeps running the old binary. The
   commands are in [`docs/release-process.md`](../../../docs/release-process.md), step 4.
3. **Is a tried build still in place?** `scripts/tv/push-app.sh` leaves one until `--back`.

## Stutter

The app writes a `frames` line to `/tmp/takt-app.log` every 5 s; its period follows the TV's output
(20 ms at 50 Hz, 16.7 ms at 60 Hz). `scripts/tv/layer-costs.sh` leaves one layer out per run to find
the costly one (`docs/viz-harness.md`, "What a layer costs in frames"). Compare with the same track
and state.

## Verify leave behaviour

Play something, switch to another TV app. The daemon owns the rule through a held foreground
subscription: `/tmp/takt.log` must show one `[takt] leaving: foreground is <app>; pausing` line and
`api/status` `state: paused`, `muted: false`; `ma.mjs players` agrees. Only the first foreign app
after a return to Takt pauses. `GET /api/foreground` reports the answer the watchdog saw.

## Do not disturb

The TV is shared with the user. Do not launch, close, reboot or change volume while the user is
watching something. Ask first when a reboot is required (new app or changed app name).
