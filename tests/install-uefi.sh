#!/bin/bash
# Interactive install and cold-boot test. Run as a regular user.
set -euo pipefail
unset CDPATH
umask 077
fail() { echo "$*" >&2; exit 1; }
usage='Usage: tests/install-uefi.sh {install|install-pc} NEW_VM_DIR ISO | {boot|check} VM_DIR [std|virtio]'
(( EUID != 0 )) || fail 'Run this test without sudo.'
[[ $# -ge 2 && $# -le 3 ]] || fail "$usage"
vm=$2
gpu=std
devices=()
firmware=${OVMF_DIR:-/usr/share/OVMF}
code=$firmware/OVMF_CODE_4M.fd
vars=$firmware/OVMF_VARS_4M.fd
hardware=(-machine q35 -m 4096 -nic none)
size=40G
if [[ $1 == install-pc || ( $1 != install && -f $vm/pc-profile ) ]]; then
    code=$firmware/OVMF_CODE_4M.secboot.fd
    vars=$firmware/OVMF_VARS_4M.ms.fd
    size=64G
    hardware=(-machine q35,smm=on -global driver=cfi.pflash01,property=secure,value=on
              -m 6144 -nic user,model=e1000e -device qemu-xhci,id=xhci
              -device usb-kbd,bus=xhci.0 -device usb-tablet,bus=xhci.0
              -audiodev none,id=sound -device ich9-intel-hda -device hda-duplex,audiodev=sound)
fi
[[ -f $code && -r $code ]] || fail "Missing $code. Set OVMF_DIR to the firmware directory."
code=$(realpath -- "$code")
command -v qemu-system-x86_64 >/dev/null || fail 'Install qemu-system-x86.'
case $1 in
    install|install-pc)
        [[ $# == 3 && -f $3 && -r $3 ]] || fail "$usage"
        iso=$(realpath -- "$3")
        command -v qemu-img >/dev/null || fail 'Install qemu-utils.'
        [[ -f $vars && -r $vars ]] || fail "Missing $vars"
        mkdir -- "$vm" || fail 'Choose a new VM directory. Existing installations are preserved.'
        cp -- "$vars" "$vm/vars.fd"
        chmod u+w "$vm/vars.fd"
        (cd -- "$vm" && qemu-img create -f qcow2 system.qcow2 "$size")
        if [[ $1 == install-pc ]]; then
            touch "$vm/pc-profile"
            devices=(-drive "if=none,id=stick,format=raw,readonly=on,file=${iso//,/,,}"
                     -device usb-storage,bus=xhci.0,drive=stick,removable=on,bootindex=1)
        else
            devices=(-drive "media=cdrom,format=raw,readonly=on,file=${iso//,/,,}" -boot once=d)
        fi
        ;;
    boot|check)
        gpu=${3:-std}
        [[ $gpu == std || $gpu == virtio ]] || fail "$usage"
        ;;
    *) fail "$usage" ;;
esac
cd -- "$vm"
for file in system.qcow2 vars.fd; do
    [[ -f $file && ! -L $file ]] || fail "Expected a regular VM file at $vm/$file"
done
cpu=(-accel tcg -cpu max)
if [[ -r /dev/kvm && -w /dev/kvm ]]; then cpu=(-accel kvm -cpu host); fi
log=$(mktemp "$1-$gpu-XXXXXX.log")
echo "UEFI $1 with $gpu graphics. Serial output in $vm/$log"
# Keep the PC's interactive boot free of the preview's virtio devices.
if [[ $1 == check || ( $1 == boot && ! -f pc-profile ) ]]; then
    # The display service and greeter already report these two milestones
    # to the preview. Neither requires a guest agent or an automatic login.
    frames=${log%.log}.frames
    echo "Display startup and first frame in $vm/$frames"
    devices=(-chardev "file,id=frames,path=$frames"
             -device virtio-serial-pci
             -device virtserialport,chardev=frames,name=org.senin.boot)
fi
# Exit at reboot so the next start has no installation media attached.
qemu=(qemu-system-x86_64 -name 'Senin OS UEFI test' "${hardware[@]}" "${cpu[@]}"
      -smp 4 -vga "$gpu" -no-reboot -serial "file:$log"
      -drive "if=pflash,unit=0,format=raw,readonly=on,file=${code//,/,,}"
      -drive if=pflash,unit=1,format=raw,file=vars.fd
      -drive file=system.qcow2,if=none,id=drive0,format=qcow2
      -device nvme,drive=drive0,serial=SeninTest "${devices[@]}")
if [[ $1 != check ]]; then exec "${qemu[@]}"; fi

# Snapshot both the system disk and EFI variables for repeatable cold boots.
"${qemu[@]}" -snapshot -display none -monitor none &
pid=$!
trap 'kill "$pid" 2>/dev/null || true; wait "$pid" || true' EXIT
until [[ -f $frames ]] && grep -Fxq ready "$frames"; do
    kill -0 "$pid" 2>/dev/null || fail "QEMU exited before the greeter was ready."
    (( SECONDS < 300 )) || fail "No greeter frame within 300 seconds. See $vm/$log and $vm/$frames."
    sleep 1
done
echo "Greeter reported its first frame after $SECONDS seconds ($gpu)."
