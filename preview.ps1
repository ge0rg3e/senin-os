param(
    [string]$ImageDirectory,
    [string]$Qemu,
    [switch]$Software,
    [ValidateRange(1, 16)]
    [int]$Cpus = [Math]::Min(4, [Math]::Max(1, [Environment]::ProcessorCount - 1)),
    [switch]$BootLogs,
    [switch]$Gpu = $true,
    [switch]$Microphone = $true,
    [switch]$Windowed = $true
)
$ErrorActionPreference = 'Stop'
# A local selection can point to an independent working disk on a faster drive.
# Never fall back to a stale copy when the selected drive is unavailable.
$selection = Join-Path $PSScriptRoot 'dist\preview-directory.txt'
if (-not $ImageDirectory -and (Test-Path -LiteralPath $selection)) {
    $ImageDirectory = (Get-Content -LiteralPath $selection -Raw -Encoding UTF8).Trim()
    if (!$ImageDirectory -or !(Test-Path -LiteralPath (Join-Path $ImageDirectory 'senin-user.qcow2') -PathType Leaf)) {
        throw "The working disk selected in '$selection' is unavailable."
    }
}
if (-not $ImageDirectory) {
    $ImageDirectory = Join-Path $PSScriptRoot 'dist\senin-vm-portal'
    if (-not (Test-Path -LiteralPath (Join-Path $ImageDirectory 'senin.qcow2'))) {
        $ImageDirectory = Join-Path $PSScriptRoot 'dist\senin-vm-smooth'
    }
    if (-not (Test-Path -LiteralPath (Join-Path $ImageDirectory 'senin-user.qcow2'))) {
        $ImageDirectory = Join-Path $PSScriptRoot 'dist\senin-vm-lateral'
    }
    if (-not (Test-Path -LiteralPath (Join-Path $ImageDirectory 'senin-user.qcow2'))) {
        $ImageDirectory = Join-Path $PSScriptRoot 'dist\senin-vm-select'
    }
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
$overlay = Join-Path $ImageDirectory 'senin-user.qcow2'
if (!(Test-Path -LiteralPath $overlay) -and !(Test-Path -LiteralPath (Join-Path $ImageDirectory 'senin.qcow2'))) {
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
$kernel = (Resolve-Path -LiteralPath (Join-Path $ImageDirectory 'vmlinuz')).Path
$initrd = (Resolve-Path -LiteralPath (Join-Path $ImageDirectory 'initrd.img')).Path
if (-not (Test-Path -LiteralPath $overlay)) {
    $base = (Resolve-Path -LiteralPath (Join-Path $ImageDirectory 'senin.qcow2')).Path
    $qemuImg = Join-Path (Split-Path $Qemu) 'qemu-img.exe'
    & $qemuImg create -f qcow2 -F qcow2 -b $base $overlay
    if ($LASTEXITCODE) { throw "Could not create the persistent Senin VM disk." }
}
$overlay = (Resolve-Path -LiteralPath $overlay).Path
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
$config = Join-Path $PSScriptRoot 'distro\vm\boot.conf'
$verboseBoot = $BootLogs -or (Select-String -Quiet -LiteralPath $config -Pattern '^\s*show_logs\s*=\s*true\s*$')
$kernelArgs = 'root=LABEL=senin-root rw console=tty0 mem_sleep_default=s2idle'
if ($verboseBoot) {
    $kernelArgs += ' nosplash plymouth.enable=0 loglevel=7 systemd.show_status=yes'
} else {
    $kernelArgs += ' quiet splash loglevel=0 systemd.show_status=false rd.systemd.show_status=false vt.global_cursor_default=0 udev.log_level=3 plymouth.splash-delay=0'
}
$smoothPreview = $Windowed -and !$verboseBoot -and (Test-Path -LiteralPath (Join-Path $ImageDirectory 'senin-boot-v1'))
if ($smoothPreview) {
    $kernelArgs += ' console=ttyS0 systemd.mask=serial-getty@ttyS0.service plymouth.ignore-serial-consoles'
}
$qemuArgs = $accel + @(
    '-name', '"Senin OS Preview"', '-m', '3072', '-smp', $Cpus.ToString()
) + $video + @(
    '-audiodev', 'sdl,id=senin-audio', '-device', 'ich9-intel-hda', '-device', "$codec,audiodev=senin-audio",
    '-device', 'virtio-tablet-pci', '-nic', 'user,model=virtio-net-pci', '-display', $display,
    '-kernel', ('"' + $kernel + '"'), '-initrd', ('"' + $initrd + '"'),
    '-append', ('"' + $kernelArgs + '"'), '-drive', ('"' + $drive + '"')
)
if (-not $Windowed) { $qemuArgs += '-full-screen' }
if ($smoothPreview) {
    . (Join-Path $PSScriptRoot 'distro\vm\preview-boot.ps1')
    $process = Start-SeninPreview -Executable $Qemu -Arguments $qemuArgs -Logo (Join-Path $PSScriptRoot 'icons\logo.png')
} else {
    $process = Start-Process -FilePath $Qemu -ArgumentList $qemuArgs -PassThru
}
$process.WaitForExit()
if ($process.ExitCode) { throw "Senin VM exited with code $($process.ExitCode)." }
