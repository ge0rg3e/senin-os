#!/bin/bash
# Test both image builders and the shared greetd session without touching host PAM.
set -euo pipefail
cd "$(dirname "$0")/.."
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
for package in gnome-keyring libpam-gnome-keyring libsecret-1-0; do
    grep -Fxq "$package" distro/iso/config/package-lists/senin.list.chroot
    grep -Eq ",$package(,|$)" distro/vm/build.sh
done
mkdir -p "$work/etc/pam.d" "$work/etc/security"
printf '%s\n' '@include login' > "$work/etc/pam.d/greetd-greeter"
cp "$work/etc/pam.d/greetd-greeter" "$work/etc/pam.d/greetd"
printf '%s\n' '-auth  optional   pam_gnome_keyring.so' >> "$work/etc/pam.d/greetd"
for pass in 1 2; do
    sh distro/vm/senin-install-display "$work"
done
test "$(grep -c 'pam_gnome_keyring.so' "$work/etc/pam.d/greetd")" = 2
grep -Eq '^-?session .*pam_gnome_keyring.so auto_start' "$work/etc/pam.d/greetd"
if grep -q 'pam_gnome_keyring' "$work/etc/pam.d/greetd-greeter"; then
    echo 'Unexpected greeter keyring hook' >&2
    exit 1
fi

# Replace the graphical programs and exercise the real session entry point.
mkdir "$work/bin" "$work/current" "$work/home"
sed -e "s|^base=.*|base=$work|" -e "s|^state=.*|state=$work/state|" \
    -e 's|/usr/local/libexec/senin-preview-cache|/nonexistent/senin-preview-cache|g' \
    distro/vm/senin-xclient > "$work/start"
cat > "$work/bin/gnome-keyring-daemon" <<'STUB'
#!/bin/sh
echo "$*" >> "$HOME/startup"
exit 1
STUB
ln -s /bin/true "$work/bin/openbox"
ln -s /bin/true "$work/bin/dbus-update-activation-environment"
cat > "$work/current/senin-compositor" <<'STUB'
#!/bin/sh
set -eu
[ "$2" != --greeter ] || exit 0
test "$XDG_CURRENT_DESKTOP" = Senin:GNOME
touch "$HOME/desktop"
STUB
chmod +x "$work/bin/gnome-keyring-daemon" "$work/current/senin-compositor"
HOME="$work/home" PATH="$work/bin:$PATH" sh "$work/start" --greeter
test ! -e "$work/home/startup"
HOME="$work/home" PATH="$work/bin:$PATH" sh "$work/start" --login-transition 2>"$work/error"
grep -Fq 'could not initialize the user keyring' "$work/error"
test -e "$work/home/desktop"
grep -Fxq -- '--start --components=secrets' "$work/home/startup"
echo 'PASS keyring packaging, user-only PAM hooks and desktop startup on keyring failure'

# With --session, supply the PAM login input to an isolated daemon twice.
# Only the disposable home survives between D-Bus sessions.
if [ "${1-}" != --session ]; then exit 0; fi
for program in dbus-run-session secret-tool gnome-keyring-daemon; do
    command -v "$program" >/dev/null
done
rm "$work/bin/gnome-keyring-daemon"
for phase in store lookup; do
    mkdir -m 700 "$work/$phase"
    env -i HOME="$work/home" XDG_RUNTIME_DIR="$work/$phase" LANG=C.UTF-8 \
        PATH="$work/bin:$PATH" LD_LIBRARY_PATH="${LD_LIBRARY_PATH-}" \
        dbus-run-session -- bash -euc '
            printf %s disposable-login | gnome-keyring-daemon --login --foreground &
            daemon=$!
            trap "kill $daemon 2>/dev/null || true; wait $daemon || true" EXIT
            for i in {1..120}; do
                [ ! -S "$XDG_RUNTIME_DIR/keyring/control" ] || break
                sleep 0.025
            done
            test -S "$XDG_RUNTIME_DIR/keyring/control"
            sh "$1/start" --login-transition
            if [ "$2" = store ]; then
                printf %s disposable-item | timeout 10 secret-tool store --label="Senin Test" app senin-test
            fi
            test "$(timeout 10 secret-tool lookup app senin-test)" = disposable-item
        ' _ "$work" "$phase"
done
echo 'PASS secret retrieved by a separate client after restarting the keyring and D-Bus'
