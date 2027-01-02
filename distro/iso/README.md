# Install SeninOS

Senin's amd64 hybrid ISO can boot from a USB drive or a virtual DVD. It includes a live desktop, a graphical installer, and a text installer. It uses Debian 13 (trixie) and Debian Installer's live mode, which copies the Senin desktop from the ISO to the selected disk. [Debian Live Installer documentation](https://live-team.pages.debian.net/live-manual/html/live-manual/customizing-installer.en.html)

## Boot and install

The live desktop signs you in automatically as `senin`. You can explore the desktop and open the installer without a password. The account you create during installation is separate and uses the password you choose.

1. Use `senin-amd64.iso` and `SHA256SUMS` from the same [local build](BUILD.md). On Linux, run `sha256sum -c SHA256SUMS` next to the ISO.
2. Write the ISO to a USB drive in raw image mode, or attach it as a DVD to an amd64 VM with an empty virtual disk. Writing the USB image erases that USB drive.
3. Choose **Install SeninOS** and click **Continue** on the Senin welcome screen, or choose **Install SeninOS (text)** for text mode. To explore the desktop first, select **Try SeninOS (live)**. The live session opens without an installer window. You can start **Install SeninOS (Debian Installer)** from the application menu.
4. Choose the language, keyboard, network, user account, and storage layout in the installer. The location step shows all regions and countries. The timezone step offers the complete Senin timezone list with the detected zone selected. The hostname field suggests `senin` and is editable. The first account is the administrator and can use `sudo`, so the installer does not ask for a separate root password. Read the selected disk and partition changes before you confirm them. Debian Installer provides guided and manual partitioning, LVM, encrypted LVM, expert mode, rescue mode, and speech synthesis. The available choices depend on your hardware and boot mode. [Debian Installer guide](https://www.debian.org/releases/trixie/amd64/ch06s03.en.html)
5. Remove the installation media when prompted. On the first boot, sign in with the account created by the installer.

The ISO uses Debian's signed boot components for UEFI Secure Boot and supports legacy BIOS. The live desktop uses a temporary session and includes the Senin apps and Firefox ESR. In the installed system, Debian's APT repositories supply base system and security updates.

The [QEMU test commands](BUILD.md#5-test-the-installer) show how to install on an empty virtual disk and reboot into the installed system.

The ISO and VM share the [Steam launcher and ETS2 menu cursor workaround](../../docs/WAYLAND_LOGIN.md#euro-truck-simulator-2-menu-cursor). Install Steam separately to use the launcher.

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
disk. Try **SeninOS (boot logs)** to see startup messages, **SeninOS
(safe graphics)** to use software rendering in the compositor, or **SeninOS
(text console)** to skip graphical login. Safe graphics still needs Xorg.
After a reboot, use `-b -1` instead of `-b` if the journal retained the
previous boot. See [startup recovery](../../docs/UPDATES.md#boot-and-startup-recovery).

### Repair an installation that retains the splash

On the December 19 ISO, Plymouth could leave tty1 active with Xorg waiting
for tty7. To check for this version, boot **SeninOS (text console)** from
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

## Graphics drivers

Open **Settings → Updates** on an installed system to scan PCI graphics
adapters. Under **Drivers**, choose **Install driver**, review the packages in Terminal and
authorize the installation there. **Rescan** reads local hardware and package
state again. Select **Check for updates** under **System updates** or press **F5** to refresh package lists.

New images include PCI names and the [Debian NVIDIA compatibility database](https://packages.debian.org/trixie/nvidia-detect).
The installer enables the Debian mirror components for optional drivers.
Older installations may need to enable `contrib`, `non-free` and
`non-free-firmware`, refresh the package lists and choose **Set up detection**.
No GPU driver is changed during detection or in a live session.

For Intel and AMD, Settings checks the kernel driver and offers missing
Mesa and firmware packages. For NVIDIA, every NVIDIA GPU must match the
standard Debian driver. Secure Boot systems require manual key enrollment
and unsupported GPUs keep their existing drivers. Review the module check
in Terminal before restarting.

## NVIDIA on an installed system

The ISO includes `linux-headers-amd64` and `build-essential`. The latter
provides GCC and Make. Keep the headers metapackage installed across
kernel updates. The proprietary driver is optional.

For a GeForce GTX 1050 Ti (Pascal) on Debian 13, enable `contrib` and
`non-free` alongside `main` and `non-free-firmware` in the Debian sources.
Use Debian's proprietary module. NVIDIA's open modules require Turing or
newer. Install headers before the driver, especially on older images.

```bash
sudo apt-get update &&
sudo apt-get install build-essential linux-headers-amd64 "linux-headers-$(uname -r)" &&
sudo apt-get install nvidia-driver nvidia-kernel-dkms nvidia-smi nvidia-vulkan-icd
```

Senin enables NVIDIA's composition pipeline to reduce tearing during window
movement and video playback. The Xorg setting follows the selected display
mode. To test without it, rename
`/etc/X11/xorg.conf.d/90-senin-nvidia.conf` to `90-senin-nvidia.conf.disabled`
and reboot. Restore the original filename and reboot to enable it again.

The full NVIDIA driver installation includes Vulkan support. With `vulkan-tools`
installed, run `vulkaninfo --summary` and check for the NVIDIA GPU.

On new images, APT warns if Debian's `nvidia-kernel-dkms` package is
installed but the build for the default kernel fails verification. Run
`sudo senin-check-nvidia` to repeat the check before rebooting. It checks
the kernel selected by `/vmlinuz`, the DKMS status and the installed module
versions. A custom GRUB selection may use another kernel. Secure Boot
also requires a trusted signing key.

If the check fails, keep the current session open. Inspect `sudo dkms status`
and the build logs under `/var/lib/dkms`, repair the missing headers or
build errors and repeat the check. After a successful reboot, run
`nvidia-smi` to verify the driver is active. If the ordinary text console
also goes dark, use **SeninOS (GPU recovery console)** in GRUB and check
the previous boot's logs.

## Ethernet troubleshooting

The live installer can install from the ISO without a network connection. If
DHCP fails, continue past the network warning, decline the network mirror, and
keep the installation source on the ISO. After the first boot, NetworkManager
can configure the Ethernet connection in the installed desktop.

The taskbar shows a monitor with a plug for connected Ethernet, a globe with
an exclamation mark for a local link without Internet access, and a crossed-out
globe when disconnected. NetworkManager periodically checks
`http://network-test.debian.org/nm` using Debian's connectivity configuration.
If connectivity checks are disabled, the reported state may only reflect a
configured route.

If the live desktop also has no link, check the cable and router first. The
next ISO build includes Debian's common Ethernet firmware packages so that
Realtek, Broadcom and miscellaneous controllers are available during boot.

## Build the ISO

Follow the [local build tutorial](BUILD.md) to prepare a Debian builder, compile the Senin apps, assemble the ISO, verify its checksum, and test the installer in QEMU.

## Customize and share

The graphical GRUB entry uses the [Senin welcome screen and GTK theme](installer/stage.sh) with Debian Installer. The live desktop starts Debian Installer through a [separate launcher](installer/live/prepare-debian). Keep the live kernel and installer kernel versions aligned.

- Edit [the package list](config/package-lists/senin.list.chroot) to change the desktop and tools included on the ISO and the installed system.
- Edit [the boot menu entries](config/bootloaders/grub-pc/install_start_gui.cfg) and the project wordmark in `.github` to change the boot menu and installer branding.
- Edit [the system identity script](../common/senin-system-identity) to change the OS name and console login banners shared by the live, installed, and preview systems.
- Add Debian Installer configuration under [`config/includes.installer`](config/includes.installer). Files there go into the installer initrds, and `preseed.cfg` sets installer defaults. Keep account and disk choices interactive on public media. [Debian preseeding reference](https://www.debian.org/releases/trixie/amd64/apb.en.html)
- Share `senin-amd64.iso` and its matching `SHA256SUMS` together. You can attach both files to a GitHub Release. [GitHub Releases documentation](https://docs.github.com/en/repositories/releasing-projects-on-github/about-releases)
