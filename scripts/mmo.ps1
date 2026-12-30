<#
Backend control. Run from anywhere:  scripts\mmo.ps1 <command>

  up              Build and start the whole backend in Docker.
  down            Stop the backend. Data is kept.
  status          Show the state of every container, and which area cores of dev are up.
  logs [service]  Follow the logs (all services, or one: login, gateway, world, core-a0 to core-a8, social, chat, postgres).
  dev             Development mode: start PostgreSQL, apply the schema, run all services natively:
                  the map "world" on nine cores, core-a0 to core-a8, one for each area
                  (ports 50061 to 50069, logs\core-a0.log to logs\core-a8.log). "dev-run" is the same.
                  With --background they run without a window and this command returns;
                  "stop" ends them.
  stop            Stop the services that "dev --background" started. Data is kept.
  db              Only PostgreSQL in Docker, nothing else.
  backup          Save the database to backups\mmo-<time>.dump.
  restore <file>  Replace the database contents with a backup (asks first).
  reset-db        Delete ALL accounts, characters and items (asks first).
  cert [host..]   (Re)create the development certificate, optionally for extra host names or IPs.
  play            Start a game client.
  stories         Check data\stories: prints every problem as  file: node N: reason.
  maps            Check data\maps, all maps together, and find the ways of the townsfolk again
                  where they are out of date. With --check it only reports.
  release <name>  Build, pack, try and sign the next release into releases\ (channel "next").
                  --notes <file>: what is new. --allow-changes: also with uncommitted changes.
                  For players set MMO_LOGIN_URL and MMO_DOWNLOAD_URL first; else it is for this PC.
  try-release     Hand out releases\ on this PC and open the launcher for the channel "next".
  publish         Give the release on "next" to the players. --to <folder>: and copy what is
                  new to the folder of a web server.
  server <what>   The server for players: setup, update, status, logs, backup, fetch-backups,
                  restore. See deploy\README.md.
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

# Runs a program and stops if it fails.
function Invoke-Checked([string]$What, [string]$Program, [string[]]$ProgramArgs) {
    & $Program @ProgramArgs
    if ($LASTEXITCODE -ne 0) { throw "$What failed" }
}

# The same for a program with a window of its own, which PowerShell does not wait for.
function Invoke-Client([string]$What, [string]$Program, [string]$Folder, [string[]]$ProgramArgs) {
    $quoted = $ProgramArgs | ForEach-Object { '"' + $_ + '"' }
    $p = Start-Process -FilePath $Program -ArgumentList $quoted -WorkingDirectory $Folder -NoNewWindow -PassThru
    $null = $p.Handle # Without this the exit code is not kept.
    $p.WaitForExit()
    if ($p.ExitCode -ne 0) { throw "$What failed (exit code $($p.ExitCode))" }
}

# The cores of dev-run: one for each area of the map "world".
$AreaCores = 0..8 | ForEach-Object { [pscustomobject]@{ Area = $_; Name = "core-a$_"; Address = "127.0.0.1:$(50061 + $_)" } }

# The services that "dev --background" started, by process id.
$NativePids = "logs\dev.pids"

# Stops what "dev --background" started. Only programs of this folder's build
# are stopped, in case a process id has been given to something else since.
function Stop-NativeServices {
    if (-not (Test-Path $NativePids)) { return $false }
    $ours = (Join-Path $Root "target\release") + "\*"
    $stopped = $false
    foreach ($id in Get-Content $NativePids) {
        $p = Get-Process -Id $id -ErrorAction SilentlyContinue
        if ($p -and $p.Path -like $ours) { Stop-Process -Id $p.Id -Force; $stopped = $true }
    }
    Remove-Item $NativePids
    return $stopped
}

# Asks every area core whether it is healthy. One line, in the order of the areas.
function Get-AreaCoreStatus {
    $program = Join-Path $Root "target\release\core.exe"
    if (-not (Test-Path $program)) { return "Cores: not built yet" }
    $before = $env:CORE_GRPC_ADDR
    $up = @(); $down = @()
    try {
        foreach ($core in $AreaCores) {
            # A port that nobody listens on is found out at once, the health check takes seconds.
            $listening = Get-NetTCPConnection -State Listen -LocalPort ([int]$core.Address.Split(":")[1]) -ErrorAction SilentlyContinue
            $healthy = $false
            if ($listening) {
                $env:CORE_GRPC_ADDR = $core.Address
                & $program healthcheck
                $healthy = $LASTEXITCODE -eq 0
            }
            if ($healthy) { $up += $core.Name } else { $down += $core.Name }
        }
    }
    finally { $env:CORE_GRPC_ADDR = $before }
    $line = "Cores: $($up.Count) of $($AreaCores.Count) up"
    if ($down) { $line += "   DOWN: $($down -join ', ')" }
    return $line
}

# What releases are signed and packed with. Outside the repository on purpose.
$ReleaseKeys = if ($env:MMO_RELEASE_KEYS) { $env:MMO_RELEASE_KEYS } else { Join-Path $HOME ".mmo-release" }
$ReleaseTarget = Join-Path $Root "target-release"
$ReleaseBin = Join-Path $ReleaseTarget "release"
$Releases = Join-Path $Root "releases"
# The server for players, once "server setup" has been run: its name, and how SSH reaches it.
$ServerKeys = Join-Path $ReleaseKeys "server"
$Server = if (Test-Path "$ServerKeys\server.json") { Get-Content "$ServerKeys\server.json" -Raw | ConvertFrom-Json }
# Where the client and the servers must have the same version.
$SharedPaths = "data", "crates/protocol", "crates/gamedata", "crates/story", "crates/rules", "crates/collision", "crates/worldclock"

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
    "status" {
        Invoke-Compose ".env" @("ps", "-a")
        Write-Host (Get-AreaCoreStatus)
    }
    "logs" {
        $logArgs = @("logs", "-f", "--tail", "200")
        if ($Rest) { $logArgs += $Rest }
        Invoke-Compose ".env" $logArgs
    }
    "db" {
        Initialize-EnvFile ".env" @{}
        Initialize-Certs
        Invoke-Compose ".env" @("up", "-d", "--wait", "postgres")
        Write-Host "PostgreSQL is running in Docker. To run everything else natively:  scripts\mmo.ps1 dev"
    }
    # "dev-run" is the old name; "dev run" with a space lands here too.
    { $_ -in "dev", "dev-run" } {
        Initialize-EnvFile ".env" @{}
        Initialize-Certs
        # Stop containerised services so ports and core ids do not clash.
        Invoke-Compose ".env" (@("stop", "gateway", "chat", "social") + $AreaCores.Name + @("keeper", "world", "login"))
        Invoke-Compose ".env" @("up", "-d", "--wait", "postgres")
        $e = Read-EnvFile ".env"
        $env:DATABASE_URL = "postgres://mmo:$($e.POSTGRES_PASSWORD)@127.0.0.1:$($e.POSTGRES_PORT)/mmo"
        $env:INTERNAL_SECRET = $e.INTERNAL_SECRET
        $env:PUBLIC_GATEWAY_ADDR = "localhost:$($e.GATEWAY_PORT)"
        $env:LOGIN_HTTPS_ADDR = "0.0.0.0:$($e.LOGIN_PORT)"
        $env:GATEWAY_QUIC_ADDR = "0.0.0.0:$($e.GATEWAY_PORT)"
        $env:MMO_DATA_DIR = Join-Path $Root "data"
        cargo build --release -p migrate -p login-service -p world-service -p keeper-service -p core-service -p social-service -p chat-service -p gateway-service
        if ($LASTEXITCODE -ne 0) { throw "build failed" }
        & "target\release\migrate.exe"
        if ($LASTEXITCODE -ne 0) { throw "migration failed" }
        New-Item -ItemType Directory -Force "logs" | Out-Null
        # In the background the services get no window and outlive this one.
        $background = [bool]($Rest | Where-Object { $_ -in "--background", "-b", "bg", "background" })
        Stop-NativeServices | Out-Null
        $procs = @()
        # name, program, extra settings.
        $plan = @(
            @("login", "login", @{}),
            @("world", "world", @{}),
            @("social", "social", @{}),
            @("chat", "chat", @{}),
            # The only one that writes items and gold. The cores wait for it.
            @("keeper", "keeper", @{ KEEPER_GRPC_ADDR = "127.0.0.1:50057" })
        )
        # One map, and a core for each of its areas.
        foreach ($core in $AreaCores) {
            $plan += , @($core.Name, "core", @{
                    CORE_ID = $core.Name; CORE_MAPS = "world"; CORE_AREA = "$($core.Area)"
                    CORE_GRPC_ADDR = $core.Address; CORE_ADVERTISE_URL = "http://$($core.Address)"
                })
        }
        $plan += , @("gateway", "gateway", @{})
        foreach ($entry in $plan) {
            $name, $exe, $extra = $entry
            # A started process inherits the settings of this shell at that moment.
            foreach ($k in $extra.Keys) { Set-Item "env:$k" $extra[$k] }
            $how = if ($background) { @{ WindowStyle = "Hidden" } } else { @{ NoNewWindow = $true } }
            $procs += Start-Process -FilePath "target\release\$exe.exe" -PassThru @how `
                -RedirectStandardOutput "logs\$name.log" -RedirectStandardError "logs\$name.err.log"
            foreach ($k in $extra.Keys) { Remove-Item "env:$k" }
            # The cores do not need each other to start.
            if ($exe -ne "core") { Start-Sleep -Milliseconds 500 }
        }
        if ($background) {
            ($procs | ForEach-Object { $_.Id }) | Set-Content $NativePids
            Write-Host "Starting in the background (logs in logs\). Stop them with:  scripts\mmo.ps1 stop"
            $line = ""
            foreach ($try in 1..30) {
                Start-Sleep -Seconds 2
                $line = Get-AreaCoreStatus
                if ($line -notmatch "DOWN") { break }
            }
            Write-Host "$(Get-Date -Format HH:mm:ss)  $line"
            return
        }
        Write-Host "Services are running natively (logs in logs\). Press Ctrl+C to stop them."
        try {
            # Says which cores are up whenever that changes.
            $shown = ""
            while ($procs | Where-Object { -not $_.HasExited }) {
                $line = Get-AreaCoreStatus
                if ($line -ne $shown) { Write-Host "$(Get-Date -Format HH:mm:ss)  $line"; $shown = $line }
                Start-Sleep -Seconds 3
            }
        }
        finally { $procs | Where-Object { -not $_.HasExited } | ForEach-Object { Stop-Process -Id $_.Id } }
    }
    "stop" {
        if (Stop-NativeServices) { Write-Host "The background services are stopped. The database keeps running and keeps its data." }
        else { Write-Host "No background services were running." }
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
        Invoke-Compose ".env" (@("stop", "gateway", "chat", "social") + $AreaCores.Name + @("keeper", "world", "login"))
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
        Invoke-Compose ".env" (@("stop", "gateway", "chat", "social") + $AreaCores.Name + @("keeper", "world", "login"))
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
    "release" {
        $name = $null; $notes = $null; $allowChanges = $false
        for ($i = 0; $i -lt $Rest.Count; $i++) {
            switch ($Rest[$i]) {
                "--notes" { $i++; $notes = (Resolve-Path $Rest[$i]).Path }
                "--allow-changes" { $allowChanges = $true }
                default { $name = $Rest[$i] }
            }
        }
        if (-not $name) { throw "usage: scripts\mmo.ps1 release <name> [--notes <file>] [--allow-changes]" }
        if (-not $allowChanges -and (git status --porcelain)) { throw "there are uncommitted changes; commit them, or use --allow-changes to try something" }
        $before = @{}
        $names = "MMO_BUNDLE_KEY", "MMO_RELEASE_KEY", "MMO_LOGIN_URL", "MMO_DOWNLOAD_URL", "MMO_SILENT", "CARGO_TARGET_DIR", "RUSTFLAGS"
        foreach ($k in $names) { $before[$k] = [Environment]::GetEnvironmentVariable($k) }
        $stage = Join-Path ([System.IO.Path]::GetTempPath()) "mmo-release-stage"
        try {
            if (-not $env:MMO_LOGIN_URL) { $env:MMO_LOGIN_URL = if ($Server) { "https://$($Server.name):8443" } else { "https://localhost:8443" } }
            if (-not $env:MMO_DOWNLOAD_URL) { $env:MMO_DOWNLOAD_URL = if ($Server) { "https://$($Server.name)" } else { "http://127.0.0.1:8090" } }
            # The game trusts one certificate authority: that of the server it is for.
            $ca = if ($Server -and ([Uri]$env:MMO_LOGIN_URL).Host -eq $Server.name) { "$ServerKeys\ca.pem" } else { "certs\ca.pem" }
            if (-not (Test-Path $ca)) { throw "$ca is missing: the game would trust no server (scripts\mmo.ps1 cert)" }
            # Microsoft's C++ files become part of the programs: not every PC has them.
            $env:RUSTFLAGS = "-C target-feature=+crt-static"
            $env:MMO_SILENT = "1"
            # A folder of its own: these programs have other keys and addresses built in.
            $env:CARGO_TARGET_DIR = $ReleaseTarget
            $signing = Join-Path $ReleaseKeys "signing.key"
            $bundleKey = Join-Path $ReleaseKeys "bundle.key"
            New-Item -ItemType Directory -Force $ReleaseKeys | Out-Null
            if (-not (Test-Path $bundleKey)) { [System.IO.File]::WriteAllText($bundleKey, (New-Secret 32)) }
            $newKey = -not (Test-Path $signing)
            $env:MMO_BUNDLE_KEY = ([System.IO.File]::ReadAllText($bundleKey)).Trim()

            Invoke-Checked "building the release tool" cargo @("build", "--release", "-p", "release")
            $tool = Join-Path $ReleaseBin "mmo-release.exe"
            $env:MMO_RELEASE_KEY = & $tool key $signing --create
            if ($LASTEXITCODE -ne 0) { throw "no signing key" }
            if ($newKey) {
                Write-Host "New keys in $ReleaseKeys. Keep a copy in a safe place: without signing.key no launcher takes an update from you again." -ForegroundColor Yellow
            }
            Invoke-Checked "building" cargo @("build", "--release", "-p", "client", "-p", "bundle", "-p", "launcher")
            foreach ($program in "mmo-client.exe", "mmo-launcher.exe") {
                $text = [System.Text.Encoding]::ASCII.GetString([System.IO.File]::ReadAllBytes((Join-Path $ReleaseBin $program)))
                if ($text -match "(?i)(vcruntime|msvcp)\d+\.dll") { throw "$program needs $($Matches[0]), which players may not have" }
            }

            # What the game prepares from its assets: only what is used is packed.
            Remove-Item ".import\sources.txt" -ErrorAction SilentlyContinue
            $client = Join-Path $ReleaseBin "mmo-client.exe"
            $pictures = Join-Path $ReleaseTarget "pictures"
            foreach ($script in "maps", "showcase") {
                Write-Host "Running through the game: $script"
                Invoke-Client "the script $script" $client $Root @("--showcase", "--script", "client\scripts\$script.mmo", "--var", "out=$pictures\$script")
            }

            # Outside the repository, where the game would find assets and data as folders.
            if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
            New-Item -ItemType Directory -Force "$stage\certs" | Out-Null
            Invoke-Checked "packing" (Join-Path $ReleaseBin "mmo-bundle.exe") @("pack", "assets", "$stage\bundles", "--with", "import=.import", "--with", "data=data")
            Copy-Item $client $stage
            Copy-Item $ca "$stage\certs"
            $packed = @(Get-ChildItem -Recurse -File $stage).Count
            Write-Host "Trying the packed game"
            Invoke-Client "the packed game" "$stage\mmo-client.exe" $stage @("--showcase", "--script", "$Root\client\scripts\maps.mmo", "--var", "out=$pictures\packed")
            if (@(Get-ChildItem -Recurse -File $stage).Count -ne $packed) { throw "the game wrote files into its own folder: $stage" }

            $makeArgs = @("make", $stage, $Releases, "--key", $signing, "--name", $name, "--launcher", (Join-Path $ReleaseBin "mmo-launcher.exe"))
            if ($notes) { $makeArgs += @("--notes", $notes) }
            Invoke-Checked "making the release" $tool $makeArgs
            # For publish: what is built for this PC only is not for players.
            [System.IO.File]::WriteAllText((Join-Path $Releases "addresses.txt"), "$($env:MMO_LOGIN_URL)`n$($env:MMO_DOWNLOAD_URL)`n")
            # For "server update": does what it brings to the server belong to this game?
            $commit = if (git status --porcelain -- $SharedPaths) { "changed" } else { git rev-parse HEAD }
            [System.IO.File]::WriteAllText((Join-Path $Releases "commit.txt"), $commit)
            Copy-Item (Join-Path $ReleaseBin "mmo-launcher.exe") $Releases
            Write-Host "Login server: $($env:MMO_LOGIN_URL)   Download server: $($env:MMO_DOWNLOAD_URL)"
            Write-Host "Try it:  scripts\mmo.ps1 try-release    Then:  scripts\mmo.ps1 publish"
        }
        finally {
            foreach ($k in $names) { [Environment]::SetEnvironmentVariable($k, $before[$k]) }
            if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
        }
    }
    "try-release" {
        $tool = Join-Path $ReleaseBin "mmo-release.exe"
        if (-not (Test-Path "releases\next.release")) { throw "there is no release yet (scripts\mmo.ps1 release <name>)" }
        $server = Start-Process -FilePath $tool -ArgumentList @("serve", "`"$Releases`"") -NoNewWindow -PassThru
        try {
            Start-Sleep -Milliseconds 500
            # Not below the repository: the game would find its assets there.
            $p = Start-Process -FilePath "releases\mmo-launcher.exe" -PassThru -ArgumentList @("--channel", "next", "--url", "http://127.0.0.1:8090", "--folder", "`"$env:LOCALAPPDATA\MMO-try`"")
            $p.WaitForExit()
        }
        finally { if (-not $server.HasExited) { Stop-Process -Id $server.Id } }
    }
    "publish" {
        $publishArgs = @("publish", $Releases, "--key", (Join-Path $ReleaseKeys "signing.key"))
        if ($Rest) {
            if ($Rest.Count -ne 2 -or $Rest[0] -ne "--to") { throw "usage: scripts\mmo.ps1 publish [--to <folder>]" }
            if ((Get-Content "releases\addresses.txt" -Raw) -match "localhost|127\.0\.0\.1") {
                throw "this release only works on this PC: set MMO_LOGIN_URL and MMO_DOWNLOAD_URL and make it again"
            }
            $publishArgs += $Rest
        }
        Invoke-Checked "publishing" (Join-Path $ReleaseBin "mmo-release.exe") $publishArgs
    }
    "server" {
        . "$PSScriptRoot\server.ps1"
        Invoke-ServerCommand $Rest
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
