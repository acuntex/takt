#!/usr/bin/env bash
#
# Tries an app build on the TV: copies only takt-app over the installed one and restarts the app, or
# goes back to the installed binary (docs/viz-harness.md). No package, no reboot.
#
# Environment:
#   TV_HOST       TV address or hostname (required, no default; see README.md)
#   TV_HELPER     SSH helper (default: scripts/tv-ssh.sh in this repo)
#   TV_PASSWORD   root password, read by the default helper (or TV_ASKPASS: an askpass program)
#   TAKT_APP_BIN  prebuilt ARMv7 takt-app (default: the release build of app/)
#   TARGET        Rust target (default armv7-unknown-linux-gnueabi)
#
# Usage:
#   TV_HOST=<tv-ip> scripts/tv/push-app.sh          # try the build
#   TV_HOST=<tv-ip> scripts/tv/push-app.sh --back   # run the installed binary again

set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
TV_HOST="${TV_HOST:-}"
TV_HELPER="${TV_HELPER:-$REPO_ROOT/scripts/tv-ssh.sh}"
TARGET="${TARGET:-armv7-unknown-linux-gnueabi}"
BIN="${TAKT_APP_BIN:-$REPO_ROOT/app/target/$TARGET/release/takt-app}"
APP_ID="com.github.acuntex.takt"
APP_DIR="/media/developer/apps/usr/palm/applications/$APP_ID"

if [[ -z "$TV_HOST" ]]; then
  echo ">> FAIL: set TV_HOST to the TV address or hostname (see README.md)" >&2
  exit 2
fi
if [[ $# -gt 1 || ($# -eq 1 && "$1" != "--back") ]]; then
  echo ">> FAIL: the only argument is --back" >&2
  exit 2
fi
if [[ ! -x "$TV_HELPER" ]]; then
  echo ">> FAIL: TV_HELPER is not executable: $TV_HELPER (see README.md)" >&2
  exit 1
fi

tv() { "$TV_HELPER" "$@"; }

# On the TV, beside takt-app: takt-app.installed is the binary the package brought, takt-app.tried
# the hashes of the pushed ones, takt-app.pushed a second name of the last pushed file. takt-app is
# still the tried one only while it is that very file: an install writes a new one, also when it
# brings the same build.
# shellcheck disable=SC2016 # expands on the TV
ours='[ takt-app -ef takt-app.pushed ] && grep -qx "$(sha256sum takt-app | cut -d" " -f1)" takt-app.tried'
if [[ "${1:-}" == "--back" ]]; then
  tv "set -e
cd '$APP_DIR'
[ -f takt-app.installed ] || { echo '>> FAIL: no tried version on the TV' >&2; exit 1; }
if $ours; then
  mv takt-app.installed takt-app
else
  echo '>> a newer install replaced the tried version; keeping it'
  rm -f takt-app.installed
fi
rm -f takt-app.tried takt-app.pushed
echo \"runs now \$(sha256sum takt-app | cut -d' ' -f1)\""
else
  if [[ ! -f "$BIN" ]]; then
    echo ">> FAIL: no app binary at $BIN (build it first, see docs/viz-harness.md)" >&2
    exit 1
  fi
  sum="$(sha256sum "$BIN" | cut -d' ' -f1)"
  tv "set -e
cd '$APP_DIR'
[ -f takt-app ] || { echo '>> FAIL: the app is not installed' >&2; exit 1; }
cat > takt-app.new || { rm -f takt-app.new; exit 1; }
if [ \"\$(sha256sum takt-app.new | cut -d' ' -f1)\" != $sum ]; then
  rm -f takt-app.new
  echo '>> FAIL: the copy is damaged; nothing changed' >&2
  exit 1
fi
if [ ! -f takt-app.installed ] || ! { $ours; }; then
  cp -p takt-app takt-app.installed
  rm -f takt-app.tried
fi
echo $sum >> takt-app.tried
chmod 0755 takt-app.new
ln -f takt-app.new takt-app.pushed
mv takt-app.new takt-app
echo \"installed \$(sha256sum takt-app.installed | cut -d' ' -f1)\"
echo 'tried     $sum'" <"$BIN"
fi

echo ">> restarting the app ..."
tv "pids() {
  for p in /proc/[0-9]*; do
    case \"\$(tr '\\0' ' ' 2>/dev/null < \$p/cmdline)\" in /media/*/takt-app*) echo \${p#/proc/} ;; esac
  done
}
sleep 2 | luna-send -n 1 -f luna://com.webos.applicationManager/closeByAppId '{\"id\":\"$APP_ID\"}' >/dev/null
i=0
while [ -n \"\$(pids)\" ] && [ \$i -lt 10 ]; do sleep 1; i=\$((i + 1)); done
left=\$(pids)
[ -z \"\$left\" ] || { kill -9 \$left; sleep 1; }
sleep 2 | luna-send -n 1 -f luna://com.webos.applicationManager/launch '{\"id\":\"$APP_ID\"}' >/dev/null
sleep 5
[ -n \"\$(pids)\" ] || { echo '>> FAIL: the app is not running (--back restores the installed one)' >&2; exit 1; }"
echo ">> done"
