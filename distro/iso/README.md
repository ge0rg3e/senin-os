# Install Senin OS

Senin's amd64 hybrid ISO can boot from a USB drive or a virtual DVD. It includes a live desktop, a graphical installer, and a text installer. It uses Debian 13 (trixie) and Debian Installer's live mode, which copies the Senin desktop from the ISO to the selected disk. [Debian Live Installer documentation](https://live-team.pages.debian.net/live-manual/html/live-manual/customizing-installer.en.html)

## Boot and install

1. Download `senin-amd64.iso` and `SHA256SUMS` from the same GitHub release or build. On Linux, run `sha256sum -c SHA256SUMS` next to the ISO. On Windows, run `Get-FileHash .\senin-amd64.iso -Algorithm SHA256` in PowerShell and compare the hash with the manifest.
2. Write the ISO to a USB drive in raw image mode, or attach it as a DVD to an amd64 VM with an empty virtual disk. Writing the USB image erases that USB drive.
3. Choose **Try Senin OS (live)** to preview the desktop, or **Install Senin OS (graphical)** to install. The text installer and the advanced menu are available on the same media.
4. Choose the language, keyboard, network, user account, and storage layout in the installer. The hostname field suggests `senin` and is editable. Read the selected disk and partition changes before you confirm them. Debian Installer provides guided and manual partitioning, LVM, encrypted LVM, expert mode, rescue mode, and speech synthesis. The available choices depend on your hardware and boot mode. [Debian Installer guide](https://www.debian.org/releases/trixie/amd64/ch06s03.en.html)
5. Remove the installation media when prompted. On the first boot, sign in with the account created by the installer.

The ISO uses Debian's signed boot components for UEFI Secure Boot and supports legacy BIOS. The live desktop uses a temporary session and includes the Senin apps and Firefox ESR. In the installed system, Debian's APT repositories supply base system and security updates.

The [QEMU test commands](BUILD.md#5-test-the-installer) show how to install on an empty virtual disk and reboot into the installed system.

## Build the ISO

Follow the [local build tutorial](BUILD.md) to prepare a Debian builder, compile the Senin apps, assemble the ISO, verify its checksum, and test the installer in QEMU.

## Customize and share

- Edit [the package list](config/package-lists/senin.list.chroot) to change the desktop and tools included on the ISO and the installed system.
- Edit [the graphical theme](config/includes.installer/usr/share/themes/Clearlooks/gtk-2.0/gtkrc) to change colors, text, controls, and focus styling. [The welcome screen](installer/welcome.c) opens before the guided graphical flow. [The GTK layout module](installer/shell.c) lays out the Debian Installer dialogs and progress screens.
- Edit [the boot menu entries](config/bootloaders/grub-pc/install_start_gui.cfg) and the project wordmark in `.github` to change the boot menu and installer branding.
- Edit [the system identity script](../common/senin-system-identity) to change the OS name and console login banners shared by the live, installed, and preview systems.
- Add Debian Installer configuration under [`config/includes.installer`](config/includes.installer). Files there go into the installer initrds, and `preseed.cfg` sets installer defaults. Keep account and disk choices interactive on public media. [Debian preseeding reference](https://www.debian.org/releases/trixie/amd64/apb.en.html)
- Share `senin-amd64.iso` and its matching `SHA256SUMS` together. You can attach both files to a GitHub Release. [GitHub Releases documentation](https://docs.github.com/en/repositories/releasing-projects-on-github/about-releases)
