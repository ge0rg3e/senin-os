<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset=".github/logo.svg">
    <img src=".github/logo-dark.svg" alt="SeninOS" width="320">
  </picture>
</h1>

<p align="center">
  <img src="https://img.shields.io/badge/Debian-13-A81D33?logo=debian&logoColor=white" alt="Debian 13">
  <img src="https://img.shields.io/badge/Rust-CE422B?logo=rust&logoColor=white" alt="Rust">
  <img src="https://img.shields.io/badge/Architecture-x86--64-555555" alt="x86-64">
  <a href="LICENSE">
    <img src="https://img.shields.io/badge/License-AGPL--3.0-007EC6" alt="License">
  </a>
</p>

**SeninOS** is a Debian 13-based Linux distribution for x86-64 systems, featuring a native desktop environment written in Rust.

It includes a custom compositor, window manager, desktop shell, native applications, and APT-based package management.

![SeninOS desktop](.github/seninos-desktop.png)

## Getting Started

> [!WARNING]
> Prebuilt ISO images are not yet available. Official downloads are coming soon. In the meantime, you can build the ISO from source.

SeninOS supports live sessions and installation on UEFI, Secure Boot, and legacy BIOS systems.

- [Build the ISO](distro/iso/BUILD.md)
- [Try or install SeninOS](distro/iso/README.md)
- [Run in a virtual machine](distro/vm/README.md#linux-preview)

## Documentation

| Guide | Description |
| --- | --- |
| [Desktop](distro/vm/README.md) | Desktop features and customization |
| [Senin SDK](docs/SDK.md) · [AI guide](docs/SDK_AI.md) | Build, test and install native Rust applications |
| [Task Manager](docs/TASK_MANAGER.md) | System resource monitoring |
| [Updates](docs/UPDATES.md) | System updates and rollback |
| [Compatibility](docs/COMPATIBILITY.md) | Application and driver support |

## Development

The [Rust workspace](crates/) contains the desktop environment, native applications, and system utilities. Distribution images are built using the [build scripts](distro/).

- **Architecture:** [Display architecture](docs/ARCHITECTURE.md) · [Display protocol](docs/DISPLAY_PROTOCOL.md)
- **Engineering:** [Performance](docs/PERFORMANCE.md) · [Security](docs/SECURITY.md) · [Testing](docs/TESTING.md)
- **Design:** [Design system](docs/DESIGN_SYSTEM.md) · [Motion guidelines](docs/MOTION_SYSTEM.md)
- **Progress:** [Roadmap](docs/ROADMAP.md)

## Artwork credits

SeninOS uses [Conflux Icon Theme](https://github.com/MoshiurRahmanAdib/Conflux-Icon-Theme) by Moshiur Rahman Adib and contributors for file types, folders and locations. See the [artwork sources and GPLv3 license](icons/conflux/README.md).

## License

Licensed under the [GNU Affero General Public License v3.0](LICENSE).
