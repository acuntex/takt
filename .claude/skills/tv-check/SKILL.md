---
name: tv-check
description: Inspect the running app on the TV and read its frame times. Start it with /tv-check.
disable-model-invocation: true
---

Inspect the running app on the TV and summarize (reading only; `TV_HOST` and `TV_PASSWORD` as in
`webos-tv-manual-install`):

1. `scripts/tv-ssh.sh 'curl -s http://127.0.0.1:3927/api/status'`: state, server, volume.
2. `scripts/tv-ssh.sh 'sha256sum /proc/$(pgrep -x takt)/exe /proc/$(pgrep -x takt-app)/exe'`: which
   binaries run.
3. `scripts/tv-ssh.sh 'grep "^frames" /tmp/takt-app.log | tail -6'`: frame period p50 and p95 (the
   TV's output sets it: 20 ms at 50 Hz, 16.7 ms at 60 Hz) and the frames over 22 ms.

Report state, binary hashes and frame times, and anything that looks stale. There is no screenshot
of the running TV: for a look question, ask the user what they see, or draw a still on the host
([`docs/viz-harness.md`](../../../docs/viz-harness.md)) if $ARGUMENTS names a visual change. Do not
relaunch or reboot the TV.
