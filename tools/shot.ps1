param(
  [string]$Exe = "$PSScriptRoot\..\target\release\RustViewer.exe",
  [string]$File = "",
  [string]$Out,
  [string]$Keys = "",          # SendKeys sequence sent after launch, e.g. "{TAB}"
  [string]$Clicks = "",        # "x,y;x,y" in window-relative logical px (client area from top-left of window rect)
  [int]$Wait = 2500,
  [switch]$Keep,
  [int]$AttachPid = 0
)
Add-Type -AssemblyName System.Drawing
Add-Type -AssemblyName System.Windows.Forms
Add-Type @"
using System; using System.Runtime.InteropServices;
public static class W {
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, uint dx, uint dy, uint d, UIntPtr e);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  public delegate bool EnumProc(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc cb, IntPtr l);
  public static IntPtr Find(uint pid) {
    IntPtr found = IntPtr.Zero;
    EnumWindows((h, l) => {
      uint p; GetWindowThreadProcessId(h, out p);
      RECT r; GetWindowRect(h, out r);
      if (p == pid && IsWindowVisible(h) && (r.R - r.L) > 200) { found = h; return false; }
      return true;
    }, IntPtr.Zero);
    return found;
  }
  [DllImport("dwmapi.dll")] public static extern int DwmGetWindowAttribute(IntPtr h, int a, out RECT r, int s);
}
"@
Remove-Item Env:RUSTVIEWER_TRACE -ErrorAction SilentlyContinue
Remove-Item Env:RUSTVIEWER_TRACE_EXIT -ErrorAction SilentlyContinue
if ($AttachPid) { $p = Get-Process -Id $AttachPid } else {
$a = @("--new-window"); if ($File) { $a += "`"$File`"" }
$p = Start-Process $Exe -ArgumentList $a -PassThru }
$h = [IntPtr]::Zero
for ($i = 0; $i -lt 50 -and $h -eq [IntPtr]::Zero; $i++) { Start-Sleep -Milliseconds 100; $h = [W]::Find([uint32]$p.Id) }
Start-Sleep -Milliseconds 600
[W]::SetForegroundWindow($h) | Out-Null
$r = New-Object W+RECT
[W]::DwmGetWindowAttribute($h, 9, [ref]$r, 16) | Out-Null
if ($Keys) { [System.Windows.Forms.SendKeys]::SendWait($Keys); Start-Sleep -Milliseconds 400 }
if ($Clicks) {
  foreach ($c in $Clicks.Split(';')) {
    $xy = $c.Split(','); $x = [int]$xy[0]; $y = [int]$xy[1]
    if ($x -lt 0) { $x = ($r.R - $r.L) + $x }
    if ($y -lt 0) { $y = ($r.B - $r.T) + $y }
    [W]::SetCursorPos($r.L + $x, $r.T + $y) | Out-Null
    Start-Sleep -Milliseconds 150
    [W]::mouse_event(2, 0, 0, 0, [UIntPtr]::Zero); [W]::mouse_event(4, 0, 0, 0, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds 400
  }
}
Start-Sleep -Milliseconds $Wait
[W]::DwmGetWindowAttribute($h, 9, [ref]$r, 16) | Out-Null
$w = $r.R - $r.L; $hh = $r.B - $r.T
$bmp = New-Object System.Drawing.Bitmap $w, $hh
$g = [System.Drawing.Graphics]::FromImage($bmp)
$g.CopyFromScreen($r.L, $r.T, 0, 0, $bmp.Size)
$bmp.Save($Out, [System.Drawing.Imaging.ImageFormat]::Png)
$g.Dispose(); $bmp.Dispose()
if (-not $Keep) { Stop-Process -Id $p.Id -Force } else { "pid=$($p.Id)" }
"saved $Out ${w}x${hh}"
