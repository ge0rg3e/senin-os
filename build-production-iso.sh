#!/usr/bin/env bash
# Build a bootable Senin OS ISO for amd64 PCs.
set -euo pipefail
export LC_ALL=C
umask 022

repo=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
cd "$repo"

if [[ ${EUID} -eq 0 ]]; then
    echo "Run this script as a normal user. It uses sudo only for live-build." >&2
    exit 2
fi
if [[ $(uname -s) != Linux || $(dpkg --print-architecture 2>/dev/null || true) != amd64 ]]; then
    echo "This production ISO builder requires a Debian-based Linux amd64 host." >&2
    exit 2
fi

output=${1:-"$repo/dist/production-iso-$(date +%Y%m%d-%H%M%S)"}
if [[ -e "$output" || -L "$output" ]]; then
    echo "Output already exists: $output" >&2
    echo "Pass a new output directory as the first argument." >&2
    exit 2
fi

required=(cargo cc pkg-config lb readelf rsvg-convert xorriso unsquashfs sha256sum)
declare -A package_for=(
    [cargo]=cargo
    [cc]=build-essential
    [pkg-config]=pkg-config
    [lb]=live-build
    [readelf]=binutils
    [rsvg-convert]=librsvg2-bin
    [xorriso]=xorriso
    [unsquashfs]=squashfs-tools
    [sha256sum]=coreutils
)
missing=()
missing_packages=()
for command_name in "${required[@]}"; do
    if ! command -v "$command_name" >/dev/null 2>&1; then
        missing+=("$command_name")
        package=${package_for[$command_name]}
        [[ " ${missing_packages[*]} " == *" $package "* ]] || missing_packages+=("$package")
    fi
done
if ! pkg-config --exists gtk+-2.0 2>/dev/null; then
    missing+=(gtk+-2.0)
    missing_packages+=(libgtk2.0-dev)
fi
if [[ ! -r /usr/share/fonts/truetype/dejavu/DejaVuSans.ttf || ! -r /usr/share/doc/fonts-dejavu-core/copyright ]]; then
    missing+=(DejaVuSans)
    missing_packages+=(fonts-dejavu-core)
fi
if ((${#missing[@]})); then
    printf 'Missing build dependencies: %s\n' "${missing[*]}" >&2
    printf 'Install them with:\n  sudo apt-get update && sudo apt-get install -y %s\n' "${missing_packages[*]}" >&2
    exit 1
fi

if ! lb config --help 2>&1 | grep -q -- '--uefi-secure-boot'; then
    echo 'Your live-build version is too old for the Senin OS production ISO.' >&2
    printf 'Installed version: %s\n' "$(lb --version 2>/dev/null | head -n1)" >&2
    echo 'Build on Debian 13 (trixie) amd64, then install live-build with:' >&2
    echo '  sudo apt-get update && sudo apt-get install -y live-build' >&2
    exit 1
fi

if command -v rustup >/dev/null 2>&1 && ! rustup target list --installed | grep -qx 'x86_64-unknown-linux-gnu'; then
    echo 'Rust is missing the required x86_64-unknown-linux-gnu target.' >&2
    echo 'Install it with:' >&2
    echo '  rustup target add x86_64-unknown-linux-gnu' >&2
    exit 1
fi

echo "Building optimized Senin OS binaries..."
cargo build --workspace --locked --release --target-dir target

echo "Assembling production ISO..."
sudo -S env TMPDIR="${TMPDIR:-/var/tmp}" bash distro/iso/build.sh target/release "$output"

echo
echo "Production ISO ready:"
echo "  $output/senin-amd64.iso"
echo "  $output/SHA256SUMS"
(cd "$output" && sha256sum -c SHA256SUMS)
echo
echo 'Write the ISO to a USB drive in raw-image mode. This erases the selected drive.'
