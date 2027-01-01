# Build the SeninOS ISO

This guide builds `senin-amd64.iso` and its `SHA256SUMS` manifest from a Senin source checkout. The build has two stages. Cargo compiles the desktop and apps for Linux. The ISO script packages those binaries with Debian 13, the Senin live session, and Debian Installer. [Debian Live Build reference](https://manpages.debian.org/trixie/live-build/lb_build.1.en.html)

## 1. Prepare the builder

Use **Debian 13 (trixie) amd64** with internet access and an account that can run `sudo`. Allow at least 12 GiB of free disk space for the build. The temporary filesystem under `/var/tmp` needs most of that space. Allow additional room for the Cargo target directory and the finished ISO if they are on a separate filesystem.

Run the following checks in the builder. Expect `trixie` and `amd64` before the disk-space report.

```bash
. /etc/os-release
printf '%s\n' "$VERSION_CODENAME"
dpkg --print-architecture
df -h . /var/tmp
```

Install the build tools.

```bash
sudo apt-get update
sudo apt-get install -y apt-utils binutils build-essential ca-certificates cdebconf cpio \
    curl debootstrap dosfstools fonts-dejavu-core git grub-efi-amd64-bin grub-pc-bin libgtk2.0-dev \
    libseat-dev libinput-dev libgbm-dev libxkbcommon-dev libudev-dev \
    libpipewire-0.3-dev libxcb-cursor-dev libclang-dev git librsvg2-bin live-build mtools openssl pkg-config squashfs-tools tzdata xorriso
```

If Rustup is missing, install it as your regular user and load its environment. Cargo will use the toolchain pinned in `rust-toolchain.toml` when you run it in the checkout. [Rustup installation](https://rustup.rs/)

```bash
(
    set -e
    rustup_installer=$(mktemp)
    trap 'rm -f -- "$rustup_installer"' EXIT
    curl -fsSL https://sh.rustup.rs -o "$rustup_installer"
    sh "$rustup_installer" -y --profile minimal --default-toolchain none
) && . "$HOME/.cargo/env"
```

## 2. Build the Senin binaries

Use your existing Senin checkout in the Debian builder or clone a fresh copy.

```bash
git clone https://github.com/ge0rg3e/senin-os.git
cd senin-os
```

Run the following from the repository root as your regular user. The first command checks the working directory. Cargo writes the optimized Linux binaries to `target/release`.

```bash
test -f distro/iso/build.sh &&
    distro/common/build-desktop
distro/common/steam/build target/release
```

The ISO script checks the required executables in `target/release` before it starts. Run `distro/common/build-desktop` again after changing the Rust sources. It builds the Wayland and X11 backends, checks the Brave launch options and starts both packaged compositors headlessly.

## 3. Assemble the ISO

From the same directory, run the ISO script with the binary directory and a **new output directory**. The script creates the output directory and uses a separate temporary directory to assemble the image. Keep the build log to diagnose failures.

```bash
mkdir -p dist
(
    set -o pipefail
    sudo bash distro/iso/build.sh target/release dist/iso 2>&1 | tee dist/iso-build.log
)
```

The build downloads Debian packages and the installer, compresses the live filesystem, and assembles the bootable image. The first tested build took about 27 minutes in a Debian VM. Download speed and CPU performance affect the duration.

If `dist/iso` already exists, use a fresh name such as `dist/iso-next` in the build and verification commands. If `/var/tmp` is short on space, set `TMPDIR` through `sudo env`. In this example, `/mnt/build/senin-tmp` must already exist on a Linux filesystem with enough free space.

```bash
sudo env TMPDIR=/mnt/build/senin-tmp bash distro/iso/build.sh target/release dist/iso-next
```

## 4. Verify the files

A successful build produces these two files in the chosen output directory.

| File | Purpose |
| --- | --- |
| `senin-amd64.iso` | Hybrid ISO for an amd64 USB drive or virtual DVD |
| `SHA256SUMS` | Checksum manifest for the exact ISO built |

```bash
(cd dist/iso && sha256sum -c SHA256SUMS)
```

Expect `senin-amd64.iso: OK`. Copy the ISO and manifest together when moving or sharing them, then verify the copied ISO at its destination. Debian packages come from the mirrors at build time, so two builds of the same Senin commit can produce different checksums.

To inspect the boot entries without starting a VM, run the following. Expect a BIOS entry and a UEFI entry in the El Torito report.

```bash
xorriso -indev dist/iso/senin-amd64.iso -report_el_torito plain
```

The builder checks the filesystem before publishing the ISO. It verifies
the display recovery units, NVIDIA check, persistent journal settings,
GRUB recovery entries, Noto Color Emoji, the X11 keyboard library, the
login keyring, matching headers for each kernel and permissions for `/`
and `/tmp`. To repeat the check without mounting the ISO, run

```bash
bash tests/iso-payload.sh dist/iso/senin-amd64.iso
```

## 5. Test the installer

### UEFI install and first boot

From a graphical Linux session, use QEMU with OVMF (Debian packages
`qemu-system-x86 qemu-system-gui qemu-utils ovmf`). Verify the ISO as above.
Run as a regular user from the repository root. Choose a new directory for
each install. Set `OVMF_DIR` if the 4M firmware files live outside
`/usr/share/OVMF`.

#### PC installation from USB

Use the PC profile to exercise the signed boot chain, USB installer and
network setup. It requires `OVMF_CODE_4M.secboot.fd` and
`OVMF_VARS_4M.ms.fd`. The latter provides enrolled keys in a private copy
of the VM firmware settings. Use a disposable account and a unique password.

```bash
bash tests/install-uefi.sh install-pc dist/pc-install dist/iso/senin-amd64.iso
```

The VM has 6 GiB RAM, Q35, four CPUs, USB input, Intel HDA with silent
audio, an emulated Intel Ethernet adapter with outbound user-mode networking
and a new sparse 64 GiB NVMe disk. The read-only USB stick contains the ISO.
No host disks or USB devices are passed through.

1. Choose the graphical **Install SeninOS** entry and configure the keyboard
   and network. Check that the hostname field suggests `senin` and accepts a
   different name. Create the account. The account should be the administrator,
   with no separate root-password prompt. Verify that the target is **68.7 GB QEMU NVMe**
   before confirming partitioning. The smaller USB drive also appears in
   this list. Use the network mirror to exercise APT signature verification
   during the installation. Record the mirror and partition choices.
2. Finish installation. QEMU exits on reboot. Start the installed OS with
   the command below. It reuses the saved PC profile, firmware and disk
   without the installer or the preview's reporting channel.

```bash
bash tests/install-uefi.sh boot dist/pc-install
```

3. Sign in, run `mokutil --sb-state`, `findmnt -no SOURCE /`,
   `stat -c '%n %U %G %a' / /tmp` and `ip -br addr`. Verify that Secure Boot is
   enabled, the installed root is on NVMe, root owns the directory with
   mode 755, `/tmp` has mode 1777 and Ethernet has an address. Save a file and restart the VM
   with the same boot command to verify persistence.

#### Offline installation from DVD

```bash
bash tests/install-uefi.sh install dist/uefi-test dist/iso/senin-amd64.iso
```

The test uses Q35, four virtual CPUs, 4 GiB RAM, standard VGA, private UEFI
variables and a sparse 40 GiB QCOW2 disk. It runs offline with KVM when
available and software emulation otherwise. It leaves Secure Boot off.

1. Choose the graphical **Install SeninOS** entry. Select **no ethernet card**
   and continue past the network warning. Accept the suggested hostname
   `senin` and create a test account.
2. Check that the only target is the **42.9 GB QEMU NVMe** device before
   accepting guided partitioning. Decline the network mirror. Finish the
   installation and allow the guest to reboot. QEMU exits at that point.
3. Start the same VM without the ISO. Wait for the login screen without
   sending input. Sign in, open Terminal and check that `whoami` prints the
   account you created, `hostname` prints `senin`, and `findmnt -no SOURCE /`
   shows the installed root.
   Shut down from the guest. Repeat with VirtIO graphics.

```bash
bash tests/install-uefi.sh boot dist/uefi-test
# After shutdown
bash tests/install-uefi.sh boot dist/uefi-test virtio
```

After a clean shutdown, repeat the greeter check without a window. These
commands discard guest writes to the disk and UEFI variables on exit.

```bash
bash tests/install-uefi.sh check dist/uefi-test
bash tests/install-uefi.sh check dist/uefi-test virtio
```

The offline boot and both profiles' automated checks save a `.frames` file.
The display service sends `display`
before launching Xorg. The greeter sends `ready` after presenting its first
frame. The automated check fails if QEMU exits early or no `ready` arrives
within five minutes. Confirm the visible image and sign-in interactively.

Record the ISO hash, graphics adapter, last visible screen and login result.
Each run saves serial output in the VM directory. A quiet boot may only log
firmware messages. See [black screen diagnostics](README.md#black-screen-after-installation)
for guest logs. The offline profile leaves physical GPU drivers and Secure Boot untested.

### Legacy BIOS

Run the following in a graphical Linux session with QEMU installed. On Debian, the packages are `qemu-system-x86` and `qemu-utils`. Use a new virtual disk file for each installation test.

```bash
qemu-img create -f qcow2 dist/senin-install.qcow2 24G &&
    qemu-system-x86_64 -m 4096 -smp 2 -vga virtio -boot once=d \
        -drive file=dist/senin-install.qcow2,if=virtio,format=qcow2 \
        -cdrom dist/iso/senin-amd64.iso
```

1. Select **Try SeninOS (live)**. Check that the live desktop opens automatically. In Terminal, check that `whoami` prints `senin`, `sudo -n passwd -S senin` reports a locked password (`L`), and `sudo -n true` succeeds. Start **Install SeninOS (Debian Installer)** from the application menu and verify that Debian's language selector appears.
2. Restart the VM from the ISO and select **Install SeninOS**. On the welcome screen, move the mouse from the wallpaper to **Continue** and check that the pointer stays visible. Click **Continue** and verify that the language selector has the Senin logo and dark theme. For an offline test, disconnect networking, create a test account, verify the empty virtual disk and proposed changes, then confirm the write. Decline the network mirror and check that installation completes.
3. Boot from the virtual disk without the ISO and sign in with that account. Run `cat /etc/os-release` and check for `PRETTY_NAME="SeninOS"`.

```bash
qemu-system-x86_64 -m 4096 -smp 2 -vga virtio \
    -drive file=dist/senin-install.qcow2,if=virtio,format=qcow2
```

These commands test legacy BIOS. Record UEFI, Secure Boot, and physical hardware results separately when you test those configurations. For installation from USB, see the [installation guide](README.md#boot-and-install).

## Troubleshooting

| Symptom | What to check |
| --- | --- |
| `Expected a Linux amd64 executable` | Confirm Cargo completed in the Debian builder and the first script argument points to its `target/release` directory. Run `readelf -h target/release/senin-compositor` and look for `X86-64`. |
| `The output directory already exists` | Pass a new output directory. Keep the original ISO and its matching manifest together. |
| `No space left on device` | Run `df -h dist /var/tmp`. If you set `TMPDIR`, check that path too. Use a larger filesystem for the temporary build or output. |
| Mirror, DNS, or package download error | Check network access inside the builder and run `sudo apt-get update` there. Retry the build after the connection or package mirror recovers. |
| Build fails during `lb build` | Read `dist/iso-build.log` and find the path printed as `Build directory:`. The ISO script keeps that directory after a failure. In the disposable VM, run `sudo lb build` from that directory to diagnose the failed stage. Use the ISO script for a fresh build and final artifact verification. |
| SHA-256 mismatch | Verify you are using the manifest from that exact build, then copy the files again or rebuild. |

When reporting a problem, include the source commit from `git rev-parse --short HEAD`, the builder architecture, the command that failed, and the first error with nearby log lines. Report ISO verification, live boot, and installation results individually so another person or agent can see which steps completed.
