# Makes the film about the harbour town, from the town as it is now:
#
#   client\scripts\town-video.ps1
#
# Builds the client, films the shots of town-video.mmo in a hidden window, joins them
# with dissolves and adds a quiet track from the recordings in assets\sounds. Nothing is
# shown or played. Needs ffmpeg on the search path, a few GB for a while and about twenty
# minutes: the sky of every frame is calculated until nothing of an earlier one is left.
# Beside the film it puts a small copy (town-tour-720p.mp4, below 28 MB) to send around
# and pictures of every shot (the folder stills).
# For a quick look:
#   client\scripts\town-video.ps1 -Size 1280x720 -Fps 30 -Out videos\draft.mp4
param(
    [string]$Size = '2560x1440',
    [int]$Fps = 60,
    [string]$Out = 'videos\town-tour.mp4',
    # An mmo-client.exe that is already built.
    [string]$Client,
    # Keep the single shots.
    [switch]$Keep
)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $root 'target' }
$shots = Join-Path $target "town-video-$PID"
if (-not [IO.Path]::IsPathRooted($Out)) { $Out = Join-Path $root $Out }
$numbers = [Globalization.CultureInfo]::InvariantCulture
function Format-Seconds([double]$seconds) { $seconds.ToString('0.000', $numbers) }

# Seconds of a dissolve from one shot to the next.
$dissolve = 1.2

# What is heard: recording, from which shot (and how many seconds after it began) to the
# end of which shot (or so many seconds after that one began), and how loud.
$sounds = @(
    @{ File = 'ambient_sea';        Shot = 1;  At = 0;   Last = 1;              Volume = 0.9 }
    @{ File = 'ambient_lapping';    Shot = 1;  At = 1.5; Last = 1;              Volume = 0.5 }
    @{ File = 'ambient_town';       Shot = 2;  At = 0;   Last = 4;              Volume = 0.7 }
    @{ File = 'ambient_lapping';    Shot = 5;  At = 0;   Last = 5;              Volume = 0.45 }
    @{ File = 'ambient_field';      Shot = 5;  At = 0;   Last = 6;              Volume = 0.6 }
    @{ File = 'ambient_wind';       Shot = 6;  At = 4;   Last = 8; Until = 13;  Volume = 0.35 }
    @{ File = 'ambient_rain_heavy'; Shot = 7;  At = 0;   Last = 8; Until = 12;  Volume = 0.6 }
    @{ File = 'ambient_surf';       Shot = 8;  At = 0;   Last = 8;              Volume = 0.7 }
    # Eleven seconds after the lightning it would really be; nobody waits that long.
    @{ File = 'thunder_far_1';      Shot = 8;  At = 4.2; Last = 8;              Volume = 0.7 }
    @{ File = 'ambient_field';      Shot = 9;  At = 0;   Last = 10;             Volume = 0.45 }
    @{ File = 'ambient_sea';        Shot = 11; At = 0;   Last = 11;             Volume = 0.7 }
)

# Pictures to look at: from which shot, how many seconds after it began.
$stills = @(
    @{ Shot = 1;  At = 2;   Name = '01-night-pier' }
    @{ Shot = 1;  At = 10;  Name = '02-sunrise-pier' }
    @{ Shot = 2;  At = 7.5; Name = '03-forge' }
    @{ Shot = 3;  At = 5;   Name = '04-high-street' }
    @{ Shot = 4;  At = 3.5; Name = '05-market-at-noon' }
    @{ Shot = 5;  At = 6;   Name = '06-stream' }
    @{ Shot = 6;  At = 3;   Name = '07-mill-sun' }
    @{ Shot = 6;  At = 11;  Name = '08-mill-clouds' }
    @{ Shot = 7;  At = 6;   Name = '09-rain-market' }
    @{ Shot = 8;  At = 4;   Name = '10-storm-harbour' }
    @{ Shot = 8;  At = 11;  Name = '11-storm-clears' }
    @{ Shot = 9;  At = 5;   Name = '12-tavern' }
    @{ Shot = 10; At = 4;   Name = '13-church-stars' }
    @{ Shot = 11; At = 9;   Name = '14-over-the-roofs' }
)

$env:MMO_SILENT = '1'
Push-Location $root
try {
    if (-not $Client) {
        cargo build --release -p client
        if ($LASTEXITCODE) { throw 'the client does not build' }
        $Client = Join-Path $target 'release\mmo-client.exe'
    }
    New-Item -ItemType Directory -Force $shots, (Split-Path $Out) | Out-Null
    & $Client --showcase --size $Size --script client\scripts\town-video.mmo --var "fps=$Fps" --var "dir=$($shots -replace '\\', '/')"
    if ($LASTEXITCODE) { throw 'filming failed' }

    # --- The pictures: every shot begins while the one before is still fading
    $files = @(Get-ChildItem $shots -Filter '*.mkv' | Sort-Object Name)
    $starts = @(); $lengths = @(); $inputs = @(); $graph = @()
    $end = 0.0
    for ($i = 0; $i -lt $files.Count; $i++) {
        $length = [double]::Parse((ffprobe -v error -show_entries format=duration -of csv=p=0 $files[$i].FullName), $numbers)
        $start = if ($i) { $end - $dissolve } else { 0.0 }
        $starts += $start; $lengths += $length; $end = $start + $length
        $inputs += '-i', $files[$i].FullName
        $graph += "[${i}:v]settb=AVTB,setpts=PTS-STARTPTS[v$i]"
        if ($i) {
            $before = if ($i -eq 1) { 'v0' } else { "x$($i - 1)" }
            $graph += "[$before][v$i]xfade=transition=fade:duration=${dissolve}:offset=$(Format-Seconds $start)[x$i]"
        }
    }
    $graph += "[x$($files.Count - 1)]fade=t=in:d=0.8,fade=t=out:st=$(Format-Seconds ($end - 1.6)):d=1.6,format=yuv420p[picture]"

    # --- The sound: each recording fades in and out where the pictures do
    $tracks = ''
    for ($i = 0; $i -lt $sounds.Count; $i++) {
        $sound = $sounds[$i]
        $from = $starts[$sound.Shot - 1] + $sound.At
        $to = if ($sound.Until) { $starts[$sound.Last - 1] + $sound.Until } else { $starts[$sound.Last - 1] + $lengths[$sound.Last - 1] }
        $long = $to - $from
        $loop = if ($sound.File -like 'thunder*') { '0' } else { '-1' }
        $inputs += '-stream_loop', $loop, '-i', "assets\sounds\$($sound.File).wav"
        $graph += "[$($files.Count + $i):a]aformat=sample_rates=48000:channel_layouts=stereo,atrim=duration=$(Format-Seconds $long),afade=t=in:d=1.2,afade=t=out:st=$(Format-Seconds ($long - 1.8)):d=1.8,volume=$($sound.Volume.ToString($numbers)),adelay=$([int]($from * 1000)):all=1[a$i]"
        $tracks += "[a$i]"
    }
    $graph += "${tracks}amix=inputs=$($sounds.Count):normalize=0,alimiter=limit=0.7:level=0,afade=t=out:st=$(Format-Seconds ($end - 2)):d=2,apad,atrim=duration=$(Format-Seconds $end)[sound]"

    $list = Join-Path $shots 'graph.txt'
    [IO.File]::WriteAllText($list, ($graph -join ";`n"))
    ffmpeg -hide_banner -loglevel error -nostdin -y @inputs '-/filter_complex' $list -map '[picture]' -map '[sound]' `
        -c:v libx264 -preset slow -crf 18 -pix_fmt yuv420p -colorspace bt709 -color_primaries bt709 -color_trc bt709 `
        -c:a aac -b:a 160k -movflags +faststart $Out
    if ($LASTEXITCODE) { throw 'joining the shots failed' }
    Write-Host ("{0}: {1:0.0} s, {2:0} MB" -f $Out, $end, ((Get-Item $Out).Length / 1MB))

    # --- The small copy: as many bits as fit into 27 MB with the sound
    $small = $Out -replace '\.mp4$', '-720p.mp4'
    $rate = [int](27e6 * 8 / $end / 1000 - 96 - 12)
    $picture = '-vf', 'scale=1280:720:flags=lanczos', '-c:v', 'libx264', '-preset', 'veryslow', '-b:v', "${rate}k", `
        '-passlogfile', (Join-Path $shots 'passes')
    ffmpeg -hide_banner -loglevel error -nostdin -y -i $Out @picture -pass 1 -an -f null NUL
    if ($LASTEXITCODE) { throw 'measuring for the small copy failed' }
    ffmpeg -hide_banner -loglevel error -nostdin -y -i $Out @picture -pass 2 -pix_fmt yuv420p `
        -c:a aac -b:a 96k -movflags +faststart $small
    if ($LASTEXITCODE) { throw 'the small copy failed' }
    Write-Host ("{0}: {1:0.0} MB" -f $small, ((Get-Item $small).Length / 1e6))

    $folder = Join-Path (Split-Path $Out) 'stills'
    if (Test-Path $folder) { Remove-Item (Join-Path $folder '[0-9][0-9]-*.png') }
    New-Item -ItemType Directory -Force $folder | Out-Null
    foreach ($still in $stills) {
        ffmpeg -hide_banner -loglevel error -nostdin -y -ss (Format-Seconds $still.At) -i $files[$still.Shot - 1].FullName `
            -frames:v 1 (Join-Path $folder "$($still.Name).png")
        if ($LASTEXITCODE) { throw 'a picture failed' }
    }
}
finally {
    Pop-Location
    if (-not $Keep) { Remove-Item -Recurse -Force $shots -ErrorAction SilentlyContinue }
    else { Write-Host "the shots are in $shots" }
}
