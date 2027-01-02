#!/bin/bash
set -euo pipefail
output=$(realpath -m "$2")
mkdir -p "$output"
SENIN_VERSION=${SENIN_VERSION:?set the desktop version} bash "$(dirname "$0")/desktop.sh" "$1" "$output/root" -s
package=senin-desktop-amd64.tar.gz
tar -czf "$output/$package" -C "$output/root/usr/local/lib/senin/current" senin-{compositor,files,terminal,editor,media,settings,task-manager,calendar,calculator,software,update} sounds
cd "$output"
printf '%s ' "$SENIN_VERSION" > desktop.txt
sha256sum "$package" >> desktop.txt
