#!/usr/bin/env bash
#
# Builds dist/com.github.acuntex.takt_<version>_all.ipk from the release ARMv7 daemon and native
# screen (takt-app) plus the native webOS app entry, native service, LS2 dev-mode role files, and init.d entrypoint.
#
# The IPK is a plain ar archive with debian-binary, control.tar.gz and data.tar.gz.
# No rootfs paths are written. Staging happens under dist/ and is removed afterwards.
#
# Environment:
#   TAKT_BIN      prebuilt ARMv7 daemon binary (defaults to cargo zigbuild release output)
#   TAKT_APP_BIN  prebuilt ARMv7 takt-app binary (same default rule)
#   TARGET        Rust target (default armv7-unknown-linux-gnueabi)
#   CARGO         cargo executable (default cargo)
#   ALLOW_HOST_BUILD  1 allows a host-linked build when cargo-zigbuild is absent (experiments only;
#                 the result is not the glibc 2.24 artifact and must never be shipped)
#
# The package version is read from packaging/appinfo.json; there is no override.

set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PACKAGE_ID="com.github.acuntex.takt"
VERSION="$(python3 -c 'import json,sys;print(json.load(open(sys.argv[1]))["version"])' "$REPO_ROOT/packaging/appinfo.json")"
TARGET="${TARGET:-armv7-unknown-linux-gnueabi}"
CARGO="${CARGO:-cargo}"

# cargo-zigbuild needs a `zig` executable; allow a local unpacked toolchain.
if ! command -v zig >/dev/null 2>&1; then
  for candidate in "$HOME/zig/zig" /usr/local/bin/zig /opt/zig/zig; do
    if [[ -x "$candidate" ]]; then
      zig_dir="$(dirname "$candidate")"
      export PATH="$zig_dir:$PATH"
      break
    fi
  done
fi

DIST_DIR="$REPO_ROOT/dist"
BUILD_DIR="$DIST_DIR/.build-${PACKAGE_ID}"
IPK="$DIST_DIR/${PACKAGE_ID}_${VERSION}_all.ipk"
# IPK data is rooted at /media/developer/apps: use usr/palm/... (like webOS IPKs).
APP_DIR="$BUILD_DIR/data/usr/palm/applications/$PACKAGE_ID"
SERVICE_DIR="$BUILD_DIR/data/usr/palm/services/$PACKAGE_ID.service"
PACKAGES_DIR="$BUILD_DIR/data/usr/palm/packages/$PACKAGE_ID"
# appInstallService only extracts under /media/developer/apps on webOS. Keep the LS2
# dev-mode files and init.d entrypoint inside the service directory; postinst copies them
# into /var when it runs, and scripts/deploy.sh does the same explicitly.
LS2_DIR="$SERVICE_DIR/ls2"
INITD_DIR="$SERVICE_DIR/init.d"
INITD_NAME="90-start_takt"

# Resolves one ARMv7 binary: the prebuilt one named by the variable, or a fresh zigbuild of the crate.
# Always build: a stale target binary must never be packaged silently. Cargo is incremental.
resolve_binary() {
  local override="$1" crate_dir="$2" name="$3"
  local bin="$REPO_ROOT/$crate_dir/target/$TARGET/release/$name"
  if [[ -n "$override" ]]; then
    [[ -x "$override" ]] || {
      echo ">> FAIL: prebuilt $name is not executable: $override" >&2
      exit 1
    }
    echo "$override"
    return
  fi
  if ! "$CARGO" zigbuild --help >/dev/null 2>&1 && [[ "${ALLOW_HOST_BUILD:-0}" != "1" ]]; then
    # A plain `cargo build --target` links with the host toolchain: it is not the glibc 2.24
    # artifact the TV was tested against, and nothing downstream can tell the difference.
    echo ">> FAIL: cargo-zigbuild is missing; the release build needs it (set ALLOW_HOST_BUILD=1 to override)" >&2
    exit 1
  fi
  echo ">> building release ARMv7 $name ($TARGET, glibc 2.24) ..." >&2
  (
    cd "$REPO_ROOT/$crate_dir"
    if "$CARGO" zigbuild --help >/dev/null 2>&1; then
      "$CARGO" zigbuild --release --locked --target "$TARGET.2.24" >&2
    else
      echo ">> WARNING: host build, not the glibc 2.24 artifact" >&2
      "$CARGO" build --release --locked --target "$TARGET" >&2
    fi
  )
  [[ -x "$bin" ]] || {
    echo ">> FAIL: binary not found or not executable: $bin" >&2
    exit 1
  }
  echo "$bin"
}
BIN="$(resolve_binary "${TAKT_BIN:-}" daemon takt)"
APP_BIN="$(resolve_binary "${TAKT_APP_BIN:-}" app takt-app)"

rm -rf "$BUILD_DIR"
mkdir -p "$APP_DIR" "$SERVICE_DIR" "$LS2_DIR" "$INITD_DIR" "$PACKAGES_DIR" "$BUILD_DIR/control"

# --- control archive ---
printf '2.0\n' >"$BUILD_DIR/debian-binary"
cat >"$BUILD_DIR/control/control" <<EOF
Package: $PACKAGE_ID
Version: $VERSION
Architecture: all
Maintainer: takt-webos
Section: misc
Priority: optional
Installed-Size: $(du -sk "$BUILD_DIR/data" | cut -f1)
Description: Takt — Music Assistant client for LG webOS TVs
 Native screen (takt-app) for the local Takt daemon plus the native Luna service.
webOS-Package-Format-Version: 2
webOS-Packager-Version: x.y.x
EOF
chmod 0644 "$BUILD_DIR/control/control"

# --- webOS package metadata ---
cat >"$PACKAGES_DIR/packageinfo.json" <<EOF
{
  "id": "$PACKAGE_ID",
  "version": "$VERSION",
  "app": "$PACKAGE_ID"
}
EOF

# --- native app: appinfo (type native, main takt-app), icons and the binary ---
install -m 0644 "$REPO_ROOT/packaging/appinfo.json" "$APP_DIR/appinfo.json"
install -m 0644 "$REPO_ROOT/packaging/icon.png" "$APP_DIR/icon.png"
install -m 0644 "$REPO_ROOT/packaging/largeIcon.png" "$APP_DIR/largeIcon.png"
install -m 0644 "$REPO_ROOT/packaging/splash.png" "$APP_DIR/splash.png"
install -m 0755 "$REPO_ROOT/packaging/setup.sh" "$SERVICE_DIR/setup.sh"

# --- native service ---
install -m 0644 "$REPO_ROOT/packaging/services.json" "$SERVICE_DIR/services.json"
install -m 0755 "$REPO_ROOT/packaging/start.sh" "$SERVICE_DIR/start.sh"
install -m 0755 "$REPO_ROOT/packaging/init.d/$INITD_NAME" "$SERVICE_DIR/$INITD_NAME"
install -m 0755 "$BIN" "$SERVICE_DIR/takt"
install -m 0755 "$APP_BIN" "$APP_DIR/takt-app"

# Strip the staged copies only; never modify the prebuilt binaries. Rust release builds are already
# optimized; stripping keeps the IPK small and removes build-host paths from symbols.
strip_staged() {
  local file="$1"
  if command -v readelf >/dev/null 2>&1 &&
    ! grep -q '\.symtab' < <(LC_ALL=C readelf -S "$file"); then
    echo ">> $(basename "$file") is already stripped" >&2
  elif command -v arm-linux-gnueabi-strip >/dev/null 2>&1; then
    arm-linux-gnueabi-strip --strip-unneeded "$file"
  elif command -v arm-linux-gnueabihf-strip >/dev/null 2>&1; then
    arm-linux-gnueabihf-strip --strip-unneeded "$file"
  elif command -v strip >/dev/null 2>&1 &&
    strip --strip-unneeded "$file" 2>/dev/null; then
    :
  else
    echo ">> warning: no ARM-capable strip found; shipping $(basename "$file") as-is" >&2
  fi
}
strip_staged "$SERVICE_DIR/takt"
strip_staged "$APP_DIR/takt-app"

# --- LS2 dev-mode role/manifest/service files (Task 9 requirement) ---
ls2_copy() {
  local relative="$1"
  mkdir -p "$LS2_DIR/$(dirname "$relative")"
  install -m 0644 "$REPO_ROOT/packaging/ls2/$relative" "$LS2_DIR/$relative"
}
for file in "$REPO_ROOT"/packaging/ls2/*/*; do
  ls2_copy "${file#"$REPO_ROOT"/packaging/ls2/}"
done

# --- init.d entrypoint stays inside the service dir; postinst/deploy links it ---
install -m 0755 "$REPO_ROOT/packaging/init.d/$INITD_NAME" "$INITD_DIR/$INITD_NAME"

# --- the app's entry point must exist: webOS starts what appinfo.json names as `main` ---
main_file="$(python3 -c 'import json,sys;print(json.load(open(sys.argv[1]))["main"])' "$APP_DIR/appinfo.json")"
[[ -x "$APP_DIR/$main_file" ]] || {
  echo ">> FAIL: appinfo.json names main=$main_file but it is not an executable in the app directory" >&2
  exit 1
}

# --- every picture appinfo.json names must be in the app directory ---
for key in icon largeIcon splashBackground; do
  picture="$(python3 -c 'import json,sys;print(json.load(open(sys.argv[1])).get(sys.argv[2], ""))' "$APP_DIR/appinfo.json" "$key")"
  [[ -z "$picture" || -f "$APP_DIR/$picture" ]] || {
    echo ">> FAIL: appinfo.json names $key=$picture but it is not in the app directory" >&2
    exit 1
  }
done

# --- validate the staged binaries before writing the final artifact ---
binary_machine="unknown"
for staged in "$SERVICE_DIR/takt" "$APP_DIR/takt-app"; do
  if command -v readelf >/dev/null 2>&1; then
    binary_machine="$(LC_ALL=C readelf -h "$staged" | awk '/Machine:/{print $2}')"
  fi
  if [[ "$binary_machine" != "ARM" && "$binary_machine" != "unknown" ]]; then
    echo ">> FAIL: staged $(basename "$staged") is not ARM (readelf Machine: $binary_machine)" >&2
    exit 1
  fi
done

# --- assemble ---
# The control file is created before staging; refresh the size after all payload files exist.
sed -i "s/^Installed-Size:.*/Installed-Size: $(du -sb "$BUILD_DIR/data" | cut -f1)/" \
  "$BUILD_DIR/control/control"
tar --owner=0 --group=0 --numeric-owner -czf "$BUILD_DIR/control.tar.gz" \
  -C "$BUILD_DIR/control" control
tar --owner=0 --group=0 --numeric-owner -czf "$BUILD_DIR/data.tar.gz" -C "$BUILD_DIR/data" usr
mkdir -p "$DIST_DIR"
rm -f "$IPK"
(cd "$BUILD_DIR" && ar rcsD "$IPK" debian-binary control.tar.gz data.tar.gz)
rm -rf "$BUILD_DIR"

echo ">> built $IPK" >&2
echo ">> daemon binary: $BIN, app binary: $APP_BIN ($binary_machine)" >&2
