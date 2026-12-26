# Application compatibility

| Application | Display path | Coverage |
| --- | --- | --- |
| Senin Files 0.1.0 | Senin native protocol on Xvfb 21.1.16 with Openbox 3.6.1 in Debian 13 amd64 | Launched from the Senin application menu, created a folder by keyboard, minimized through its title bar, and restored through the taskbar |
| Senin Files 0.1.0 | Senin native protocol on Xorg 21.1.16 in the Debian 13 amd64 QEMU preview | Launched from the taskbar at 1280 × 800 and created the `vmcheck` folder by keyboard |
| Senin Terminal 0.1.0 | Senin native protocol on Xvfb 21.1.16 with Openbox 3.6.1 in Debian 13 amd64 | PTY command, truecolor foreground program output, Ctrl+C, PTY resize, drag over the taskbar, and shell exit |
| Senin Terminal 0.1.0 | Senin native protocol on Xorg 21.1.16 in the Debian 13 amd64 QEMU preview | Opened from the taskbar, reported `26 86` from `stty size`, and moved while the pointer was held |
| Senin Editor 0.1.0 | Senin native protocol on Xvfb 21.1.16 with Openbox 3.6.1 in Debian 13 amd64 | Created and saved text, protected an external edit, saved a copy, and opened and saved a file from Files |
| Senin Media 0.1.0 | Senin native protocol on Xvfb 21.1.16 with Openbox 3.6.1 in Debian 13 amd64, FFmpeg 7.1.6 | Displayed a PNG, opened H.264 MP4 from Files, played and paused, and sought with the keyboard and pointer |
| Senin Media 0.1.0 | Senin native protocol on Xorg 21.1.16 in QEMU 10.2.0 with TCG, FFmpeg 7.1.5, Intel HDA | Displayed a JPEG, played and paused an MPEG-4/AAC MP4, sought with the pointer and produced nonzero 48 kHz PCM in the QEMU WAV capture |
| Existing X11 or Wayland GUI clients | Compatibility bridge pending | These clients use a different display protocol and cannot connect directly to Senin |

The [engineering status](STATUS.md) records exact test outcomes and earlier desktop results. Those earlier results apply to the historical previews.

In X11 compatibility sessions, Senin uses XComposite to retain the desktop pixels under external windows. When an X11 window moves, the server can restore the revealed pixels before the next Senin frame. This applies to both the CPU and EGL desktop renderers when the X server offers XComposite.

## Remembering application sign-ins

Installed Senin sessions include GNOME Keyring, its PAM module and
`libsecret`. Password login through greetd unlocks the user's login keyring.
The desktop starts the Secret Service before opening applications. Senin
remains the first entry in `XDG_CURRENT_DESKTOP`, with GNOME as a fallback
for [Electron secure storage](https://www.electronjs.org/docs/latest/api/safe-storage).

An older installation needs the updated session launcher and the Debian
packages `gnome-keyring`, `libpam-gnome-keyring` and `libsecret-1-0`.
A desktop binary update alone cannot install these components. After
upgrading, sign out of Senin and sign back in with your password. An app
that could not save its previous sign-in may ask you to sign in once more.
A live session does not preserve the keyring across reboots.

## Symbols and international text

Senin includes Noto CJK for characters such as the Japanese separator `・`
(U+30FB), Noto Symbols for additional Unicode symbols and Powerline Symbols
for terminal prompts. On an existing installation, run

```sh
sudo apt install fonts-noto-cjk fonts-noto-core fonts-powerline
fc-match 'sans-serif:charset=30fb'
```

Reopen applications that cached the old font list. The desktop updater
installs binaries separately from Debian font packages.

## Color emoji

The live ISO, installed system and VM include Debian’s `fonts-noto-color-emoji`
package. Fontconfig provides the `emoji` family for applications that use the
system font stack. Applications that bundle their own fonts can choose a
different appearance. Check the system selection with
`fc-match -f '%{family} %{color}\n' emoji`.

Senin apps, the desktop shell, window titles and Terminal use the same
color glyphs. Senin shapes joined sequences, flags and skin tones as a
unit. Terminal preserves the cell positions supplied by the terminal
parser. A sequence split across lines can display as separate symbols.
Ordinary text, monochrome symbols and Braille retain their existing styles.

On an older installation, the desktop updater replaces binaries only.
Install `fonts-noto-color-emoji` through APT and start a fresh session
with the updated desktop. The desktop can still start without the font.

## Spotify on X11

SeninOS images include the system menu directories that third-party Debian packages use to register launchers. After installing `spotify-client`, open Start and search for **Spotify**. App Center also lists it under **Installed**. Spotify is installed separately.

SeninOS draws a black title bar with minimize, maximize, restore and close controls when Spotify requests a window manager frame. Drag the blank area to move the window or double-click it to toggle maximization. Dialogs and safe mode keep the normal window manager decorations. The compositor leaves windows with their own title bars alone.

## Graphics drivers

The Senin compositor uses the X11 EGL/OpenGL ES implementation installed for the active display. On AMD and Intel systems this generally comes from Mesa. NVIDIA systems can use a Mesa-supported driver or NVIDIA's EGL implementation. The supported hardware depends on the driver version and firmware installed on the Linux host. See the [Mesa driver list](https://docs.mesa3d.org/systems.html), [Debian graphics guide](https://wiki.debian.org/GraphicsCard), and [NVIDIA EGL components](https://download.nvidia.com/XFree86/Linux-x86_64/570.169/README/installedcomponents.html).

`SENIN_RENDERER=software` selects CPU rendering. The default chooses CPU rendering when EGL fails or reports a known software renderer. `SENIN_RENDERER=egl` lets tests exercise EGL with a software driver. The renderer is reported in the session status file documented in [validation](TESTING.md).
