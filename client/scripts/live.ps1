# Plays live-a.mmo and live-b.mmo side by side; returns 0 only if both work.
#   client\scripts\live.ps1 -LoginUrl https://localhost:8443
param(
    [string]$Exe = "target\debug\mmo-client.exe",
    [string]$LoginUrl = "https://localhost:8443",
    [string]$Out = "screenshots/live"
)
$ErrorActionPreference = "Stop"
$scripts = Split-Path -Parent $MyInvocation.MyCommand.Path
$null = New-Item -ItemType Directory -Force $Out
$clients = foreach ($side in "a", "b") {
    $options = @("--login-url", $LoginUrl, "--title", "Live-$side", "--var", "out=$Out",
        "--script", "$scripts\live-$side.mmo")
    $client = Start-Process $Exe -ArgumentList $options -NoNewWindow -PassThru `
        -RedirectStandardOutput "$Out\$side.out.log" -RedirectStandardError "$Out\$side.err.log"
    # Without touching the handle, Windows PowerShell forgets the exit code.
    $null = $client.Handle
    $client
}
$clients | ForEach-Object { $_.WaitForExit() }
Write-Output "a: exit $($clients[0].ExitCode), b: exit $($clients[1].ExitCode)"
if ($clients | Where-Object ExitCode -ne 0) { exit 1 }
