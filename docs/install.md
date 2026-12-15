# Install

Takt is installed from the **Homebrew Channel** as an IPK. There is no SSH step for users.

## What you need

- A rooted LG TV with webOS 4.x and the Homebrew Channel.
- Music Assistant 2.10.x on the same network.
- Nothing else: no terminal, no token, no account.

## Add the repository

1. Open **Homebrew Channel → Settings → Repositories → Add repository**.
2. Enter `https://raw.githubusercontent.com/acuntex/takt/main/repo/apps.json` (the Channel loads the
   URL verbatim, so it has to be exactly this address).
3. Open the repository list and install **Takt**.

Takt also appears in the central `webosbrew/apps-repo` once it is listed there.

## First start

The install never opens Takt. Start it from the launcher when you want it.

Every time the app starts it runs `setup.sh` through the Homebrew Channel, and again after about 5 s
and 12 s while the daemon is silent. The script registers the service and starts the daemon; the
daemon creates `/media/internal/takt.json`. Then:

- **Daemon answers** → the UI opens and Music Assistant can stream to Takt.
- **Daemon still silent after about 30 s** → **“Takt needs one restart”** appears with **Reboot
  now** / **Not now**. **Reboot now** restarts the TV; if that fails the screen says so. After the
  reboot the daemon starts by itself, and Music Assistant can stream without opening the app again.
  **Not now** (or Back) returns to the waiting screen, which keeps saying that Takt is not running
  yet.

The identity copy is **not** the master: the daemon creates and keeps its configuration in
`/media/internal/takt.json`. `setup.sh` copies it next to the service binary when that sibling is
missing, as the fallback for the jailed service — on an update the service directory is recreated
and the first start after the update makes the copy again. Settings and the Music Assistant approval
live in `/media/internal/takt.json` and survive updates and reinstalls.

## Uninstall

Remove Takt in the Homebrew Channel. The app and service directories are removed;
`/media/internal/takt.json` stays, so the Music Assistant approval survives a later reinstall. Back
that file up only before reflashing or resetting the TV.

## Recovering a wiped `/media/developer/apps`

If `/media/developer/apps` was deleted, the TV keeps running until the next reboot, but the Homebrew
Channel's service directory is gone, so SSH and root come back only after the Channel is restored.
Do this before any reboot, and only after the user confirmed it in chat:

1. Download the Homebrew Channel release IPK and its manifest from
   `https://github.com/webosbrew/webos-homebrew-channel/releases` (the version that was installed).
   Check `sha256sum <ipk>` against the sha256 in the manifest.
2. On the host, in a new empty directory: `ar x <ipk>`.
3. On the TV: `mkdir -p /media/developer/apps`. Then, from the host:
   `cat data.tar.gz | ssh root@<tv-ip> 'tar -xzf - -C /media/developer/apps'`.
4. Do the same for the other apps that were installed (for example PicCap, from its own release
   page); their settings are lost.
5. Install Takt as in `scripts/install-tv.sh`.
6. Ask the user, then reboot. The Luna sockets in `/var/run` are recreated by the boot, and the
   Channel's boot hook restores root and SSH. If `reboot` does nothing, `reboot -f`.

`/media/internal/takt.json` is not touched by any of this.

## Updates

Install the newer IPK from the same repository. The update recreates the service directory, so open
Takt once afterwards to reinstall the service descriptor; the settings and the Music Assistant
approval stay. The launcher rescan needs a reboot only when the app id or name changes.

After updating from 0.1.1, open Takt once: the update stops the old daemon, and the app starts the
new one (the screen asks for a restart only if that does not work). The settings and the Music
Assistant approval stay.

_Developers building or deploying from this repository use `CONTRIBUTING.md`;
`scripts/install-tv.sh` and `scripts/deploy.sh` are maintainer tools, not the supported install
path._
