param(
  [string]$Out = "shot.png",
  [int]$ClickDx = -1,
  [int]$ClickDy = -1
)
Add-Type -Name Win32 -Namespace W2 -MemberDefinition @"
public struct RECT { public int Left; public int Top; public int Right; public int Bottom; }
[DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
[DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
[DllImport("user32.dll")] public static extern void mouse_event(int f,int x,int y,int d,int e);
"@
$p = Get-Process diffract | Sort-Object StartTime | Select-Object -Last 1
if ($null -eq $p) { Write-Host "no diffract process"; exit 1 }
[void][W2.Win32]::SetForegroundWindow($p.MainWindowHandle)
Start-Sleep -Milliseconds 400
$r = New-Object 'W2.Win32+RECT'
[void][W2.Win32]::GetWindowRect($p.MainWindowHandle, [ref]$r)
Write-Host "RECT $($r.Left) $($r.Top) $($r.Right) $($r.Bottom)"
if ($ClickDx -ge 0) {
  Add-Type -AssemblyName System.Windows.Forms
  [System.Windows.Forms.Cursor]::Position = New-Object System.Drawing.Point(($r.Left + $ClickDx), ($r.Top + $ClickDy))
  Start-Sleep -Milliseconds 300
  [W2.Win32]::mouse_event(0x2,0,0,0,0)
  [W2.Win32]::mouse_event(0x4,0,0,0,0)
  Start-Sleep -Milliseconds 1200
}
Add-Type -AssemblyName System.Drawing
$b = [System.Drawing.Bitmap]::new(1920,1080)
$g = [System.Drawing.Graphics]::FromImage($b)
$g.CopyFromScreen(0,0,0,0,$b.Size)
$b.Save($Out)
$g.Dispose(); $b.Dispose()
Write-Host "saved $Out"
