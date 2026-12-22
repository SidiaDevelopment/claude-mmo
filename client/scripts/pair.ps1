# Runs the two scripts of a pair side by side and returns 0 only if both work.
#   client\scripts\pair.ps1 -LoginUrl https://localhost:8443 [-Gateway host:port]
param(
    [string]$Exe = "target\debug\mmo-client.exe",
    [string]$LoginUrl = "https://localhost:8443",
    [string]$Gateway = "",
    [string]$Suffix = "",
    [string]$Out = "client/screenshots"
)
$ErrorActionPreference = "Stop"
$scripts = Split-Path -Parent $MyInvocation.MyCommand.Path
$walker = "PairWalker$Suffix"
$watcher = "PairWatcher$Suffix"
$common = @("--login-url", $LoginUrl, "--size", "900x640")
if ($Gateway) { $common += @("--gateway", $Gateway) }
$one = $common + @("--title", "Walker", "--position", "20,40", "--var", "me=$walker",
    "--var", "other=$watcher", "--var", "out=$Out", "--script", "$scripts\pair-walker.mmo")
$two = $common + @("--title", "Watcher", "--position", "940,40", "--var", "me=$watcher",
    "--var", "other=$walker", "--var", "out=$Out", "--script", "$scripts\pair-watcher.mmo")
$a = Start-Process $Exe -ArgumentList $one -NoNewWindow -PassThru
$b = Start-Process $Exe -ArgumentList $two -NoNewWindow -PassThru
# Without touching the handle, Windows PowerShell forgets the exit code.
$null = $a.Handle, $b.Handle
$a.WaitForExit(); $b.WaitForExit()
Write-Output "walker: exit $($a.ExitCode), watcher: exit $($b.ExitCode)"
if ($a.ExitCode -ne 0 -or $b.ExitCode -ne 0) { exit 1 }
