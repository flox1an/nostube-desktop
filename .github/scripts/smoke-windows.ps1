# Plays generated clips in the real app, drives it with simulated input and takes screenshots.
param([Parameter(Mandatory)][string]$Exe, [Parameter(Mandatory)][string]$Out)
$ErrorActionPreference = "Stop"

Add-Type -AssemblyName System.Drawing, System.Windows.Forms
Add-Type @"
using System;
using System.Runtime.InteropServices;
using System.Text;
public static class Win {
  [StructLayout(LayoutKind.Sequential)] public struct Rect { public int L, T, R, B; }
  delegate bool EnumProc(IntPtr h, IntPtr p);
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowEx(IntPtr p, IntPtr after, string cls, string title);
  [StructLayout(LayoutKind.Sequential)] struct Point { public int X, Y; }
  [DllImport("user32.dll")] static extern IntPtr WindowFromPoint(Point p);
  public static IntPtr At(int x, int y) { return WindowFromPoint(new Point { X = x, Y = y }); }
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int cmd);
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, uint x, uint y, uint d, IntPtr e);
  [DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte scan, uint f, IntPtr e);
  [DllImport("user32.dll")] public static extern bool MoveWindow(IntPtr h, int x, int y, int w, int ht, bool r);
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr h, out Rect r);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] static extern bool IsWindowEnabled(IntPtr h);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] static extern bool EnumChildWindows(IntPtr h, EnumProc cb, IntPtr p);
  [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc cb, IntPtr p);
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  static string Describe(IntPtr h) {
    var name = new StringBuilder(64); GetClassName(h, name, 64);
    Rect r; GetWindowRect(h, out r);
    return name + " " + r.L + "," + r.T + " " + (r.R - r.L) + "x" + (r.B - r.T)
      + (IsWindowVisible(h) ? " visible" : " hidden") + (IsWindowEnabled(h) ? "" : " disabled");
  }
  // Every top-level window of the process with its descendants.
  public static string Tree(uint process) {
    var s = new StringBuilder();
    EnumWindows((h, p) => {
      uint pid; GetWindowThreadProcessId(h, out pid);
      if (pid == process) {
        s.AppendLine(Describe(h));
        EnumChildWindows(h, (c, q) => { s.AppendLine("  " + Describe(c)); return true; }, IntPtr.Zero);
      }
      return true;
    }, IntPtr.Zero);
    return s.ToString();
  }
  public static Rect Bounds(IntPtr h) { Rect r; GetWindowRect(h, out r); return r; }
}
"@
[void][Win]::SetProcessDPIAware()

New-Item -ItemType Directory -Force -Path $Out | Out-Null
$Out = (Resolve-Path $Out).Path
$Exe = (Resolve-Path $Exe).Path
$failures = [System.Collections.Generic.List[string]]::new()
function Say($text) { Write-Host $text; Add-Content "$Out\report.txt" $text }
function Check($ok, $what) {
  Say "$(if ($ok) { 'ok  ' } else { 'FAIL' }) $what"
  if (-not $ok) { $failures.Add($what) }
}

try { Set-DisplayResolution -Width 1920 -Height 1080 -Force } catch { Say "resolution: $_" }
Start-Sleep 2
$screen = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
Say "screen: $screen"
Get-CimInstance Win32_VideoController | ForEach-Object { Say "adapter: $($_.Name)" }

# --- Clips: moving test pattern (16:9 with sound) and still colour bars (4:3) ------------
$clips = Join-Path $env:RUNNER_TEMP "clips"
New-Item -ItemType Directory -Force -Path $clips | Out-Null
$x264 = "-c:v", "libx264", "-preset", "veryfast", "-pix_fmt", "yuv420p", "-movflags", "+faststart"
ffmpeg -v error -y -f lavfi -i "testsrc2=s=1280x720:r=30,scroll=h=0.004" -f lavfi -i "sine=f=220" -t 120 @x264 -c:a aac "$clips\pattern.mp4"
ffmpeg -v error -y -f lavfi -i "smptebars=s=640x480:r=30" -t 120 @x264 "$clips\bars.mp4"
$server = Start-Process python -ArgumentList "-m", "http.server", "8123", "--bind", "127.0.0.1" -WorkingDirectory $clips -PassThru -WindowStyle Hidden

# --- Helpers -----------------------------------------------------------------------------
$script:app = $null; $script:hwnd = [IntPtr]::Zero
function Grab {
  $bmp = [System.Drawing.Bitmap]::new($screen.Width, $screen.Height)
  $g = [System.Drawing.Graphics]::FromImage($bmp)
  $g.CopyFromScreen(0, 0, 0, 0, $bmp.Size); $g.Dispose()
  $bmp
}
function Shot($name) {
  $bmp = Grab; $bmp.Save("$Out\$name.png"); $bmp.Dispose()
  Add-Content "$Out\windows.txt" "== $name`n$([Win]::Tree($script:app.Id))"
}
# Pixels of a patch in the upper middle of the player, clear of pause icon and controls.
function Patch {
  $r = [Win]::Bounds($script:hwnd); $bmp = Grab
  $colors = foreach ($dx in -120..120 | Where-Object { $_ % 8 -eq 0 }) {
    foreach ($dy in -60..0 | Where-Object { $_ % 6 -eq 0 }) {
      $bmp.GetPixel(($r.L + $r.R) / 2 + $dx, $r.T + ($r.B - $r.T) * 0.35 + $dy).ToArgb()
    }
  }
  $bmp.Dispose(); $colors
}
function Moving { $a = Patch; Start-Sleep -Milliseconds 700; $b = Patch; (Compare-Object $a $b -SyncWindow 0 | Measure-Object).Count -gt 10 }
function Start-App($name, $file, $vars) {
  $userdir = Join-Path $env:RUNNER_TEMP "profile-$name"
  New-Item -ItemType Directory -Force -Path "$userdir\Roaming", "$userdir\Local" | Out-Null
  $old = @{}
  $vars = $vars + @{ APPDATA = "$userdir\Roaming"; LOCALAPPDATA = "$userdir\Local"; USERPROFILE = $userdir; NOSTUBE_MPV_LOG = "$Out\$name-mpv.log"; RUST_BACKTRACE = "1" }
  foreach ($k in $vars.Keys) { $old[$k] = [Environment]::GetEnvironmentVariable($k); [Environment]::SetEnvironmentVariable($k, $vars[$k]) }
  $script:app = Start-Process $Exe -ArgumentList $file -PassThru -RedirectStandardError "$Out\$name-app.log" -RedirectStandardOutput "$Out\$name-out.log"
  $null = $script:app.Handle # keeps the exit code readable
  foreach ($k in $old.Keys) { [Environment]::SetEnvironmentVariable($k, $old[$k]) }
  foreach ($i in 1..60) {
    Start-Sleep -Milliseconds 500; $script:app.Refresh()
    if ($script:app.MainWindowHandle -ne 0) { break }
  }
  $script:hwnd = $script:app.MainWindowHandle
  [void][Win]::MoveWindow($script:hwnd, 100, 60, 1320, 840, $true)
  [void][Win]::SetForegroundWindow($script:hwnd)
  Start-Sleep 8
  Say "--- $name (foreground: $([Win]::GetForegroundWindow() -eq $script:hwnd))"
}
function Stop-App($name) {
  [void][Win]::PostMessage($script:hwnd, 0x10, [IntPtr]::Zero, [IntPtr]::Zero)
  $done = $script:app.WaitForExit(15000)
  Check ($done -and $script:app.ExitCode -eq 0) "${name}: exits cleanly (exited: $done, code: $(if ($done) { $script:app.ExitCode }))"
  if (-not $done) { $script:app.Kill() }
}
function Move-To($fx, $fy) {
  $r = [Win]::Bounds($script:hwnd)
  $x = [int]($r.L + ($r.R - $r.L) * $fx); $y = [int]($r.T + ($r.B - $r.T) * $fy)
  [void][Win]::SetCursorPos($x - 3, $y); [Win]::mouse_event(1, 3, 0, 0, [IntPtr]::Zero); Start-Sleep -Milliseconds 150
}
function Click($fx, $fy) {
  Move-To $fx $fy
  [Win]::mouse_event(2, 0, 0, 0, [IntPtr]::Zero); Start-Sleep -Milliseconds 60
  [Win]::mouse_event(4, 0, 0, 0, [IntPtr]::Zero); Start-Sleep -Milliseconds 700
}
function Key($vk, [switch]$Ctrl) {
  if ($Ctrl) { [Win]::keybd_event(0x11, 0, 0, [IntPtr]::Zero) }
  [Win]::keybd_event($vk, 0, 0, [IntPtr]::Zero); Start-Sleep -Milliseconds 40
  [Win]::keybd_event($vk, 0, 2, [IntPtr]::Zero)
  if ($Ctrl) { [Win]::keybd_event(0x11, 0, 2, [IntPtr]::Zero) }
}
function Log($name) { Get-Content "$Out\$name-app.log" -Raw }

# --- GPU output --------------------------------------------------------------------------
Start-App "gpu" "$clips\pattern.mp4" @{}
Shot "gpu-01-playing"
Check (Moving) "gpu: picture moves"
$mpv = Get-Content "$Out\gpu-mpv.log" -Raw
Check ($mpv -match "VO: \[gpu-next\]") "gpu: mpv uses gpu-next"
# Mouse input and file drops go to the window found this way.
Check ([Win]::At(760, 480) -eq $script:hwnd) "gpu: the app window is hit on the video"
Move-To 0.5 0.6; Shot "gpu-02-controls-over-video"
Click 0.5 0.5; Start-Sleep 1; Shot "gpu-03-paused-by-click"
Check (-not (Moving)) "gpu: a click on the video pauses it"
Key 0x20; Start-Sleep 1
Check (Moving) "gpu: space key resumes"

[void][Win]::MoveWindow($script:hwnd, 40, 40, 1000, 640, $true); Start-Sleep 1; Shot "gpu-04-resized"
[void][Win]::MoveWindow($script:hwnd, 100, 60, 1320, 840, $true); Start-Sleep 1
Key 0x46; Start-Sleep 2; Move-To 0.5 0.6; Shot "gpu-05-fullscreen"
Key 0x46; Start-Sleep 2

Key 0x49; Start-Sleep 2; Shot "gpu-05b-info-sidebar"
Key 0x49; Start-Sleep 1

foreach ($i in 0..7) {
  [void][Win]::MoveWindow($script:hwnd, 100, 60, 1320 - 60 * $i, 840 - 40 * $i, $true); Start-Sleep -Milliseconds 30
  $bmp = Grab; $bmp.Save("$Out\gpu-05c-resizing-$i.jpg", [System.Drawing.Imaging.ImageFormat]::Jpeg); $bmp.Dispose()
}
[void][Win]::MoveWindow($script:hwnd, 100, 60, 1320, 840, $true)
[void][Win]::ShowWindow($script:hwnd, 6); Start-Sleep 2; Shot "gpu-05d-minimized"
[void][Win]::ShowWindow($script:hwnd, 9); Start-Sleep 2; Shot "gpu-05e-restored"
Check (Moving) "gpu: picture moves after minimizing and restoring"

Set-Clipboard "http://127.0.0.1:8123/bars.mp4"
Key 0x56 -Ctrl
foreach ($i in 0..11) { $bmp = Grab; $bmp.Save("$Out\gpu-06-switch-$('{0:d2}' -f $i).jpg", [System.Drawing.Imaging.ImageFormat]::Jpeg); $bmp.Dispose(); Start-Sleep -Milliseconds 40 }
Start-Sleep 3; Shot "gpu-07-second-video"

Key 0x47; Start-Sleep 2; Shot "gpu-08-left-player"
Key 0x47; Start-Sleep 2; Shot "gpu-09-back-in-player"

# Several loads in quick succession: only the last one may stay.
foreach ($clip in "pattern", "bars", "pattern") { Set-Clipboard "http://127.0.0.1:8123/$clip.mp4"; Key 0x56 -Ctrl; Start-Sleep -Milliseconds 80 }
Start-Sleep 4; Shot "gpu-10-after-quick-switches"
Check (Moving) "gpu: the last of several quick loads is shown"

# Rounded viewport. Needs relays, so this is only for looking at; saves nothing but the corners.
Key 0x47; Start-Sleep 1; Click 0.1135 0.065; Start-Sleep 6; Click 0.09 0.3; Start-Sleep 10
$r = [Win]::Bounds([Win]::FindWindowEx($script:hwnd, [IntPtr]::Zero, "Static", $null))
Say "shorts viewport: $($r.L),$($r.T) to $($r.R),$($r.B)"
$bmp = Grab; $corners = [System.Drawing.Bitmap]::new(640, 640); $g = [System.Drawing.Graphics]::FromImage($corners)
$g.InterpolationMode = "NearestNeighbor"
foreach ($c in @(($r.L - 15), ($r.T - 15), 0, 0), @(($r.R - 25), ($r.T - 15), 320, 0), @(($r.L - 15), ($r.B - 25), 0, 320), @(($r.R - 25), ($r.B - 25), 320, 320)) {
  $g.DrawImage($bmp, [System.Drawing.Rectangle]::new($c[2], $c[3], 312, 312), $c[0], $c[1], 40, 40, "Pixel")
}
$g.Dispose(); $corners.Save("$Out\gpu-11-shorts-corners.png"); $bmp.Dispose(); $corners.Dispose()
Stop-App "gpu"

# Closing in the middle of playback, too.
Start-App "close" "$clips\pattern.mp4" @{}
Stop-App "close"

# --- Fallbacks ---------------------------------------------------------------------------
Start-App "software" "$clips\pattern.mp4" @{ NOSTUBE_VIDEO_RENDERER = "software" }
Shot "software-01-playing"
Check (Moving) "software: picture moves"
Stop-App "software"

Start-App "nodcomp" "$clips\pattern.mp4" @{ GPUI_DISABLE_DIRECT_COMPOSITION = "1" }
Shot "nodcomp-01-playing"
Check (Moving) "nodcomp: picture moves"
Stop-App "nodcomp"

# mpv cannot open any GPU output: there is no Vulkan driver here.
Start-App "novo" "$clips\pattern.mp4" @{ NOSTUBE_MPV_GPU_CONTEXT = "winvk" }
Shot "novo-01-playing"
Check (Moving) "novo: picture moves"
Check ((Log "novo") -match "rendering in software") "novo: mpv fell back to software"
Stop-App "novo"

Stop-Process $server
if ($failures.Count) { throw "Failed: $($failures -join '; ')" }
