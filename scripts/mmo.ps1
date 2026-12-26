<#
Backend control. Run from anywhere:  scripts\mmo.ps1 <command>

  up              Build and start the whole backend in Docker.
  down            Stop the backend. Data is kept.
  status          Show the state of every container.
  logs [service]  Follow the logs (all services, or one: login, gateway, world, core-1, core-2, social, chat, postgres).
  dev             Development mode: only PostgreSQL in Docker; prints how to run services natively.
  dev-run         Development mode: start PostgreSQL, apply the schema, run all services natively.
  backup          Save the database to backups\mmo-<time>.dump.
  restore <file>  Replace the database contents with a backup (asks first).
  reset-db        Delete ALL accounts, characters and items (asks first).
  cert [host..]   (Re)create the development certificate, optionally for extra host names or IPs.
  play            Start a game client.
  stories         Check data\stories: prints every problem as  file: node N: reason.
  maps            Check data\maps, all maps together, and find the ways of the townsfolk again
                  where they are out of date. With --check it only reports.
  check           Quick check, a few minutes, no Docker: everything compiles, lint, fast tests.
  check-full      Full diagnostic on the separate test backend (under an hour): failure
                  checks, 200 bots for 10 minutes, audit of every item and all gold.
  test-up         Start a second, separate backend for automated tests (own data, own ports).
  test-down       Stop the test backend and delete its data.
#>
param(
    [Parameter(Position = 0)][string]$Command = "help",
    [Parameter(Position = 1, ValueFromRemainingArguments = $true)][string[]]$Rest
)

$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent $PSScriptRoot
Set-Location $Root

function New-Secret([int]$Bytes = 24) {
    $buf = New-Object byte[] $Bytes
    [System.Security.Cryptography.RandomNumberGenerator]::Create().GetBytes($buf)
    return ([BitConverter]::ToString($buf) -replace "-", "").ToLower()
}

# Creates an env file with random secrets if it does not exist yet.
function Initialize-EnvFile([string]$Path, [hashtable]$Overrides) {
    if (Test-Path $Path) { return }
    $text = Get-Content ".env.example" -Raw
    $text = $text -replace "(?m)^POSTGRES_PASSWORD=.*$", "POSTGRES_PASSWORD=$(New-Secret)"
    $text = $text -replace "(?m)^INTERNAL_SECRET=.*$", "INTERNAL_SECRET=$(New-Secret 32)"
    foreach ($k in $Overrides.Keys) {
        $text = $text -replace "(?m)^$k=.*$", "$k=$($Overrides[$k])"
    }
    # No BOM: Docker Compose reads this file.
    [System.IO.File]::WriteAllText((Join-Path $Root $Path), $text, (New-Object System.Text.UTF8Encoding($false)))
    Write-Host "Created $Path with new random secrets."
}

function Read-EnvFile([string]$Path) {
    $map = @{}
    foreach ($line in Get-Content $Path) {
        if ($line -match "^\s*([A-Za-z_][A-Za-z0-9_]*)=(.*)$") { $map[$Matches[1]] = $Matches[2].Trim() }
    }
    return $map
}

function Initialize-Certs([string[]]$Hosts, [switch]$Force) {
    $have = (Test-Path "certs\ca.pem") -and (Test-Path "certs\server.pem") -and (Test-Path "certs\server.key")
    if ($have -and -not $Force) { return }
    $certArgs = @()
    if ($Force) { $certArgs += "--force" }
    if ($Hosts) { $certArgs += $Hosts }
    cargo run --quiet --release -p devcert -- @certArgs
    if ($LASTEXITCODE -ne 0) { throw "could not create the development certificate" }
}

function Invoke-Compose([string]$EnvFile, [string[]]$ComposeArgs) {
    docker compose --env-file $EnvFile @ComposeArgs
    if ($LASTEXITCODE -ne 0) { throw "docker compose $($ComposeArgs -join ' ') failed" }
}

function Confirm-Destructive([string]$What) {
    Write-Host ""
    Write-Host $What -ForegroundColor Yellow
    $answer = Read-Host "Type YES to continue"
    if ($answer -cne "YES") { Write-Host "Cancelled. Nothing was changed."; exit 1 }
}

$TestEnvOverrides = @{
    POSTGRES_PORT       = "55432"
    LOGIN_PORT          = "18443"
    GATEWAY_PORT        = "14433"
    PUBLIC_GATEWAY_ADDR = "localhost:14433"
    LOGIN_RATE_PER_IP_PER_MINUTE = "100000"
    LOGOUT_SECONDS      = "1"
}

switch ($Command) {
    "up" {
        Initialize-EnvFile ".env" @{}
        Initialize-Certs
        Invoke-Compose ".env" @("up", "-d", "--build", "--wait")
        Invoke-Compose ".env" @("ps")
        $e = Read-EnvFile ".env"
        Write-Host ""
        Write-Host "Backend is running. Login: https://localhost:$($e.LOGIN_PORT)   Gateway: $($e.PUBLIC_GATEWAY_ADDR) (UDP)"
    }
    "down" {
        # No -v: volumes (the database) are never removed here.
        Invoke-Compose ".env" @("down")
        Write-Host "Stopped. All data is kept."
    }
    "status" { Invoke-Compose ".env" @("ps", "-a") }
    "logs" {
        $logArgs = @("logs", "-f", "--tail", "200")
        if ($Rest) { $logArgs += $Rest }
        Invoke-Compose ".env" $logArgs
    }
    "dev" {
        Initialize-EnvFile ".env" @{}
        Initialize-Certs
        Invoke-Compose ".env" @("up", "-d", "--wait", "postgres")
        Write-Host "PostgreSQL is running in Docker. To run everything else natively:  scripts\mmo.ps1 dev-run"
    }
    "dev-run" {
        Initialize-EnvFile ".env" @{}
        Initialize-Certs
        # Stop containerised services so ports and core ids do not clash.
        Invoke-Compose ".env" @("stop", "gateway", "chat", "social", "core-1", "core-2", "world", "login")
        Invoke-Compose ".env" @("up", "-d", "--wait", "postgres")
        $e = Read-EnvFile ".env"
        $env:DATABASE_URL = "postgres://mmo:$($e.POSTGRES_PASSWORD)@127.0.0.1:$($e.POSTGRES_PORT)/mmo"
        $env:INTERNAL_SECRET = $e.INTERNAL_SECRET
        $env:PUBLIC_GATEWAY_ADDR = "localhost:$($e.GATEWAY_PORT)"
        $env:LOGIN_HTTPS_ADDR = "0.0.0.0:$($e.LOGIN_PORT)"
        $env:GATEWAY_QUIC_ADDR = "0.0.0.0:$($e.GATEWAY_PORT)"
        $env:MMO_DATA_DIR = Join-Path $Root "data"
        cargo build --release -p migrate -p login-service -p world-service -p core-service -p social-service -p chat-service -p gateway-service
        if ($LASTEXITCODE -ne 0) { throw "build failed" }
        & "target\release\migrate.exe"
        if ($LASTEXITCODE -ne 0) { throw "migration failed" }
        New-Item -ItemType Directory -Force "logs" | Out-Null
        $procs = @()
        # name, program, extra settings. Two cores host one map each, like in Docker.
        $plan = @(
            @("login", "login", @{}),
            @("world", "world", @{}),
            @("social", "social", @{}),
            @("chat", "chat", @{}),
            @("core-1", "core", @{ CORE_ID = "core-1"; CORE_MAPS = "town"; CORE_GRPC_ADDR = "127.0.0.1:50053"; CORE_ADVERTISE_URL = "http://127.0.0.1:50053" }),
            @("core-2", "core", @{ CORE_ID = "core-2"; CORE_MAPS = "meadow"; CORE_GRPC_ADDR = "127.0.0.1:50063"; CORE_ADVERTISE_URL = "http://127.0.0.1:50063" }),
            @("gateway", "gateway", @{})
        )
        foreach ($entry in $plan) {
            $name, $exe, $extra = $entry
            # A started process inherits the settings of this shell at that moment.
            foreach ($k in $extra.Keys) { Set-Item "env:$k" $extra[$k] }
            $procs += Start-Process -FilePath "target\release\$exe.exe" -NoNewWindow -PassThru `
                -RedirectStandardOutput "logs\$name.log" -RedirectStandardError "logs\$name.err.log"
            foreach ($k in $extra.Keys) { Remove-Item "env:$k" }
            Start-Sleep -Milliseconds 500
        }
        Write-Host "Services are running natively (logs in logs\). Press Ctrl+C to stop them."
        try { Wait-Process -Id ($procs | ForEach-Object { $_.Id }) }
        finally { $procs | Where-Object { -not $_.HasExited } | ForEach-Object { Stop-Process -Id $_.Id } }
    }
    "backup" {
        New-Item -ItemType Directory -Force "backups" | Out-Null
        $name = "mmo-" + (Get-Date -Format "yyyyMMdd-HHmmss") + ".dump"
        docker compose --env-file .env exec -T postgres pg_dump -U mmo -d mmo -Fc -f /tmp/backup.dump
        if ($LASTEXITCODE -ne 0) { throw "backup failed (is the backend running?)" }
        docker compose --env-file .env cp postgres:/tmp/backup.dump "backups/$name"
        if ($LASTEXITCODE -ne 0) { throw "could not copy the backup out of the container" }
        docker compose --env-file .env exec -T postgres rm -f /tmp/backup.dump
        Write-Host "Saved backups\$name"
    }
    "restore" {
        if (-not $Rest -or -not (Test-Path $Rest[0])) { throw "usage: scripts\mmo.ps1 restore <backup file>" }
        $file = $Rest[0]
        Confirm-Destructive "This replaces ALL current game data with the contents of $file."
        # Game services must not write while the data is replaced.
        Invoke-Compose ".env" @("stop", "gateway", "chat", "social", "core-1", "core-2", "world", "login")
        Invoke-Compose ".env" @("up", "-d", "--wait", "postgres")
        docker compose --env-file .env cp $file postgres:/tmp/restore.dump
        if ($LASTEXITCODE -ne 0) { throw "could not copy the backup into the container" }
        docker compose --env-file .env exec -T postgres pg_restore -U mmo -d mmo --clean --if-exists --no-owner --single-transaction /tmp/restore.dump
        if ($LASTEXITCODE -ne 0) { throw "restore failed; the database was left unchanged" }
        docker compose --env-file .env exec -T postgres rm -f /tmp/restore.dump
        Invoke-Compose ".env" @("up", "-d", "--wait")
        Write-Host "Restored $file and restarted the backend."
    }
    "reset-db" {
        Confirm-Destructive "This DELETES every account, character and item in the development database. A backup is saved first."
        & $PSCommandPath backup
        Invoke-Compose ".env" @("stop", "gateway", "chat", "social", "core-1", "core-2", "world", "login")
        docker compose --env-file .env exec -T postgres psql -U mmo -d postgres -v ON_ERROR_STOP=1 -c "DROP DATABASE IF EXISTS mmo WITH (FORCE)" -c "CREATE DATABASE mmo OWNER mmo"
        if ($LASTEXITCODE -ne 0) { throw "reset failed" }
        Invoke-Compose ".env" @("up", "-d", "--wait")
        Write-Host "Database reset. The backend is running with an empty database."
    }
    "cert" {
        Initialize-Certs -Hosts $Rest -Force
        Write-Host "Restart the backend (scripts\mmo.ps1 up) so login and gateway use the new certificate."
        Write-Host "Clients on other computers need the new certs\ca.pem."
    }
    "test-up" {
        Initialize-EnvFile ".env.test" $TestEnvOverrides
        Initialize-Certs
        $env:COMPOSE_PROJECT_NAME = "mmo-test"
        Invoke-Compose ".env.test" @("up", "-d", "--build", "--wait")
    }
    "test-down" {
        if (-not (Test-Path ".env.test")) { Write-Host "No test backend."; break }
        $env:COMPOSE_PROJECT_NAME = "mmo-test"
        # -v is safe here: this is the throwaway test project, never the real data.
        Invoke-Compose ".env.test" @("down", "-v")
    }
    "play" {
        # Starts one game client (build takes a few minutes the first time).
        cargo run --release -p client --bin mmo-client -- @Rest
    }
    "stories" {
        cargo run --quiet -p storycheck -- (Join-Path $Root "data")
        if ($LASTEXITCODE -ne 0) { throw "there are errors in data\stories" }
    }
    "maps" {
        cargo run --quiet -p maptool -- (Join-Path $Root "data") @Rest
        if ($LASTEXITCODE -ne 0) { throw "there are errors in data\maps" }
    }
    "check" {
        # Quick: nothing here needs Docker or a database.
        $sw = [System.Diagnostics.Stopwatch]::StartNew()
        cargo fmt --all -- --check
        if ($LASTEXITCODE -ne 0) { throw "formatting differs (run: cargo fmt --all)" }
        cargo clippy --workspace --all-targets -- -D warnings
        if ($LASTEXITCODE -ne 0) { throw "compile or lint errors" }
        cargo test -q -p protocol -p gamedata -p ids -p story -p rules -p collision -p netclient -p bots -p client
        if ($LASTEXITCODE -ne 0) { throw "tests failed" }
        cargo run --quiet -p maptool -- --check (Join-Path $Root "data")
        if ($LASTEXITCODE -ne 0) { throw "errors in data\maps, or ways out of date (run: scripts\mmo.ps1 maps)" }
        Write-Host ("Quick check passed in {0:n0} s. For the full diagnostic: scripts\mmo.ps1 check-full" -f $sw.Elapsed.TotalSeconds)
    }
    "check-full" {
        # Full: every automated check against the separate test backend.
        & $PSCommandPath test-up
        cargo run --release -p bots -- suite --test --bots 200 --minutes 10
        if ($LASTEXITCODE -ne 0) { throw "checks failed" }
    }
    default { (Get-Content $PSCommandPath -Raw) -match "(?s)<#(.*?)#>" | Out-Null; Write-Host $Matches[1] }
}
