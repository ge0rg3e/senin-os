# Debian VM preview

Open **App Center** from Start to browse graphical applications in the configured APT repositories. Click the refresh icon or press **F5** to download package lists in the background. This requires network access and an active local session in the sudo group. App Center caches Debian icons and downloads available screenshots when you open an application. The catalog uses local APT data, Debian application tags, installed desktop entries and a small set of featured programs.

Select **Install**, or open an installed application's details to select **Remove**. Review the operation in Senin Terminal and authorize it with sudo. Read the APT output, then press Enter to return to the refreshed catalog. **App Updates** lists available application updates. **Update listed** applies only to the filtered results and their dependencies. Open **Settings → Updates** for Senin Desktop, operating system packages and drivers.

In **Files**, **Ctrl+H** reveals hidden entries until you change folders or tabs. **Ctrl+A** in Home skips them even while visible. Files blocks moving, renaming or trashing critical paths such as `~/.config`, `~/.local`, Senin preferences, browser profiles and keyrings. A blocked item stops the entire selection. You can still copy these files for backup. These safeguards apply to Senin Files and desktop file operations. Other programs and terminal commands can still change these files.

To install a downloaded application, double-click its `.deb` file in **Files**. **Package Installer** checks dependencies and shows the package version, maintainer, installed size and any other packages that would change. Only install packages from sources you trust. Choose **Install**, **Update** or **Reinstall** and enter your login password if prompted. The installer keeps existing configuration files and blocks operations that require removing packages.

Tap **Super** (the Windows key) to open or close Start. You can also press **Ctrl+Shift+Space** to search installed applications by name or desktop ID. Start refreshes the list on opening, including visible entries under `~/.local/share/applications`. Press **Enter** to launch the selected application. Right-click a result to pin it to the taskbar.

Hold **Alt** and press **Tab** to see a preview of each window with its icon and title underneath. Press **Tab** or **Shift+Tab** to move the highlight forward or backward. Release **Alt** to activate the selection or press **Escape** to cancel. External windows without an available preview show their app icon. Click an external task to focus, minimize or restore its window. Right-click to close it. Senin associates an X11 window with its launcher by matching its window class against `StartupWMClass` or the desktop ID. A window without a match has a separate task button. Openbox manages external window placement.

The taskbar shows up to six active **StatusNotifierItem** indicators next to the network icon when space permits. Indicators appear only in the taskbar. Click an indicator to activate the application or right-click to open its menu. Menu-only indicators also open on a normal click.

Senin displays exported DBusMenu actions in the taskbar's native menu. Click a submenu or press **Right** to open it. Choose **Back** or press **Left** to return. Use **Up** and **Down** to select an enabled action, **Enter** to run it and **Escape** to dismiss the menu. The menu updates when the app changes its actions and closes when the indicator disappears.

Turn on **Screen Reader** in General or press **Super+Alt+S**. Press **Super+Alt+R** to repeat the focused item. Senin uses local eSpeak NG speech for native window titles, Start, the switcher, Quick Settings, notification headings, Settings controls, Files selections and previews, and the current Editor line. Terminal content, passwords, external X11 apps and the login screen are outside this first version. Speech stops when the desktop loses keyboard focus.

Open **Users** to see local login accounts. Choose **Change** to change your password, **Add User** to create a standard account or **Reset** to reset another user's password. Confirm the action, follow the prompts in Senin Terminal and refresh the list. Adding users and resetting other passwords require sudo authorization. New VM builds include `senin` in the `sudo` group. Change the default preview password with `passwd` before using the VM for personal work.

In **Region & Time**, choose the taskbar date format and switch between 12-hour and 24-hour time. Senin saves each user's choices. The system time zone and application languages stay unchanged.

In **Default Apps**, select **Choose** next to Web Browser, Email or PDF Documents to see alternatives. Select **Use**, then **Confirm** to change the per-user GIO association. Files opens UTF-8 text files up to 1 MiB in Senin Editor and supported images and videos in Senin Media. In X11 sessions, PDF and HTML documents, larger text files and other binary files open in their default applications.

Use **Printers** to choose a default from the configured CUPS queues. Right-click a PDF, TXT, JPEG or PNG in Files and select **Print to Default Printer** to submit one copy immediately.

Under **Bluetooth**, turn on the adapter and choose Scan. Confirm the device address before pairing. The native panel handles devices that pair without an interactive PIN. Select Connect or Disconnect to manage a known device.

Open **Removable Drives** in Settings and press Refresh after plugging in a USB drive. Confirm Mount or Unmount for individual volumes. Mounted volumes under `/media`, `/run/media` and `/mnt` appear automatically in the **Volumes** section of Files. Click a volume to browse it. Unmounting the current volume returns Files to Home. Eject becomes available when the entire drive is unmounted. Wait for confirmation before unplugging. Actions use UDisks and require a desktop session.

In **Keyboard Shortcuts**, use the arrows to choose Super, Super+Shift or Super+Alt for the panel shortcuts and magnifier. The shortcuts below show the defaults.

Use **Larger Text** under General in Settings for larger labels in Settings and shell panels. Application content keeps its own text size.

Press **Super+Alt+Z** to toggle a 2x magnifier. The lens follows the pointer and stays in the opposite corner of the native desktop.

Press **Super+K** to show the on-screen US keyboard. Click a key to type into the focused native app. Shift applies to the next key. Click Hide to dismiss it.

In **Settings → Appearance → Wallpapers**, pick a supplied background or use **Choose a picture** to browse in Files. Open an RGB JPEG or PNG up to 32 MiB. PNG images can have up to 9 megapixels and 8192 pixels on either side. Senin keeps a copy so deleting the original does not change the desktop. On Wayland, the selected image is also visible before sign-in. You can also use **Set as Wallpaper** in Files. To restore the original background, choose **Fuji** in Settings.

In **Files**, drag from empty space to select a group, **Ctrl+click** to toggle individual items, **Shift+click** to select a range, or press **Ctrl+A** to select all visible and off-screen entries in the current view. Right-click a selected item to cut, copy, or move the group to Trash. Drag a selected item to move the group to the desktop or another Files window.

Brave and other applications that use the XDG FileChooser portal open Senin Files. Click each file to toggle it in a multiple selection, then click **Open**. Use **Ctrl+L** to enter a path. **Save as** accepts an editable filename and asks before replacing an existing file. Applications with a built-in chooser can still show their own dialog.

Choose a blue, purple, pink, orange or green accent in Appearance. Settings, Quick Settings, Notification Center and the window indicator share your selection.

Press **Super+V** to open clipboard history at the pointer. Click a row or use the arrow keys and Enter to paste into the focused app. The selection stays available for **Ctrl+V**. Escape dismisses the popup. **Clear all** removes unpinned history entries and leaves the current **Ctrl+V** contents available. Use **Pin** to keep an item across sessions and **Unpin** to remove its saved copy. Pins are stored unencrypted in a user-only file under `$XDG_STATE_HOME/senin` (normally `~/.local/state/senin`). Avoid pinning secrets.

History keeps up to 30 unique entries within 64 MiB, including screenshots and images offered as PNG by X11 applications. Unpinned history is cleared when the desktop session ends. Native Files can paste a selected image as a file.

Open Notification Center with **Super+N** or click an application banner. Scroll or use the arrow keys to review the last 50 messages in this session. Press **D** to toggle Do Not Disturb, Delete to clear history and Escape to close. Do Not Disturb suppresses application banners while keeping history.

Press **Super+Shift+5** to start or stop recording the native desktop without sound. The red indicator at the top left is included in the video. Switching X11 focus, changing desktop size or leaving the active seat stops recording. Wait for the confirmation before logging out. Videos are saved as Matroska files in `~/Videos`.

Press **Print Screen** to capture the entire screen, including external X11 windows. Press **Super+Shift+S** and drag to capture a rectangle. Press **Escape** or right-click to cancel. Both shortcuts save a PNG in `~/Pictures/Screenshots`. Paste the image into an X11 app that accepts PNGs, or paste the saved file into a folder in Files.

If your host desktop receives the shortcut, click the QEMU window and press **Ctrl+Alt+G** to grab input. Press the same keys to release it.

Press **Super+Shift+3** to save the native desktop or **Super+Shift+4** for the focused window area. PNGs go to `~/Pictures/Screenshots` in logical pixels. External X11 windows and the hardware cursor are outside this capture.

Hold **Alt** and press **Tab** to preview native windows on the current desktop. Use the arrow keys or Shift+Tab to change the selection. Release Alt to switch, or press Escape to cancel.

Native and X11 applications share a single desktop.

The preview boots a Debian 13 amd64 kernel and root filesystem. Plymouth displays the Senin logo. The graphical login lets you choose a local account and sign in. New VM images use the account `senin` with the default password `admin`. This public password is for local testing only. Existing images keep their current passwords. Xorg supplies output and input. Files, Terminal, Editor and Media are native display clients.

## Linux preview

From the Linux checkout, start QEMU with the files from the build below. Stop the VM before replacing its disk.

```sh
cd dist/latest
qemu-system-x86_64 -machine accel=kvm:tcg -m 4096 -smp 2 -vga std \
  -kernel vmlinuz -initrd initrd.img -append 'root=LABEL=senin-root rw quiet splash' \
  -drive file=senin.qcow2,if=virtio,format=qcow2 -nic user,model=virtio-net-pci \
  -device usb-ehci -device usb-tablet
```

For desktop-only compositor changes, use the shared development workflow described in [AGENTS.md](../../AGENTS.md).

The VM and ISO share the [Steam launcher and ETS2 menu cursor workaround](../../docs/WAYLAND_LOGIN.md#euro-truck-simulator-2-menu-cursor). The shared desktop build tests the launcher and fullscreen rendering before image assembly.

## Rebuild in a disposable Debian 13 amd64 builder

Use a builder with debootstrap, e2fsprogs, util-linux, qemu-utils, build-essential, fonts-dejavu-core, pkg-config, libseat-dev, libinput-dev, libgbm-dev, libxkbcommon-dev, libudev-dev, libpipewire-0.3-dev, libxcb-cursor-dev, libclang-dev, git and curl. Build the Senin workspace, then pass the compositor path and a new output directory to the image script. Allow at least 10 GiB under `/var/tmp` and access to Debian and Brave package repositories.

You can set `SENIN_PREVIEW_PASSWORD` in the build environment to choose the `senin` account password for the image. A custom VM launcher should pass `quiet splash` to the kernel to show the boot logo.

```sh
distro/common/build-desktop
distro/common/steam/build target/release
sudo bash distro/vm/build.sh target/release/senin-compositor /var/tmp/senin-image
cd /var/tmp/senin-image
sha256sum -c SHA256SUMS
```

The shared desktop build tests both image layouts. On a Wayland render node using NVIDIA 550.163.01, Senin lets GBM choose the buffer layout for Brave. This keeps GPU compositing and WebGL enabled during downloads. Other clients and drivers keep their normal DMA-BUF feedback. Run `node tests/brave_download.mjs` with a GBM build and an accelerated render node to check a large JPEG export in an isolated profile.

Copy `vmlinuz`, `initrd.img`, `senin.qcow2`, `senin-boot-v1` and `SHA256SUMS` into `dist/latest` in the checkout. The VM uses direct kernel boot. For a bootable DVD or USB image with Debian Installer, see the [Senin installation ISO](../iso/README.md).
