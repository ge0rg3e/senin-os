param(
    [string]$ImageDirectory = (Join-Path $PSScriptRoot '..\dist\senin-vm-wallpaper-login'),
    [string]$Qemu,
    [switch]$Software,
    [switch]$Gpu
)
$ErrorActionPreference = 'Stop'
if (-not (Test-Path -LiteralPath (Join-Path $ImageDirectory 'senin.qcow2'))) {
    throw "No Senin image at '$ImageDirectory'. See senin/distro/vm/README.md for the native preview build."
}
if (-not $Qemu) {
    $projectQemu = Join-Path $PSScriptRoot '..\.work\qemu-stable\qemu-system-x86_64.exe'
    if (Test-Path -LiteralPath $projectQemu) {
        $Qemu = $projectQemu
    } else {
        $Qemu = (Get-Command qemu-system-x86_64.exe -ErrorAction Stop).Source
    }
}
$Qemu = (Resolve-Path -LiteralPath $Qemu).Path
$base = (Resolve-Path -LiteralPath (Join-Path $ImageDirectory 'senin.qcow2')).Path
$kernel = (Resolve-Path -LiteralPath (Join-Path $ImageDirectory 'vmlinuz')).Path
$initrd = (Resolve-Path -LiteralPath (Join-Path $ImageDirectory 'initrd.img')).Path
$overlay = Join-Path (Split-Path $base) 'senin-user.qcow2'
if (-not (Test-Path -LiteralPath $overlay)) {
    $qemuImg = Join-Path (Split-Path $Qemu) 'qemu-img.exe'
    & $qemuImg create -f qcow2 -F qcow2 -b $base $overlay
    if ($LASTEXITCODE) { throw "Could not create the persistent Senin VM disk." }
}
$accel = @('-accel', 'tcg,thread=multi')
if (-not $Software) { $accel = @('-accel', 'whpx') + $accel }
$drive = 'file=' + $overlay.Replace(',', ',,') + ',if=virtio,format=qcow2'
$video = if ($Gpu) { 'virtio-vga-gl' } else { 'virtio-vga' }
$display = if ($Gpu) { 'sdl,gl=on,show-cursor=on' } else { 'sdl,show-cursor=on' }
$qemuArgs = $accel + @(
    '-name', '"Senin OS Preview"', '-m', '3072', '-smp', '2', '-device', $video,
    '-audiodev', 'sdl,id=senin-audio', '-device', 'ich9-intel-hda', '-device', 'hda-output,audiodev=senin-audio',
    '-usb', '-device', 'usb-tablet', '-nic', 'user,model=virtio-net-pci', '-display', $display,
    '-kernel', ('"' + $kernel + '"'), '-initrd', ('"' + $initrd + '"'),
    '-append', '"root=LABEL=senin-root rw console=tty0 quiet splash"', '-drive', ('"' + $drive + '"')
)
$process = Start-Process -FilePath $Qemu -ArgumentList $qemuArgs -WindowStyle Maximized -PassThru -Wait
if ($process.ExitCode) { throw "Senin VM exited with code $($process.ExitCode)." }
