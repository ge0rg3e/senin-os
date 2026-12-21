# Desktop updates

Open **Settings → Updates** to see all three sections on one page. Press **F5** to refresh package lists, scan graphics hardware and check for a new desktop release.

- **Senin Desktop** shows the installed version, available releases and the previous version. Select **Check** to look for a new release.
- **Operating system** lists system packages. Select **Refresh** to reload package lists. Choose **Update** for one package or **Update all** for this section.
- **Drivers** shows graphics adapters, recommended installations and driver package updates.

Application updates are in **App Center → App Updates**.

To install a desktop release, select **Update** under **Senin Desktop**, confirm and authorize the change in Terminal. Save your
work and sign out and back in. **Roll back** switches to the previous desktop
without a network connection.

In a normal installed session the compositor checks 45 seconds after sign-in,
then every six hours. It retries failed checks after 30 minutes. Clicking an
update notification opens the Updates page. Quiet mode suppresses banners.
The greeter, safe mode and live sessions skip automatic checks.

To check and install from a terminal, run

```sh
senin-update check
sudo senin-update install
```

Save work and sign out and back in. To return to the previous desktop, run
`sudo senin-update rollback` from Terminal or a text console and sign in again.
Rollback works offline. Debian system packages use APT.

The updater uses the latest public release of `ge0rg3e/senin-os`.
It verifies the Ed25519 signature on `desktop.txt`, compares numeric versions,
and verifies the SHA-256 digest of `senin-desktop-amd64.tar.gz` before extraction.
The compositor, seven native apps and updater live together under
`/usr/local/lib/senin/X.Y.Z`. Launchers follow the atomically replaced
`current` symlink. Old versions stay on disk for running sessions and rollback.

## Develop from a text console

While the desktop works, run `senin-dev setup` as a regular user with sudo
access. It installs missing build tools, clones Senin into `~/senin` or
reuses the checkout in the current directory, builds the desktop and installs
Codex CLI under `~/.local` if needed. Run the printed Codex path to sign in.
Existing checkouts keep their local changes and branch. The first setup needs
network access. Rebuilding cached dependencies can work offline.

Press Ctrl+Alt+F3 and sign in. The graphical session uses VT7. From the root
of your checkout, edit the code or run `codex`. Then run:

```sh
senin-update local
```

This builds the working tree including uncommitted edits as your user. After
compilation, sudo authorizes installation of the compositor and seven apps
for all users. The installed updater stays available for recovery. Local
builds work without a public key or GitHub release. Only install trusted code,
since the compositor also runs the sign-in screen.

Save work and sign out. If the graphical session is stuck, the following
command ends it, including unsaved work, and starts the login screen:

```sh
sudo systemctl restart greetd
```

Switch back with Ctrl+Alt+F7 if needed. If the new desktop fails, use
Ctrl+Alt+F3 again and run `sudo senin-update rollback` for the preceding
build or `sudo senin-update restore` for the original base of the current
local builds. Then restart greetd. If repeated failures have rate-limited the
service, run `sudo systemctl reset-failed greetd` before restarting it.
Inspect logs with `journalctl -b -t senin-session`.

### Boot and startup recovery

Tap **Esc** at startup to open GRUB. **Senin OS (boot logs)** shows
startup messages for one boot.
**Senin OS (safe graphics)** selects CPU rendering, the packaged wallpaper
and temporary default appearance settings. **Senin OS (text console)**
boots to a console login. If a graphics module hangs even in text mode,
**Senin OS (GPU recovery console)** disables modesetting and blocks NVIDIA
and Nouveau modules for one boot. This needs a working firmware framebuffer.
Read the previous boot with `sudo journalctl -b -1 -u senin-display -u greetd`.
Reboot normally after repairs. To reset appearance permanently, move
`${XDG_CONFIG_HOME:-$HOME/.config}/senin/appearance.conf` to a backup while
signed out of the graphical session.

An abnormal compositor exit within 30 seconds counts as a startup failure.
The X11 startup watchdog also reports a failure if the first frame takes
over 90 seconds. It stops monitoring once the compositor presents that frame.
The next launch for that account uses safe graphics. After two failures the
launcher tries the previous desktop if available. Three failures add a
15-second delay to further starts. A clean exit, a new active version or a
reboot clears the failure sequence. Recovery leaves the system-wide version
selection to the administrator. The greeter and each login have independent
counters. For a hang or an X server failure use the text console.

### Updating an earlier Senin installation

The GRUB entries, development helper and X11 launcher are system files.
On an installed Debian 13 Senin system with versioned binaries and GRUB, run
these commands from a trusted checkout to add them to an existing installation.

```sh
sudo install -m755 distro/common/senin-dev distro/vm/senin-xclient /usr/local/bin/
sudo install -m755 distro/iso/config/includes.chroot/etc/grub.d/11_senin /etc/grub.d/
sudo install -m644 distro/iso/config/includes.chroot/etc/default/grub.d/senin.cfg /etc/default/grub.d/
sudo update-grub
```

Install the matching compositor with `senin-update local` for temporary
appearance settings. The VM preview uses direct kernel boot. Add
`senin.safe=1` or `systemd.unit=multi-user.target` to its kernel arguments
to test these modes.

Local builds use `X.Y.Z+local.<timestamp>`. Online checks compare against
X.Y.Z. Installing a newer signed release switches away from your local build.
The checkout and Cargo cache are independent of installed versions.

## Publishing

Generate a signing key once in a private directory outside the checkout.

```sh
umask 077
openssl genpkey -algorithm Ed25519 -out private.pem
openssl pkey -in private.pem -pubout -out public.pem
```

In the repository's Actions settings, set secret `SENIN_UPDATE_PRIVATE_KEY`
to the entire private PEM and variable `SENIN_UPDATE_PUBLIC_KEY` to the public
PEM. The same public key belongs in `distro/common/senin-update-public.pem`.
Keep the private key outside the repository. Keep the same pair across
releases so existing installations can authenticate updates.

Publish a GitHub Release tagged `vX.Y.Z` from the tested commit. Use increasing
numeric versions without leading zeros. Mark the stable release as latest.
The [desktop workflow](../.github/workflows/desktop.yml) builds and tests the
amd64 desktop on Debian 13, signs the manifest, and attaches
`senin-desktop-amd64.tar.gz`, `desktop.txt` and `desktop.sig` to the release.
Wait for all three files before checking for updates. A manual run builds
an unsigned test artifact at version `0.0.0` and skips publication.

[Build installation media locally](../distro/iso/BUILD.md). New images include
the repository's public key by default. Local builds default to version
`0.0.0`. Set `SENIN_VERSION` when packaging a specific release, for example
`sudo env SENIN_VERSION=1.0.0 bash distro/iso/build.sh target/release dist/iso`.

## Existing installations without a signing key

For an older installation that already has `senin-update` but lacks
`/usr/local/lib/senin/public.pem`, install the trusted public key once from
a verified Senin checkout. After the first signed release is available, run

```sh
sudo install -Dm644 distro/common/senin-update-public.pem /usr/local/lib/senin/public.pem
senin-update check
sudo senin-update install
```

Sign out and back in to use the new desktop and its graphical update controls.

## Existing installations with standalone binaries

From a trusted checkout on Debian 13 amd64, build the updater with
`cargo build --locked --release -p senin-update`. Run the following once
from the checkout with the trusted public key path and installed version
adjusted for the machine. Use a text console with the desktop signed out.

```bash
set -eu
sudo apt-get install curl openssl ca-certificates
base=/usr/local/lib/senin
version=0.0.0
sudo install -Dm644 /path/to/public.pem "$base/public.pem"
sudo install -d "$base/$version"
sudo install -m755 target/release/senin-update "$base/$version/"
for app in senin-{compositor,files,terminal,editor,media,settings}; do
    sudo install -m755 "/usr/local/bin/$app" "$base/$version/"
done
sudo ln -sT "$version" "$base/current"
for app in senin-{compositor,files,terminal,editor,media,settings,update}; do
    sudo ln -sfT "$base/current/$app" "/usr/local/bin/$app"
done
senin-update check
```
