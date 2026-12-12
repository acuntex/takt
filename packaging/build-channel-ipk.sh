#!/usr/bin/env bash
#
# Builds the Homebrew-Channel IPK with ares-package: the app directory plus the native service.
# The service carries services.json (id/name = <app>.service, executable takt), setup.sh, the
# packaged LS2 descriptors and the init script. No maintainer scripts are shipped.

set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO_ROOT"
TARGET="${TARGET:-armv7-unknown-linux-gnueabi}"
BIN="${TAKT_BIN:-$REPO_ROOT/daemon/target/$TARGET/release/takt}"
APP_BIN="${TAKT_APP_BIN:-$REPO_ROOT/app/target/$TARGET/release/takt-app}"
VERSION="$(python3 -c 'import json;print(json.load(open("packaging/appinfo.json"))["version"])')"
ID="$(python3 -c 'import json;print(json.load(open("packaging/appinfo.json"))["id"])')"

[ -x "$BIN" ] || { echo "no ARM binary at $BIN (build it first)" >&2; exit 1; }
[ -x "$APP_BIN" ] || { echo "no ARM app binary at $APP_BIN (build it first)" >&2; exit 1; }

STAGE="$(mktemp -d)"
trap 'rm -rf "$STAGE"' EXIT
mkdir -p "$STAGE/app" "$STAGE/service" "$REPO_ROOT/dist"

install -m 0644 packaging/appinfo.json "$STAGE/app/appinfo.json"
install -m 0755 "$APP_BIN" "$STAGE/app/takt-app"
install -m 0644 packaging/icon.png "$STAGE/app/icon.png"
install -m 0644 packaging/largeIcon.png "$STAGE/app/largeIcon.png"
install -m 0644 packaging/splash.png "$STAGE/app/splash.png"

install -m 0644 packaging/services.json "$STAGE/service/services.json"
install -m 0755 packaging/start.sh "$STAGE/service/start.sh"
install -m 0755 packaging/setup.sh "$STAGE/service/setup.sh"
install -m 0755 packaging/init.d/90-start_takt "$STAGE/service/90-start_takt"
install -m 0755 "$BIN" "$STAGE/service/takt"
cp -R packaging/ls2 "$STAGE/service/ls2"

# A stale IPK from an earlier run must never pass for this one.
rm -f "$REPO_ROOT/dist/channel/${ID}_${VERSION}_"*.ipk
npx --yes --package @webos-tools/cli@3.2.6 ares-package \
    "$STAGE/app" "$STAGE/service" -o "$REPO_ROOT/dist/channel"
# ares-package names the file after the architecture it finds: with a native app that is `arm`.
# The release, the generator and the Channel index use the `_all` name, so the file gets it here.
if [ -f "$REPO_ROOT/dist/channel/${ID}_${VERSION}_arm.ipk" ]; then
    mv -f "$REPO_ROOT/dist/channel/${ID}_${VERSION}_arm.ipk" "$REPO_ROOT/dist/channel/${ID}_${VERSION}_all.ipk"
fi
[ -f "$REPO_ROOT/dist/channel/${ID}_${VERSION}_all.ipk" ] || { echo "ares-package wrote no IPK" >&2; exit 1; }
echo ">> built $REPO_ROOT/dist/channel/${ID}_${VERSION}_all.ipk"
