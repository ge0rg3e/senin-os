# Debian VM preview

Open **Software** from Start to browse graphical applications in the configured APT repositories. Click the refresh icon or press **F5** to download package lists in the background. This requires network access and an active local session in the sudo group. Software caches Debian icons and downloads available screenshots when you open an application. The catalog uses local APT data, Debian application tags, installed desktop entries and a small set of featured programs.

Select **Install**, or open an installed application's details to select **Remove**. Review the operation in Senin Terminal and authorize it with sudo. Read the APT output, then press Enter to return to the refreshed catalog. **Updates** includes system packages. **Update listed** applies only to the filtered results and their dependencies. Senin desktop components are managed together by `senin-update`.

In the X11 session, press **Ctrl+Shift+Space** to search installed applications by name or desktop ID. Start refreshes the list on opening, including visible entries under `~/.local/share/applications`. Press **Enter** to launch the selected application. Right-click a result to pin it to the taskbar.

Use **Alt+Tab** and **Alt+Shift+Tab** to cycle through native and external windows. Release Alt to activate the selection or press Escape to cancel. Click an external task to focus, minimize or restore its window. Right-click to close it. Senin associates an X11 window with its launcher by matching its window class against `StartupWMClass` or the desktop ID. A window without a match has a separate task button. Openbox manages external window placement.

The taskbar shows up to six active **StatusNotifierItem** indicators next to the network icon when space permits. Indicators appear only in the taskbar. Click an indicator to activate the application or right-click to open its menu. Menu-only indicators also open on a normal click.

Senin displays exported DBusMenu actions in the taskbar's native menu. Click a submenu or press **Right** to open it. Choose **Back** or press **Left** to return. Use **Up** and **Down** to select an enabled action, **Enter** to run it and **Escape** to dismiss the menu. The menu updates when the app changes its actions and closes when the indicator disappears.

Turn on **Screen Reader** in General or press **Super+Alt+S**. Press **Super+Alt+R** to repeat the focused item. Senin uses local eSpeak NG speech for native window titles, Start, the switcher, Quick Settings, notification headings, Settings controls, Files selections and previews, and the current Editor line. Terminal content, passwords, external X11 apps and the login screen are outside this first version. Speech stops when the desktop loses keyboard focus.

Open **Users** to see local login accounts. Choose **Change** to change your password, **Add User** to create a standard account or **Reset** to reset another user's password. Confirm the action, follow the prompts in Senin Terminal and refresh the list. Adding users and resetting other passwords require sudo authorization. New VM builds include `senin` in the `sudo` group. Install local packages from their directory with `sudo apt install ./package.deb`. Use only trusted packages and change the default preview password with `passwd` before using the VM for personal work.

In **Region & Time**, choose the taskbar date format and switch between 12-hour and 24-hour time. Senin saves each user's choices. The system time zone and application languages stay unchanged.

In **Default Apps**, select **Choose** next to Web Browser, Email or PDF Documents to see alternatives. Select **Use**, then **Confirm** to change the per-user GIO association. In X11 sessions, Files uses the default application for PDF, HTML and files that exceed the text preview limit or contain binary data. Files keeps its built-in text preview and media viewer.

Use **Printers** to choose a default from the configured CUPS queues. Right-click a PDF, TXT, JPEG or PNG in Files and select **Print to Default Printer** to submit one copy immediately.

Under **Bluetooth**, turn on the adapter and choose Scan. Confirm the device address before pairing. The native panel handles devices that pair without an interactive PIN. Select Connect or Disconnect to manage a known device.

Open **Removable Drives** in Settings and press Refresh after plugging in a USB drive. Confirm Mount or Unmount for individual volumes. Mounted volumes under `/media`, `/run/media` and `/mnt` appear automatically in the **Volumes** section of Files. Click a volume to browse it. Unmounting the current volume returns Files to Home. Eject becomes available when the entire drive is unmounted. Wait for confirmation before unplugging. Actions use UDisks and require a desktop session.

In **Keyboard Shortcuts**, use the arrows to choose Super, Super+Shift or Super+Alt for the panel shortcuts and magnifier. The shortcuts below show the defaults.

Use **Larger Text** under General in Settings for larger labels in Settings and shell panels. Application content keeps its own text size.

Press **Super+Alt+Z** to toggle a 2x magnifier. The lens follows the pointer and stays in the opposite corner of the native desktop.

Press **Super+K** to show the on-screen US keyboard. Click a key to type into the focused native app. Shift applies to the next key. Click Hide to dismiss it.

In **Settings → Wallpaper**, pick one of the four supplied backgrounds or use **Choose a picture** to browse in Files. Open an RGB JPEG or PNG up to 32 MiB. PNG images can have up to 9 megapixels and 8192 pixels on either side. Senin keeps a private copy, so deleting the original does not change the desktop. **Set as Wallpaper** in Files and **Reset Wallpaper** on the desktop are also available.

Brave and other applications that use the XDG FileChooser portal open Senin Files. Click each file to toggle it in a multiple selection, then click **Open**. Use **Ctrl+L** to enter a path. **Save as** accepts an editable filename and asks before replacing an existing file. Applications with a built-in chooser can still show their own dialog.

Choose a blue, purple, pink, orange or green accent in Appearance. Settings, Quick Settings, Notification Center and the window and desktop indicators share your selection.

Open Notification Center with **Super+N** or click an application banner. Scroll or use the arrow keys to review the last 50 messages in this session. Press **D** to toggle Do Not Disturb, Delete to clear history and Escape to close. Do Not Disturb suppresses application banners while keeping history.

Press **Super+Shift+5** to start or stop recording the native desktop without sound. The red indicator at the top left is included in the video. Switching X11 focus, changing desktop size or leaving the active seat stops recording. Wait for the confirmation before logging out. Videos are saved as Matroska files in `~/Videos`.

Press **Super+Shift+3** to save the native desktop or **Super+Shift+4** for the focused window area. PNGs go to `~/Pictures/Screenshots` in logical pixels. External X11 windows and the hardware cursor are outside this capture.

Hold **Alt** and press **Tab** to preview native windows on the current desktop. Use the arrow keys or Shift+Tab to change the selection. Release Alt to switch, or press Escape to cancel.

Use **Super+Ctrl+Left/Right** to move between four native desktops. Hold Shift too to bring the focused window. Each desktop has its own native window stack, minimized windows and taskbar tasks. External X11 windows remain under Openbox.

The preview boots a Debian 13 amd64 kernel and root filesystem. Plymouth displays the Senin logo. The graphical login lets you choose a local account and sign in. New VM images use the account `senin` with the default password `admin`. This public password is for local testing only. Existing images keep their current passwords. Xorg supplies output and input. Files, Terminal, Editor and Media are native display clients.

## Windows

From the LinuxDistro directory, run the launcher below.

```powershell
powershell -NoProfile -File .\senin\preview.ps1
```

The launcher starts QEMU in a 1600 × 900 window. By default it assigns up to four virtual CPUs and 3 GiB of RAM. Use `-Cpus 2` to limit the preview on smaller machines. Press **Ctrl+Alt+F** to toggle full screen. The VirtIO tablet maps the guest pointer to the display area.

The windowed Windows launcher uses the `senin-boot-v1` marker to keep the logo visible during firmware startup and graphics mode changes. The progress bar is an estimate. A dedicated virtio port signals when the greeter has presented its first frame. Press **Escape** to reveal QEMU early. The launcher also reveals it after 90 seconds if no signal arrives.

For Linux startup messages, set `show_logs=true` in [boot.conf](boot.conf) before starting the preview. Set it back to `false` for the graphical boot. To see logs for a single run, use `.\preview.ps1 -BootLogs`. On an installed system with the updated GRUB configuration, press **Esc** during the two-second countdown and select **Senin OS (boot logs)**.

To select a standalone working disk on a faster drive, put its absolute directory path in the local file `dist/preview-directory.txt` (UTF-8). This directory must contain `senin-user.qcow2`, `vmlinuz`, `initrd.img` and the matching boot marker for graphical startup. Stop the VM before copying. Use `qemu-img convert -O qcow2` for a disk that depends on a backing file. An explicit `-ImageDirectory` overrides the selection for one run. Each copy keeps its own changes.

The preview prepares the file chooser portal and reads installed Brave and Discord binaries at idle I/O priority after sign-in. These reads use reclaimable Linux filesystem cache. To opt out, create `~/.config/senin/no-preload` before signing in. The helper also skips sessions with less than 1.5 GiB available.

Without a local selection the launcher prefers `dist/senin-vm-portal` when its base disk exists and falls back to older images. The launcher expects `vmlinuz`, `initrd.img` and `senin.qcow2` and creates a `senin-user.qcow2` overlay in the same directory. Keep each base disk at the same path while using its overlay.

The Windows preview defaults to windowed SDL OpenGL with VirGL and tries WHPX for CPU virtualization. Run `cat "${SENIN_DISPLAY%.sock}.renderer"` in Senin Terminal to see the active renderer. Use `-Gpu:$false` for standard VGA if VirGL is unavailable or the screen stays stale after suspend. Use `-Software` to force CPU emulation independently.

The 48-pixel taskbar spans the screen. The Senin button and application icons form a centered group. The launcher opens above the center of the taskbar. Tray icons, network, volume and the clock sit on the right. The clock shows `h:mm AM/PM` above `M/D/YYYY`. An underline marks each running app. Desktop images and videos get background previews with a play badge on video thumbnails. The taskbar stays visible when moving or maximizing a window. Fullscreen applications can use the entire display. Click an icon to open or restore its app, or click the focused native app's icon to minimize it. Click the **Senin logo** or press **Ctrl+Shift+Space** to search apps and settings. The Start footer offers logout and available system power actions. Use **Tab** to focus the footer and **Left** or **Right** to select an action. Activate twice to confirm.

For window snapping and animations, pass `-ImageDirectory .\senin\dist\senin-vm-motion` from the LinuxDistro directory. Keep the senin-vm-unlock disk alongside it. Drag a native title bar to either side for half the desktop, to a corner for a quarter or to the top center to maximize. Release to place the window or press Escape to cancel. Drag the title bar away to return to a floating window.

| Shortcut | Native window action |
| --- | --- |
| Super + Left or Right | Tile on that side |
| Super + Ctrl + Up or Down | Move a tiled window to the top or bottom quarter of its side when space permits |
| Super + Up | Maximize |
| Super + Down | Restore a tiled or maximized window, or minimize a floating window |

For keyboard and mouse controls, pass `-ImageDirectory .\senin\dist\senin-vm-input` from the LinuxDistro directory. Keep the senin-vm-unlock base disk alongside this preview. In Settings, select Keyboard & Mouse. Pointer speed affects relative mice. The QEMU tablet uses absolute positioning. Tap-to-click appears only for compatible touchpads.

For display controls, pass `-ImageDirectory .\senin\dist\senin-vm-scaling` from the LinuxDistro directory. In Settings, open Displays and choose a resolution, refresh rate or scale from its selection menu. Keep the senin-vm-unlock base disk alongside this preview. The compositor follows the active refresh rate automatically. Choose Keep to save the mode and scale across logins with the current compositor, or press Escape to revert. Unconfirmed changes expire after 15 seconds. The refresh rate menu appears only when the current resolution offers multiple rates.

For the shared login and lock screen preview, pass `-ImageDirectory .\senin\dist\senin-vm-unlock` from the LinuxDistro directory. In the preview, use **Super+A** or the speaker and network area to open Sound & network. Drag the volume slider, scroll over it or use the arrow keys. The mute button is separate. Use **Super+L** to lock the X11 session and enter the signed-in user's password to unlock. Choose the lock and suspend delays under **Settings → General**. At login and unlock, click the eye once to reveal the password and again to hide it. The field masks it after 15 seconds of inactivity. Hold **F2** for a temporary peek. Automatic locking defaults to ten minutes and automatic sleep defaults to Never. In the standard preview, press Shift to wake from suspend. VirtIO graphics can show a stale display after wake on WHPX.

Files and folders in `~/Desktop` appear on the desktop. Double-click an item or select it and press **Enter** to open it.

Right-click a built-in app or the bundled browser in the taskbar or Start menu to show its standard actions and any additional actions listed in its installed `.desktop` entry. **Pin to taskbar** keeps an app visible when closed. Drag application icons over one another to change their order. Pins and order persist across sessions. Window controls in the native apps sit on the right, with Close at the edge.

Right-click a blank area on the desktop or in Files to create a file or folder, refresh the listing, or open a terminal in that directory. Right-click an item to open, rename, copy, cut, or move it to Trash. Use **Ctrl+X**, **Ctrl+C** and **Ctrl+V** to transfer items between the desktop and Files, or drag an item onto a destination folder in the same view. To recover an item, open **Trash** in the Files sidebar, right-click the item and choose **Restore**.

Drag from an empty part of the desktop to select items with a rectangle. Release the mouse button to keep the selection. You can copy, cut, move, or send the selected items to Trash together. Drag from any selected item to drop the group onto an unselected folder.

New desktop items start with **New File** or **New Folder** and focus their name under the icon. **F2** edits an existing name in the same centered field. Press **Enter** to save or **Escape** to keep the current name. The icon follows the pointer during a drag and snaps to an invisible alignment grid that spans the desktop work area. Drop an icon onto a folder or into an open Files window to move it on disk. File operations report errors when they need attention.

Open **Brave Origin** from the taskbar or launcher. Senin reads the browser's icon from its installed desktop entry. The preview installs the release package from Brave's signed APT repository and registers it for HTTP, HTTPS and HTML. Senin rounds floating X11 windows like Brave's and removes the mask when they maximize or go fullscreen. Use **Super+Tab** to switch between Brave and the Senin desktop. The browser may offer **Proceed with Origin for free** on its first launch.

Click **Terminal** to open a Linux shell in the desktop. Drag across terminal text and press **Ctrl+Shift+C** to copy it. Use **Ctrl+Shift+V** to paste, the mouse wheel to browse output, **Ctrl+C** to interrupt a command, and `exit` to close the terminal. **Editor** uses **Ctrl+X**, **Ctrl+C** and **Ctrl+V**. Both share the text clipboard with X11 apps such as Brave Origin.

Search for **Media** to view photos or play clips from a guest path. Clips also open from Files. The VM provides a virtual audio device for Media and the Windows launcher routes it through SDL. Open the **Editor** for text. Open **Settings** from the launcher to change the desktop theme, motion, taskbar preferences and display settings, or to view your local account.

For files on older preview disks, pass the matching image directory with `-ImageDirectory`. The Dawn image is in `dist/senin-vm-dawn` and uses the previous display stack.

## Rebuild in a disposable Debian 13 amd64 builder

Use a builder with debootstrap, e2fsprogs, util-linux, qemu-utils and curl. Build the Senin workspace, then pass the compositor path and a new output directory to the image script. Allow at least 8 GiB under `/var/tmp` and access to Debian and Brave package repositories.

You can set `SENIN_PREVIEW_PASSWORD` in the build environment to choose the `senin` account password for the image. A custom VM launcher should pass `quiet splash` to the kernel to show the boot logo.

```sh
cargo build --workspace --locked --release
sudo bash distro/vm/build.sh target/release/senin-compositor /var/tmp/senin-image
cd /var/tmp/senin-image
sha256sum -c SHA256SUMS
```

Copy the three image files, `senin-boot-v1` and `SHA256SUMS` to `dist/senin-vm-portal` on Windows. The VM uses direct kernel boot. For a bootable DVD or USB image with Debian Installer, see the [Senin installation ISO](../iso/README.md).
