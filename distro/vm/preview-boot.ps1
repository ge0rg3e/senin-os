# The firmware and the Xorg mode switch both precede the first greeter frame.
# Keep the preview at one size while the guest changes video modes.
function Start-SeninPreview {
    param([string]$Executable, [string[]]$Arguments, [string]$Logo)
    Add-Type -AssemblyName System.Windows.Forms,System.Drawing
    if (-not ('SeninPreviewWindow' -as [type])) {
        Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class SeninPreviewWindow {
    private delegate bool Visitor(IntPtr window, IntPtr data);
    [DllImport("user32.dll")] private static extern bool EnumWindows(Visitor callback, IntPtr data);
    [DllImport("user32.dll")] private static extern uint GetWindowThreadProcessId(IntPtr window, out uint pid);
    [DllImport("user32.dll")] private static extern bool GetClientRect(IntPtr window, out Rect bounds);
    [StructLayout(LayoutKind.Sequential)] private struct Rect { public int left, top, right, bottom; }
    [DllImport("user32.dll")] public static extern bool ShowWindowAsync(IntPtr window, int state);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr window);
    [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr window, IntPtr after, int x, int y, int w, int h, uint flags);
    [DllImport("user32.dll")] private static extern bool IsWindowVisible(IntPtr window);
    [DllImport("user32.dll")] private static extern bool GetWindowRect(IntPtr window, out Rect bounds);
    public static void Park(IntPtr window) {
        Rect bounds;
        if (GetWindowRect(window, out bounds) && bounds.left != -16000)
            SetWindowPos(window, IntPtr.Zero, -16000, -16000, 0, 0, 0x4015);
    }
    public static IntPtr Find(int process) {
        IntPtr found = IntPtr.Zero;
        EnumWindows(delegate(IntPtr h, IntPtr data) {
            uint pid;
            Rect size;
            GetWindowThreadProcessId(h, out pid);
            if (pid != process || !IsWindowVisible(h) || !GetClientRect(h, out size) || size.right < 320 || size.bottom < 200) return true;
            found = h;
            return false;
        }, IntPtr.Zero);
        return found;
    }
}
"@
    }
    $signal = [IO.Path]::GetTempFileName()
    $Arguments += @('-chardev', ('"file,id=seninboot,path=' + $signal.Replace(',', ',,') + '"'),
                    '-device', 'virtio-serial-pci', '-device', 'virtserialport,chardev=seninboot,name=org.senin.boot')
    $form = [Windows.Forms.Form]::new()
    $form.Text = 'Senin OS Preview'
    $form.StartPosition = 'CenterScreen'
    $form.TopMost = $true
    $form.AutoScaleMode = 'None'
    $form.ClientSize = [Drawing.Size]::new(1600, 900)
    $form.BackColor = [Drawing.Color]::FromArgb(19,20,24)
    $form.KeyPreview = $true
    $form.MaximizeBox = $false
    $form.Add_KeyDown({ if ($_.KeyCode -eq 'Escape') { $this.Tag = 'skip' } })
    $picture = [Windows.Forms.PictureBox]::new()
    $picture.Image = [Drawing.Image]::FromFile($Logo)
    $picture.SizeMode = 'Zoom'
    $picture.SetBounds(748,347,104,104)
    $track = [Windows.Forms.Panel]::new()
    $track.SetBounds(696,490,208,4)
    $track.BackColor = [Drawing.Color]::FromArgb(60,62,69)
    $bar = [Windows.Forms.Panel]::new()
    $bar.SetBounds(0,0,4,4)
    $bar.BackColor = [Drawing.Color]::FromArgb(255,189,100)
    $track.Controls.Add($bar)
    $status = [Windows.Forms.Label]::new()
    $status.SetBounds(600,506,400,26)
    $status.Font = [Drawing.Font]::new('Segoe UI',10)
    $status.ForeColor = [Drawing.Color]::FromArgb(209,212,219)
    $status.TextAlign = 'MiddleCenter'
    $status.Text = 'Starting...'
    $form.Controls.AddRange(@($picture,$track,$status))
    foreach ($control in $form.Controls) { $control.Anchor = 'None' }
    $vm = $null
    $window = [IntPtr]::Zero
    $Arguments += @('-serial','null','-parallel','none')
    try {
        $form.Show()
        $form.Refresh()
        $clock = [Diagnostics.Stopwatch]::StartNew()
        $vm = Start-Process -FilePath $Executable -ArgumentList $Arguments -PassThru
        while (!$vm.HasExited -and $form.Visible -and !$form.Tag -and $clock.Elapsed.TotalSeconds -lt 90) {
            [Windows.Forms.Application]::DoEvents()
            if (!$form.Visible) { break }
            $handle = [SeninPreviewWindow]::Find($vm.Id)
            if ($handle -ne [IntPtr]::Zero) {
                [SeninPreviewWindow]::Park($handle)
                if ($window -ne $handle) {
                    $window = $handle
                    if ($form.WindowState -ne 'Minimized') { $form.Activate() }
                }
            }
            $seconds = $clock.Elapsed.TotalSeconds
            $bytes = [IO.FileInfo]::new($signal).Length
            # The guest writes "display\n" before Xorg and "ready\n" after presentation.
            if ($seconds -ge 4 -and $form.TopMost) { $form.TopMost = $false }
            if ($bytes -ge 14) {
                $bar.Width = 208
                $status.Text = 'Welcome'
                $form.TopMost = $false
                $form.Refresh()
                Start-Sleep -Milliseconds 120
                break
            }
            $fraction = 0.88 * $seconds / ($seconds + 9)
            if ($bytes -ge 8) {
                $status.Text = 'Preparing sign-in...'
                $fraction = 0.92
            }
            $target = [int](208 * $fraction)
            if ($bar.Width -lt $target) { $bar.Width++ }
            Start-Sleep -Milliseconds 25
        }
    } finally {
        if ($vm -and !$vm.HasExited) {
            $window = [SeninPreviewWindow]::Find($vm.Id)
            if ($window -ne [IntPtr]::Zero) {
                $minimized = $form.WindowState -eq 'Minimized'
                $activate = $form.ContainsFocus
                $bounds = if ($minimized) { $form.RestoreBounds } else { $form.Bounds }
                [void][SeninPreviewWindow]::SetWindowPos($window,[IntPtr]::Zero,$bounds.X,$bounds.Y,0,0,0x4015)
                if ($minimized) { [void][SeninPreviewWindow]::ShowWindowAsync($window,7) }
                if ($activate) { [void][SeninPreviewWindow]::SetForegroundWindow($window) }
                Start-Sleep -Milliseconds 80
            }
        }
        if (!$vm) { Remove-Item -LiteralPath $signal -ErrorAction SilentlyContinue }
        $picture.Image.Dispose()
        $form.Dispose()
    }
    try {
        $vm.WaitForExit()
    } finally {
        Remove-Item -LiteralPath $signal -ErrorAction SilentlyContinue
    }
    return $vm
}
