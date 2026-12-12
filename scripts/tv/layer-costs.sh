#!/usr/bin/env bash
# Plays one track per layer variant on the TV and prints the app's last frame lines of each, to see
# which layer of the playing screen costs frames (docs/viz-harness.md). Same environment as
# scenario.js (TAKT_TV_OK=1, TV_HOST, MA_WS_URL, MA_TOKEN_FILE, MA_QUEUE), plus TRACK, the URI of a
# track longer than 40 s. The layers are put back at the end.
#   scripts/tv/layer-costs.sh [variant ...]   (default: none and every layer on its own)
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
: "${TRACK:?TRACK is required}" "${TV_HOST:?TV_HOST is required}"
variants=("$@")
[ ${#variants[@]} -gt 0 ] || variants=(none room lights vignette shadow cover ring sheen texts figure caption progress brand)
ssh_tv() { ssh -o BatchMode=yes "root@$TV_HOST" "$@" 2>/dev/null; }
for v in "${variants[@]}"; do
  names=$v
  [ "$v" = none ] && names=""
  node "$here/scenario.js" "layers $names" restart-app "play $TRACK" "wait 32" >/dev/null
  echo "== $v"
  ssh_tv 'grep "^frames" /tmp/takt-app.log | tail -3'
done
node "$here/scenario.js" layers stop >/dev/null
