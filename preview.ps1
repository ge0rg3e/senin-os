param(
    [string]$ImageDirectory,
    [string]$Qemu,
    [switch]$Software,
    [switch]$Gpu = $true,
    [switch]$Microphone = $true,
    [switch]$Windowed = $true
)
$ErrorActionPreference = 'Stop'
if (-not $ImageDirectory) {
    $ImageDirectory = Join-Path $PSScriptRoot 'dist\senin-vm-select'
    if (-not (Test-Path -LiteralPath (Join-Path $ImageDirectory 'senin-user.qcow2'))) {
        $ImageDirectory = Join-Path $PSScriptRoot 'dist\senin-vm-studio'
    }
    if (-not (Test-Path -LiteralPath (Join-Path $ImageDirectory 'senin-user.qcow2'))) {
        $ImageDirectory = Join-Path $PSScriptRoot 'dist\senin-vm-centered'
    }
    if (-not (Test-Path -LiteralPath (Join-Path $ImageDirectory 'senin-user.qcow2'))) {
        $ImageDirectory = Join-Path $PSScriptRoot 'dist\senin-vm-modern'
    }
    if (-not (Test-Path -LiteralPath (Join-Path $ImageDirectory 'senin-user.qcow2'))) {
        $ImageDirectory = Join-Path $PSScriptRoot 'dist\senin-vm-thumbnails'
    }
    if (-not (Test-Path -LiteralPath (Join-Path $ImageDirectory 'senin-user.qcow2'))) {
        $ImageDirectory = Join-Path $PSScriptRoot 'dist\senin-vm-load'
    }
    if (-not (Test-Path -LiteralPath (Join-Path $ImageDirectory 'senin.qcow2'))) {
        $ImageDirectory = Join-Path $PSScriptRoot 'dist\senin-vm-fast-login'
    }
}
if (-not (Test-Path -LiteralPath (Join-Path $ImageDirectory 'senin.qcow2'))) {
    throw "No Senin image at '$ImageDirectory'. See senin/distro/vm/README.md for the native preview build."
}
if (-not $Qemu) {
    $projectQemu = Join-Path $PSScriptRoot '..\.work\qemu-stable\qemu-system-x86_64.exe'
    $localQemu = Join-Path $PSScriptRoot 'target\qa\qemu\qemu-system-x86_64.exe'
    if (Test-Path -LiteralPath $localQemu) {
        $Qemu = $localQemu
    } elseif (Test-Path -LiteralPath $projectQemu) {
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
$adapter = if ($Gpu) { 'virtio-vga-gl' } else { 'VGA' }
$mode = if ($Windowed) { 'xres=1600,yres=900' } else { 'xres=1920,yres=1080' }
$video = @('-device', "$adapter,$mode")
# Xorg draws the guest pointer. Let SDL hide the Windows pointer over the tablet surface.
$display = 'sdl,show-cursor=off'
$codec = if ($Microphone) { 'hda-duplex' } else { 'hda-output' }
if ($Gpu) { $display += ',gl=on' }
$qemuArgs = $accel + @(
    '-name', '"Senin OS Preview"', '-m', '3072', '-smp', '2'
) + $video + @(
    '-audiodev', 'sdl,id=senin-audio', '-device', 'ich9-intel-hda', '-device', "$codec,audiodev=senin-audio",
    '-usb', '-device', 'usb-tablet', '-nic', 'user,model=virtio-net-pci', '-display', $display,
    '-kernel', ('"' + $kernel + '"'), '-initrd', ('"' + $initrd + '"'),
    '-append', '"root=LABEL=senin-root rw console=tty0 quiet splash mem_sleep_default=s2idle"', '-drive', ('"' + $drive + '"')
)
if (-not $Windowed) { $qemuArgs += '-full-screen' }
$process = Start-Process -FilePath $Qemu -ArgumentList $qemuArgs -PassThru -Wait
if ($process.ExitCode) { throw "Senin VM exited with code $($process.ExitCode)." }
