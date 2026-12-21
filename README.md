<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset=".github/logo.svg">
    <img src=".github/logo-dark.svg" alt="Senin OS" width="320">
  </picture>
</h1>

**Senin OS** is a Linux distribution based on Debian 13 for x86-64 computers. Its desktop environment is written in Rust and includes a display server, compositor, window manager, and desktop shell.

Senin’s native applications run alongside X11 applications. You can browse files, edit documents, play media, and work in a terminal using the built-in apps. App Center installs and updates applications from Debian’s APT repositories. Settings groups desktop, operating system, and driver updates under **Updates**.

![Senin OS desktop with Files, Terminal, and a web browser open](.github/preview.png)

## Try or install Senin OS

The live ISO lets you explore the desktop before installing. It supports UEFI Secure Boot and legacy BIOS.

1. [Build the ISO](distro/iso/BUILD.md) on Debian 13 amd64 and verify it against the generated checksum manifest.
2. [Boot the ISO](distro/iso/README.md) from a USB drive or attach it to a virtual machine as a DVD. Writing the image to a USB drive erases its contents.
3. Choose **Try Senin OS (live)** to start a temporary session, or **Install SeninOS** to launch the graphical installer. A text installer is also available.

For a virtual machine with Senin OS already installed, follow the [QEMU preview guide](distro/vm/README.md#linux-preview).

## Using the desktop

| Task | Guide |
| --- | --- |
| Find applications, customize the desktop, and use keyboard shortcuts | [Desktop guide](distro/vm/README.md) |
| Monitor CPU, memory, storage, and network activity | [Task Manager](docs/TASK_MANAGER.md) |
| Install a desktop update or restore the previous version | [Updates and rollback](docs/UPDATES.md) |
| Check which applications and graphics drivers have been tested | [Compatibility](docs/COMPATIBILITY.md) |

## Development

The [Rust workspace](crates/) contains the desktop, native applications, installer, and update tools. The [distribution build scripts](distro/) assemble the live ISO and virtual machine images.

Native applications communicate with the compositor over a Unix socket. Each application draws its own interface and submits frames to the compositor, which manages window placement, focus, and input. The compositor supports both GPU acceleration and software rendering.

- [Display architecture](docs/ARCHITECTURE.md) and [native application protocol](docs/DISPLAY_PROTOCOL.md)
- [Rendering and performance](docs/PERFORMANCE.md) and [session security](docs/SECURITY.md)
- [Design system](docs/DESIGN_SYSTEM.md) and [motion guidelines](docs/MOTION_SYSTEM.md)
- [Testing guide](docs/TESTING.md), [engineering status](docs/STATUS.md), and [roadmap](docs/ROADMAP.md)

## License

Senin OS is licensed under the [GNU Affero General Public License, version 3](LICENSE).
