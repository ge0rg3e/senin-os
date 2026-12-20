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

required=(cargo lb readelf rsvg-convert xorriso sha256sum)
missing=()
for command_name in "${required[@]}"; do
    command -v "$command_name" >/dev/null 2>&1 || missing+=("$command_name")
done
if ((${#missing[@]})); then
    printf 'Missing build tools: %s\n' "${missing[*]}" >&2
    echo 'See distro/iso/BUILD.md for the Debian package install command.' >&2
    exit 1
fi

echo "Building optimized Senin OS binaries..."
cargo build --workspace --locked --release --target-dir target

echo "Assembling production ISO..."
sudo env TMPDIR="${TMPDIR:-/var/tmp}" bash distro/iso/build.sh target/release "$output"

echo
echo "Production ISO ready:"
echo "  $output/senin-amd64.iso"
echo "  $output/SHA256SUMS"
(cd "$output" && sha256sum -c SHA256SUMS)
echo
echo 'Write the ISO to a USB drive in raw-image mode. This erases the selected drive.'
