---
name: deploy-tv
description: Build the ARM binaries and IPK and install it on the TV. Start it with /deploy-tv.
disable-model-invocation: true
---

Build and deploy $ARGUMENTS (default: the current tree) to the TV:

1. `unset TAKT_BIN`, `packaging/build-ipk.sh` and record
   `sha256sum dist/com.github.acuntex.takt_<version>_all.ipk`.
2. `TV_HOST=<tv-ip> TV_PASSWORD=... IPK="$PWD/dist/com.github.acuntex.takt_<version>_all.ipk" bash scripts/install-tv.sh`
   (add `--reboot` only if the app id/appinfo name changed; ask the user first).
3. Check that the daemon answers, close and reopen the app, and compare the running binaries with
   the artifact: steps 3 to 5 of "Before merge: the device check" in
   [`docs/release-process.md`](../../../docs/release-process.md). Report the hashes.

Never reboot or relaunch the app while the user is watching something. If the TV is in use, stop
after step 1 and report that the install is pending.
