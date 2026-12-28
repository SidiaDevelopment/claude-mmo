# The server for players, from this PC over SSH. Loaded by mmo.ps1, whose
# variables and functions it uses. What runs on the server is deploy\server.sh.

# ssh and scp; MMO_SSH_CONFIG names another configuration file, for tests.
$SshOptions = if ($env:MMO_SSH_CONFIG) { @("-F", $env:MMO_SSH_CONFIG) } else { @() }

function Invoke-Ssh([string]$Remote, [switch]$MayAsk) {
    $options = $SshOptions
    # No password prompt in the middle of an update.
    if (-not $MayAsk) { $options += @("-o", "BatchMode=yes") }
    ssh @options $Server.ssh $Remote
    if ($LASTEXITCODE -ne 0) { throw "the server reported a problem (ssh exit code $LASTEXITCODE)" }
}

function Send-ToServer([string[]]$Files, [string]$To) {
    scp @SshOptions -o BatchMode=yes -C -q -r @Files "$($Server.ssh):$To"
    if ($LASTEXITCODE -ne 0) { throw "could not upload $Files" }
}

function Initialize-Server([string]$Name, [string]$Ssh) {
    if ($Name -notmatch "^[a-z0-9]([a-z0-9.-]*[a-z0-9])?$") { throw "'$Name' is not a name like play.example.com" }
    if ($Server -and $Server.name -ne $Name) {
        throw "this PC is set up for $($Server.name). The name is built into the game and the launcher; to really change it, move $ServerKeys away first"
    }
    $script:Server = [pscustomobject]@{ name = $Name; ssh = $Ssh }

    Write-Host "Looking at the server"
    Invoke-Ssh "true" -MayAsk
    $facts = Invoke-Ssh "uname -m; docker info >/dev/null 2>&1 && docker compose version --short || echo no-docker"
    if ($facts[0] -ne "x86_64") { throw "the server has a $($facts[0]) processor; the programs are built for x86_64" }
    if ($facts[1] -eq "no-docker") {
        throw "Docker with Compose is missing on the server, or $Ssh may not use it. See deploy\README.md, 'Preparing the server'"
    }

    # Something else on these ports would stop the first update half way.
    $taken = @(Invoke-Ssh "docker ps -q --filter label=com.docker.compose.project=mmo | grep -q . || ss -lntuH | awk '{print `$1, `$5}'" |
        Where-Object { $_ -match "^tcp .*:(80|443|8443)$|^udp .*:4433$" } | Sort-Object -Unique)
    if ($taken) { throw "other programs on the server already use ports the game needs: $($taken -join ', ')" }

    New-Item -ItemType Directory -Force $ServerKeys | Out-Null
    if (-not (Test-Path "$ServerKeys\server.key")) {
        Invoke-Checked "making the certificate" cargo @("run", "--quiet", "--release", "-p", "devcert", "--", "--out", $ServerKeys, $Name)
    }
    [System.IO.File]::WriteAllText("$ServerKeys\server.json", ($Server | ConvertTo-Json))

    Invoke-Ssh "mkdir -p mmo/certs && chmod 700 mmo"
    Send-ToServer @("$ServerKeys\server.pem", "$ServerKeys\server.key") "mmo/certs/"
    Send-ToServer @("deploy\server.sh") "mmo/"
    Invoke-Ssh "bash mmo/server.sh first $Name"

    if (-not (Resolve-DnsName $Name -ErrorAction SilentlyContinue)) {
        Write-Host "$Name does not lead anywhere yet: point it at the server's address where you manage the domain." -ForegroundColor Yellow
    }
    Write-Host "The server is prepared. A copy of $ReleaseKeys belongs in a safe place."
    Write-Host "Next:  scripts\mmo.ps1 release 0.1    then:  scripts\mmo.ps1 server update"
}

# Throws unless releases\ holds a game that fits what would go to the server.
function Assert-ReleaseFits([bool]$AllowChanges) {
    if (-not (Test-Path "releases\next.release")) { throw "there is no release yet (scripts\mmo.ps1 release <name>)" }
    foreach ($address in Get-Content "releases\addresses.txt") {
        if ($address -and ([Uri]$address).Host -ne $Server.name) {
            throw "this release is for $address, not for $($Server.name). Make it again"
        }
    }
    if ($AllowChanges) { return }
    if (git status --porcelain) { throw "there are uncommitted changes; commit them, or use --allow-changes to try something" }
    $made = Get-Content "releases\commit.txt" -Raw
    $differs = $made -eq "changed"
    if (-not $differs) {
        git diff --quiet $made HEAD -- $SharedPaths
        $differs = $LASTEXITCODE -ne 0
    }
    if ($differs) { throw "the game data or the protocol differ from those in the release. Make a new release first" }
}

function Update-Server([bool]$AllowChanges) {
    Assert-ReleaseFits $AllowChanges
    $version = (Get-Date -Format "yyyyMMdd-HHmmss") + "-" + (git rev-parse --short HEAD)
    $archive = Join-Path ([System.IO.Path]::GetTempPath()) "mmo-$version.tar"
    $names = "IMAGE_TAG", "POSTGRES_PASSWORD", "INTERNAL_SECRET", "BUILD_CONTEXT", "COMPOSE_FILE"
    $before = @{}
    foreach ($k in $names) { $before[$k] = [Environment]::GetEnvironmentVariable($k) }
    $images = "login", "gateway", "world", "core", "social", "chat", "migrate" | ForEach-Object { "mmo/${_}:$version" }
    try {
        Write-Host "Building the servers ($version)"
        $env:IMAGE_TAG = $version
        # Compose wants values; none of them gets into an image.
        $env:POSTGRES_PASSWORD = "unused"; $env:INTERNAL_SECRET = "unused"
        $env:BUILD_CONTEXT = "."; $env:COMPOSE_FILE = "compose.yaml"
        Invoke-Checked "building the servers" docker @("compose", "build", "--quiet")
        Invoke-Checked "packing the servers" docker (@("save", "-o", $archive) + $images)

        Write-Host "Uploading the servers"
        $folder = "mmo/versions/$version"
        Invoke-Ssh "mkdir -p $folder mmo/incoming && rm -f mmo/incoming/*.tar"
        Send-ToServer @("data", "compose.yaml", "deploy\compose.server.yaml", "deploy\Caddyfile", "deploy\backup.sh") "$folder/"
        Send-ToServer @($archive) "mmo/incoming/$version.tar"
        Send-ToServer @("deploy\server.sh") "mmo/"

        $tool = Join-Path $ReleaseBin "mmo-release.exe"
        $signing = Join-Path $ReleaseKeys "signing.key"
        Invoke-Checked "publishing" $tool @("publish", $Releases, "--key", $signing)
        $packs = & $tool packs $Releases --key $signing
        if ($LASTEXITCODE -ne 0) { throw "cannot read the release" }
        # Whole ones only: an upload that broke off is still in incoming.
        $there = @(Invoke-Ssh "ls mmo/downloads/packs")
        foreach ($pack in $packs | Where-Object { $there -notcontains $_ }) {
            $file = "$Releases\packs\$pack"
            Write-Host ("Uploading the game: {0:n1} MB" -f ((Get-Item $file).Length / 1MB))
            Send-ToServer @($file) "mmo/incoming/pack"
            Invoke-Ssh "mv mmo/incoming/pack mmo/downloads/packs/$pack"
        }
        Send-ToServer @("$Releases\mmo-launcher.exe", "deploy\index.html") "mmo/downloads/"
        # Launchers see it once the new servers run; server.sh puts it in place.
        Send-ToServer @("$Releases\stable.release") "mmo/incoming/"

        Invoke-Ssh "bash mmo/server.sh switch $version"
    }
    finally {
        foreach ($k in $names) { [Environment]::SetEnvironmentVariable($k, $before[$k]) }
        Remove-Item $archive -ErrorAction SilentlyContinue
        $ErrorActionPreference = "Continue"
        docker rmi @images | Out-Null
    }
    Receive-Backups
    Write-Host "Done. Players get the launcher at $((Get-Content "releases\addresses.txt")[1])"
}

# Copies the backups this PC does not have yet.
function Receive-Backups {
    $to = Join-Path $Root "backups\server"
    New-Item -ItemType Directory -Force $to | Out-Null
    $new = @(Invoke-Ssh "ls mmo/backups" | Where-Object { $_ -match "^[\w.-]+\.dump$" -and -not (Test-Path "$to\$_") })
    foreach ($file in $new) {
        scp @SshOptions -o BatchMode=yes -q "$($Server.ssh):mmo/backups/$file" "$to\part"
        if ($LASTEXITCODE -ne 0) { throw "could not fetch $file" }
        Move-Item "$to\part" "$to\$file"
    }
    Write-Host "Fetched $($new.Count) new backup(s) to backups\server"
}

# A task of Windows that fetches them every day, also later if the PC was off.
function Register-BackupTask {
    $action = New-ScheduledTaskAction -Execute "powershell.exe" -WorkingDirectory $Root `
        -Argument "-NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File `"$Root\scripts\mmo.ps1`" server fetch-backups"
    $settings = New-ScheduledTaskSettingsSet -StartWhenAvailable -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries
    Register-ScheduledTask -TaskName "MMO server backups" -Action $action -Settings $settings `
        -Trigger (New-ScheduledTaskTrigger -Daily -At "12:00") -Force | Out-Null
    Write-Host "Windows fetches the backups every day at 12:00 (task 'MMO server backups')."
}

function Invoke-ServerCommand([string[]]$Words) {
    $usage = @"
usage: scripts\mmo.ps1 server <what>
  setup <name> --ssh <user@address>   once: certificate, passwords, folders
  update [--allow-changes]            build the servers, upload them and the release, switch over
  status | logs [service]
  backup                              save the database now and fetch it
  fetch-backups [--daily]             copy new backups to this PC; --daily: from now on every day
  restore <file>                      replace the server's data with one of its backups (asks first)
"@
    $what, $more = $Words
    $more = @($more)
    if ($what -eq "setup") {
        if ($more.Count -ne 3 -or $more[1] -ne "--ssh") { throw $usage }
        return Initialize-Server $more[0] $more[2]
    }
    if ($what -notin "update", "status", "logs", "backup", "fetch-backups", "restore") { throw $usage }
    if (-not $Server) { throw "there is no server yet: scripts\mmo.ps1 server setup <name> --ssh <user@address>" }
    switch ($what) {
        "update" { Update-Server ($more -contains "--allow-changes") }
        "status" { Invoke-Ssh "bash mmo/server.sh status" }
        "logs" { Invoke-Ssh "bash mmo/server.sh logs $more" }
        "backup" { Invoke-Ssh "bash mmo/server.sh backup"; Receive-Backups }
        "fetch-backups" { if ($more -contains "--daily") { Register-BackupTask }; Receive-Backups }
        "restore" {
            if ("$more" -notmatch "^[\w.-]+\.dump$") { throw "usage: scripts\mmo.ps1 server restore <file in backups/ on the server>" }
            Confirm-Destructive "This replaces ALL accounts, characters and items on $($Server.name) with $more."
            Invoke-Ssh "bash mmo/server.sh restore $more"
        }
    }
}
