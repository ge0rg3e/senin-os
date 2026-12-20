# Install Senin OS

Senin's amd64 hybrid ISO can boot from a USB drive or a virtual DVD. It includes a live desktop, a graphical installer, and a text installer. It uses Debian 13 (trixie) and Debian Installer's live mode, which copies the Senin desktop from the ISO to the selected disk. [Debian Live Installer documentation](https://live-team.pages.debian.net/live-manual/html/live-manual/customizing-installer.en.html)

## Boot and install

The live desktop signs you in automatically as `senin`. You can explore the desktop and open the installer without a password. The account you create during installation is separate and uses the password you choose.

1. Download `senin-amd64.iso` and `SHA256SUMS` from the same GitHub release or build. On Linux, run `sha256sum -c SHA256SUMS` next to the ISO. On Windows, run `Get-FileHash .\senin-amd64.iso -Algorithm SHA256` in PowerShell and compare the hash with the manifest.
2. Write the ISO to a USB drive in raw image mode, or attach it as a DVD to an amd64 VM with an empty virtual disk. Writing the USB image erases that USB drive.
3. Choose **Try Senin OS (live)**. The desktop opens with the Senin Installer welcome window. Close it with **×** or **Esc** to explore the desktop. Double-click **Install Senin OS** on the desktop to return, or select it in Start. **Continue** starts Debian Installer in the background. Language selection, account setup, disk confirmation and progress stay in the Senin window. The separate graphical and text boot options remain available if the live desktop cannot start.
4. Choose the language, keyboard, network, user account, and storage layout in the installer. The hostname field suggests `senin` and is editable. Read the selected disk and partition changes before you confirm them. Debian Installer provides guided and manual partitioning, LVM, encrypted LVM, expert mode, rescue mode, and speech synthesis. The available choices depend on your hardware and boot mode. [Debian Installer guide](https://www.debian.org/releases/trixie/amd64/ch06s03.en.html)
5. Remove the installation media when prompted. On the first boot, sign in with the account created by the installer.

The ISO uses Debian's signed boot components for UEFI Secure Boot and supports legacy BIOS. The live desktop uses a temporary session and includes the Senin apps and Firefox ESR. In the installed system, Debian's APT repositories supply base system and security updates.

The [QEMU test commands](BUILD.md#5-test-the-installer) show how to install on an empty virtual disk and reboot into the installed system.

The live-session install icon currently launches Debian Installer. The Senin
installer remains in the image for later re-enabling after the Debian install
path has been validated.

## Black screen after installation

The live session starts the desktop directly. The installed system starts a
login screen through greetd and a separate Xorg service. Test both paths.

If the display goes dark after the splash, try **Ctrl+Alt+F3** and sign in
with the installed account. Collect the current boot's logs before rebooting.

```bash
systemctl --failed
sudo journalctl -b -u greetd -u senin-display --no-pager
sudo journalctl -b -t senin-session --no-pager
sudo journalctl -b -k --no-pager | grep -Ei 'drm|firmware|nouveau|nvidia|amdgpu|i915'
```

If the console is unavailable, tap **Esc** as GRUB starts on the installed
disk. Try **Senin OS (boot logs)** to see startup messages, **Senin OS
(safe graphics)** to use software rendering in the compositor, or **Senin OS
(text console)** to skip graphical login. Safe graphics still needs Xorg.
After a reboot, use `-b -1` instead of `-b` if the journal retained the
previous boot. See [startup recovery](../../docs/UPDATES.md#boot-and-startup-recovery).

### Repair an installation that retains the splash

On the December 19 ISO, Plymouth could leave tty1 active with Xorg waiting
for tty7. To check for this version, boot **Senin OS (text console)** from
the installed disk and sign in as an administrator. Run this in the
affected Senin installation, not on the host or in the live session.

```bash
grep 'plymouth quit' /etc/systemd/system/senin-display.service
```

If the line ends in `plymouth quit --retain-splash`, remove that option
and reboot. The edit saves the original unit with a `.bak` suffix.
Save any open work first. These commands assume the account has sudo access.

```bash
sudo sed -i.bak 's/ --retain-splash//' /etc/systemd/system/senin-display.service
sudo reboot
```

If the option is already absent, use the logs above to investigate other
causes. The fix in the source tree only reaches new media after rebuilding.

## Ethernet troubleshooting

The live installer can install from the ISO without a network connection. If
DHCP fails, continue past the network warning, decline the network mirror, and
keep the installation source on the ISO. After the first boot, NetworkManager
can configure the Ethernet connection in the installed desktop.

If the live desktop also has no link, check the cable and router first. The
next ISO build includes Debian's common Ethernet firmware packages so that
Realtek, Broadcom and miscellaneous controllers are available during boot.

## Build the ISO

Follow the [local build tutorial](BUILD.md) to prepare a Debian builder, compile the Senin apps, assemble the ISO, verify its checksum, and test the installer in QEMU.

## Customize and share

The live ISO carries the Rust installer and launcher under `/senin` on the medium. The live session copies them into its writable overlay. The compositor spawns the welcome window independently of the session. Only **Continue** requests the Debian Installer backend. The backend uses the Debian 13 live plugin in a private mount namespace. The [Rust frontend](../../crates/senin-installer/src/debconf.rs) exchanges questions, answers and progress with cdebconf over a private Unix socket. The backend needs no access to the display. Keep the live kernel and installer kernel versions aligned. Boot-menu installation still uses the separate installer environment.

- Edit [the package list](config/package-lists/senin.list.chroot) to change the desktop and tools included on the ISO and the installed system.
- For the separate graphical boot option, edit [the graphical theme](config/includes.installer/usr/share/themes/Clearlooks/gtk-2.0/gtkrc) to change colors, text, controls, and focus styling. [The welcome screen](installer/welcome.c) opens before the guided graphical flow. [The GTK layout module](installer/shell.c) lays out the Debian Installer dialogs and progress screens.
- Edit [the boot menu entries](config/bootloaders/grub-pc/install_start_gui.cfg) and the project wordmark in `.github` to change the boot menu and installer branding.
- Edit [the system identity script](../common/senin-system-identity) to change the OS name and console login banners shared by the live, installed, and preview systems.
- Add Debian Installer configuration under [`config/includes.installer`](config/includes.installer). Files there go into the installer initrds, and `preseed.cfg` sets installer defaults. Keep account and disk choices interactive on public media. [Debian preseeding reference](https://www.debian.org/releases/trixie/amd64/apb.en.html)
- Share `senin-amd64.iso` and its matching `SHA256SUMS` together. You can attach both files to a GitHub Release. [GitHub Releases documentation](https://docs.github.com/en/repositories/releasing-projects-on-github/about-releases)
