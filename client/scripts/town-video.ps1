# Makes the film about the harbour town, from the town as it is now:
#
#   client\scripts\town-video.ps1
#
# Builds the client, films the shots of town-video.mmo in a hidden window, joins them
# with dissolves and adds a quiet track from the recordings in assets\sounds. Nothing is
# shown or played. Needs ffmpeg on the search path and a few GB for a while.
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
    @{ File = 'ambient_wind';       Shot = 6;  At = 2.6; Last = 8;              Volume = 0.35 }
    @{ File = 'ambient_rain_heavy'; Shot = 7;  At = 2;   Last = 8; Until = 7;   Volume = 0.6 }
    @{ File = 'ambient_surf';       Shot = 8;  At = 0;   Last = 8;              Volume = 0.7 }
    # Eleven seconds after the lightning it would really be; nobody waits that long.
    @{ File = 'thunder_far_1';      Shot = 8;  At = 4.2; Last = 9;              Volume = 0.7 }
    @{ File = 'ambient_field';      Shot = 9;  At = 0;   Last = 10;             Volume = 0.45 }
    @{ File = 'ambient_sea';        Shot = 11; At = 0;   Last = 11;             Volume = 0.7 }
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
}
finally {
    Pop-Location
    if (-not $Keep) { Remove-Item -Recurse -Force $shots -ErrorAction SilentlyContinue }
    else { Write-Host "the shots are in $shots" }
}
