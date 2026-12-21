#!/bin/bash
# Build a standalone crates.io GPUI 0.2.2 app without editing its checkout,
# lockfile, the Cargo registry or the desktop installation.
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
app=$(realpath "${1:?usage: tools/gpui/build.sh /path/to/app}")
test -f "$app/Cargo.lock" && test -f "$app/Cargo.toml" || {
    echo 'Expected a standalone Cargo application with Cargo.lock' >&2
    exit 1
}
stage=$(mktemp -d)
trap 'rm -r -- "$stage"' EXIT
mkdir "$stage/app"
tar -C "$app" --exclude=./target --exclude=./.git -cf - . | tar -C "$stage/app" -xf -
cd "$root"
cache=${CARGO_HOME:-$HOME/.cargo}/registry/cache
unpack_dependency() {
    local version=$1 checksum=$2
    if ! grep -Fq "$checksum" "$stage/app/Cargo.lock"; then
        echo "Expected $version from crates.io in Cargo.lock" >&2
        exit 1
    fi
    if ! compgen -G "$cache/*/$version.crate" >/dev/null; then
        cargo fetch --locked --manifest-path "$stage/app/Cargo.toml" --target x86_64-unknown-linux-gnu
    fi
    local archives=("$cache"/*/"$version.crate")
    echo "$checksum  ${archives[0]}" | sha256sum --check
    tar -C "$stage" -xzf "${archives[0]}"
    patch --batch --fuzz=0 -s -d "$stage/$version" -p1 < "tools/gpui/$version.patch"
}
unpack_dependency gpui-0.2.2 979b45cfa6ec723b6f42330915a1b3769b930d02b2d505f9697f8ca602bee707
unpack_dependency blade-graphics-0.7.1 e71cfb73b98eb9f58ee84048aa1bdf4e7497fd20c141b57523499fa066b48fed
gpui=$stage/gpui-0.2.2
install -Dm644 tools/gpui/senin.rs "$gpui/src/platform/linux/headless/client/senin.rs"
install -m644 tools/gpui/offscreen.rs "$gpui/src/platform/blade/"
printf '\n[dependencies.senin-display]\npath = "%s/crates/senin-display"\n' "$root" >> "$gpui/Cargo.toml"
cargo build --release --manifest-path "$stage/app/Cargo.toml" --target-dir "$root/target/gpui-native/build" \
    --config "patch.crates-io.blade-graphics.path='$stage/blade-graphics-0.7.1'" \
    --config "patch.crates-io.gpui.path='$gpui'"
