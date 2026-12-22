# Sends real window messages (mouse, keyboard) to a running client window, to
# check the way from the operating system through the engine into the game.
# Does not move the user's mouse, except with -RealDrag: that takes focus and
# mouse for about one second, and only if nobody has used the computer for a
# minute.
param(
    [string]$Exe = "target\debug\mmo-client.exe",
    [string]$LoginUrl = "https://localhost:8443",
    [string]$Suffix = "",
    [switch]$RealDrag
)
$ErrorActionPreference = "Stop"
Add-Type @"
using System;
using System.Runtime.InteropServices;
public static class Os {
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindow(string c, string t);
    [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] public static extern bool GetCursorPos(out POINT p);
    [DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr h, ref POINT p);
    [DllImport("user32.dll")] public static extern void mouse_event(uint f, int x, int y, uint d, UIntPtr e);
    [DllImport("user32.dll")] static extern bool GetLastInputInfo(ref LASTINPUT i);
    [StructLayout(LayoutKind.Sequential)] public struct POINT { public int X, Y; }
    [StructLayout(LayoutKind.Sequential)] struct LASTINPUT { public uint size, time; }
    // In one go: Windows notices within a moment that the real mouse is
    // elsewhere and tells the window that the pointer has left it.
    public static void Press(IntPtr h, int x, int y) {
        PostMessage(h, 0x200, IntPtr.Zero, (IntPtr)((y << 16) | (x + 1)));
        PostMessage(h, 0x200, IntPtr.Zero, (IntPtr)((y << 16) | x));
        PostMessage(h, 0x201, (IntPtr)1, (IntPtr)((y << 16) | x));
    }
    public static void Release(IntPtr h, int x, int y) {
        PostMessage(h, 0x200, (IntPtr)1, (IntPtr)((y << 16) | (x + 1)));
        PostMessage(h, 0x200, (IntPtr)1, (IntPtr)((y << 16) | x));
        PostMessage(h, 0x202, IntPtr.Zero, (IntPtr)((y << 16) | x));
    }
    public static uint IdleMs() {
        var i = new LASTINPUT(); i.size = 8; GetLastInputInfo(ref i);
        return (uint)Environment.TickCount - i.time;
    }
}
"@
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
# Shown, because Windows sends real input only to a window that is there.
$common = @("--login-url", $LoginUrl, "--size", "900x640", "--show")
$dummy = Start-Process $Exe -NoNewWindow -PassThru -ArgumentList ($common + @(
    "--title", "Dummy", "--position", "940,40", "--var", "me=OsDummy$Suffix", "--script", "$here\os-input-dummy.mmo"))
$game = Start-Process $Exe -NoNewWindow -PassThru -ArgumentList ($common + @(
    "--title", "OsInput", "--position", "20,40", "--var", "me=OsInput$Suffix", "--var", "other=OsDummy$Suffix",
    "--script", "$here\os-input.mmo"))
$null = $dummy.Handle, $game.Handle
try {
    Start-Sleep 9
    $w = [Os]::FindWindow([NullString]::Value, "OsInput")
    if ($w -eq [IntPtr]::Zero) { throw "no window" }
    function Send-Click([int]$x, [int]$y) {
        [Os]::Press($w, $x, $y); [Os]::Release($w, $x, $y)
    }
    function Send-Key([int]$vk, [int]$scan, [int]$ms) {
        [void][Os]::PostMessage($w, 0x100, [IntPtr]$vk, [IntPtr](1 -bor ($scan -shl 16)))
        Start-Sleep -Milliseconds $ms
        [void][Os]::PostMessage($w, 0x101, [IntPtr]$vk, [IntPtr](0xC0000001L -bor ($scan -shl 16)))
    }
    Send-Click 450 238                 # the other player
    Start-Sleep 3
    Send-Key 0x57 0x11 400             # W
    Start-Sleep -Milliseconds 300
    Send-Click 549 595                 # the Inventory button
    Start-Sleep 4
    Send-Key 0x1B 0x01 60              # Esc closes the inventory
    Start-Sleep -Milliseconds 300
    Send-Key 0x1B 0x01 60              # Esc clears the target
    if ($RealDrag) {
        if ([Os]::IdleMs() -lt 60000) {
            Write-Output "real drag skipped: the computer is in use"
        } else {
            $before = [Os]::GetForegroundWindow()
            $old = New-Object Os+POINT; [void][Os]::GetCursorPos([ref]$old)
            $p = New-Object Os+POINT; $p.X = 450; $p.Y = 450; [void][Os]::ClientToScreen($w, [ref]$p)
            [void][Os]::SetForegroundWindow($w)
            [void][Os]::SetCursorPos($p.X, $p.Y)
            Start-Sleep -Milliseconds 150
            if ([Os]::GetForegroundWindow() -ne $w) {
                Write-Output "real drag skipped: Windows did not give the focus"
            } else {
                [Os]::mouse_event(8, 0, 0, 0, [UIntPtr]::Zero)
                Start-Sleep -Milliseconds 100
                1..15 | ForEach-Object { [Os]::mouse_event(1, 20, 0, 0, [UIntPtr]::Zero); Start-Sleep -Milliseconds 15 }
                [Os]::mouse_event(16, 0, 0, 0, [UIntPtr]::Zero)
                Write-Output "real drag done"
            }
            [void][Os]::SetCursorPos($old.X, $old.Y)
            [void][Os]::SetForegroundWindow($before)
        }
    }
    $game.WaitForExit()
    Write-Output "os-input: exit $($game.ExitCode)"
    if ($game.ExitCode -ne 0) { exit 1 }
} finally {
    if (-not $game.HasExited) { $game.Kill() }
    if (-not $dummy.HasExited) { $dummy.Kill() }
}
