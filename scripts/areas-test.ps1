<#
The large map on nine real cores, apart from everything else: own ports (22xxx), own database
(mmo_test_areas on the development PostgreSQL), a random secret. The development backend may
run beside it and is not touched.

  scripts\areas-test.ps1 up      Build, create the database, start login, world, social, chat,
                                 keeper, gateway and core-a0 to core-a8. Logs in logs\areas-test.
  scripts\areas-test.ps1 check   bots check borders: walking and fighting between the cores.
                                 With -Name another check, for example trade.
  scripts\areas-test.ps1 down    Stop what `up` has started, and drop the database.

  -Release    Optimized programs (say it for up and for check).

A client can join in: mmo-client --login-url https://localhost:22443
#>
param(
    [Parameter(Mandatory = $true, Position = 0)][ValidateSet("up", "check", "down")][string]$Command,
    [switch]$Release,
    [string]$Name = "borders"
)

$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent $PSScriptRoot
Set-Location $Root

$Database = "mmo_test_areas"
$Logs = Join-Path $Root "logs\areas-test"
$Started = Join-Path $Logs "started.json"
$LoginUrl = "https://localhost:22443"

# A worktree has neither .env nor certs: those of the main checkout are used.
$Main = Split-Path -Parent (Resolve-Path (git rev-parse --git-common-dir)).Path
function Find-Beside([string]$Name) {
    foreach ($folder in $Root, $Main) {
        if (Test-Path (Join-Path $folder $Name)) { return Join-Path $folder $Name }
    }
    throw "$Name was not found in $Root or $Main (scripts\mmo.ps1 dev creates it)"
}

$Settings = @{}
foreach ($line in Get-Content (Find-Beside ".env")) {
    if ($line -match "^\s*([A-Za-z_][A-Za-z0-9_]*)=(.*)$") { $Settings[$Matches[1]] = $Matches[2].Trim() }
}
$Port = if ($Settings.POSTGRES_PORT) { $Settings.POSTGRES_PORT } else { "5432" }
$DatabaseUrl = "postgres://mmo:$($Settings.POSTGRES_PASSWORD)@127.0.0.1:$Port/$Database"
$Target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $Root "target" }
$Programs = Join-Path $Target $(if ($Release) { "release" } else { "debug" })

function Remove-Database {
    $container = docker ps --filter "publish=$Port" --format "{{.Names}}" | Select-Object -First 1
    if (-not $container) { throw "PostgreSQL does not run in Docker on port $Port" }
    docker exec $container psql -q -U mmo -d postgres -c "DROP DATABASE IF EXISTS $Database"
    if ($LASTEXITCODE -ne 0) { throw "could not drop the database $Database" }
}

# Only what `up` has started: a number alone could belong to another program by now.
function Stop-Started {
    if (-not (Test-Path $Started)) { return }
    foreach ($one in (Get-Content $Started -Raw | ConvertFrom-Json)) {
        $process = Get-Process -Id $one.Id -ErrorAction SilentlyContinue
        if ($process -and $process.StartTime.Ticks -eq [long]$one.Start) {
            Stop-Process -InputObject $process -Force
            $process.WaitForExit()
        }
    }
    Remove-Item $Started
}

function Start-Everything {
    $env:DATABASE_URL = $DatabaseUrl
    $bytes = New-Object byte[] 32
    [System.Security.Cryptography.RandomNumberGenerator]::Create().GetBytes($bytes)
    $env:INTERNAL_SECRET = [BitConverter]::ToString($bytes) -replace "-", ""
    $env:MMO_DATA_DIR = Join-Path $Root "data"
    $env:TLS_CERT_PATH = Find-Beside "certs\server.pem"
    $env:TLS_KEY_PATH = Find-Beside "certs\server.key"
    $env:LOGIN_HTTPS_ADDR = "127.0.0.1:22443"
    $env:PUBLIC_GATEWAY_ADDR = "localhost:22433"
    $env:GATEWAY_QUIC_ADDR = "127.0.0.1:22433"
    $env:GATEWAY_GRPC_ADDR = "127.0.0.1:22054"
    foreach ($service in @{ LOGIN = 22051; WORLD = 22052; SOCIAL = 22055; CHAT = 22056; KEEPER = 22057 }.GetEnumerator()) {
        Set-Item "env:$($service.Key)_GRPC_ADDR" "127.0.0.1:$($service.Value)"
        Set-Item "env:$($service.Key)_GRPC_URL" "http://127.0.0.1:$($service.Value)"
    }
    $env:LOGIN_RATE_PER_IP_PER_MINUTE = "100000"
    $env:LOGOUT_SECONDS = "1"

    & "$Programs\migrate.exe"
    if ($LASTEXITCODE -ne 0) { throw "migration failed" }

    $all = [System.Collections.ArrayList]@()
    $start = {
        param($name, $program)
        $process = Start-Process -FilePath "$Programs\$program.exe" -NoNewWindow -PassThru `
            -RedirectStandardOutput "$Logs\$name.log" -RedirectStandardError "$Logs\$name.err.log"
        $null = $all.Add([pscustomobject]@{ Name = $name; Id = $process.Id; Start = "$($process.StartTime.Ticks)" })
        # After each one, so that `down` finds them whatever happens next.
        ConvertTo-Json @($all) | Out-File $Started -Encoding utf8
    }
    foreach ($name in "login", "world", "social", "chat", "keeper") { & $start $name $name }
    $env:CORE_MAPS = "world"
    foreach ($area in 0..8) {
        $env:CORE_ID = "core-a$area"
        $env:CORE_AREA = "$area"
        $env:CORE_GRPC_ADDR = "127.0.0.1:$(22061 + $area)"
        $env:CORE_ADVERTISE_URL = "http://$env:CORE_GRPC_ADDR"
        & $start "core-a$area" "core"
    }
    & $start "gateway" "gateway"

    $limit = (Get-Date).AddMinutes(3)
    do {
        Start-Sleep -Seconds 1
        foreach ($one in $all) {
            if (-not (Get-Process -Id $one.Id -ErrorAction SilentlyContinue)) {
                throw "$($one.Name) has stopped; see $Logs\$($one.Name).log"
            }
        }
        $cores = 0..8 | Where-Object { Select-String -Quiet "core started" "$Logs\core-a$_.log" }
        if ((Get-Date) -gt $limit) { throw "only $(@($cores).Count) of 9 cores are up after three minutes" }
    } while (@($cores).Count -lt 9)
    # For the lines between them.
    Start-Sleep -Seconds 3
}

switch ($Command) {
    "up" {
        if (Test-Path $Started) { throw "it runs already, or was not stopped: scripts\areas-test.ps1 down" }
        $options = @("build", "-p", "migrate", "-p", "login-service", "-p", "world-service", "-p", "keeper-service", "-p", "core-service",
            "-p", "social-service", "-p", "chat-service", "-p", "gateway-service", "-p", "bots")
        if ($Release) { $options += "--release" }
        cargo @options
        if ($LASTEXITCODE -ne 0) { throw "build failed" }
        New-Item -ItemType Directory -Force $Logs | Out-Null
        Remove-Item "$Logs\*.log"
        Remove-Database
        try { Start-Everything }
        catch { Stop-Started; Remove-Database; throw }
        Write-Host "Nine cores are up. Login: $LoginUrl   Logs: $Logs"
    }
    "check" {
        if (-not (Test-Path $Started)) { throw "nothing runs: scripts\areas-test.ps1 up" }
        # The name ends in -test: bots only give things to players of a test backend.
        & "$Programs\bots.exe" check $Name --project areas-test --login-url $LoginUrl `
            --ca (Find-Beside "certs\ca.pem") --data (Join-Path $Root "data") --database-url $DatabaseUrl
        if ($LASTEXITCODE -ne 0) { throw "the check failed; logs in $Logs" }
    }
    "down" {
        Stop-Started
        Remove-Database
        Write-Host "Stopped, and the database $Database is gone. The logs stay in $Logs"
    }
}
