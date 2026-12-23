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
# To try other sounds under a film that is already there, without filming (seconds):
#   client\scripts\town-video.ps1 -Under videos\town-tour.mp4 -Out videos\try.mp4
param(
    [string]$Size = '2560x1440',
    [int]$Fps = 60,
    [string]$Out = 'videos\town-tour.mp4',
    # An mmo-client.exe that is already built.
    [string]$Client,
    # Keep the single shots.
    [switch]$Keep,
    # A film that is already made: copy its pictures and only mix the sound anew.
    [string]$Under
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

# What is heard. Only recordings of real things, and no music: where each is from says
# assets\sounds\CREDITS.md.
#   File     the recording; several take turns with Every
#   Shot, At from which shot, and how many seconds after it began
#   Last, Until  to the end of which shot, or so many seconds after that one began
#   Volume   how loud; two numbers: from the first to the second on the way
#   Skip     begin so many seconds into the recording
#   Muffled  far away: little is left above so many hertz
#   Once     do not repeat it; without Last it ends by itself and is not faded
#   Every    once every so many seconds, from At until Last or Until
$sounds = @(
    # 1. Pier: small waves, and a gull when the sun is up
    @{ File = 'ambient_sea';            Shot = 1;  At = 0;    Last = 1;              Volume = 0.9 }
    @{ File = 'ambient_lapping';        Shot = 1;  At = 1.5;  Last = 1;              Volume = 0.5 }
    @{ File = 'gull_far';               Shot = 1;  At = 7.2;  Once = $true;          Volume = 0.3 }
    # 2. and 3. Gate, forge and High Street. The smith strikes 1.2 s after the shot began and
    # every 1.2 s from then on (seen in the frames: the hammer is down at 8.4 s). It was the
    # same in two films; look again when the script changes before the shot of the forge.
    @{ File = 'ambient_birds';          Shot = 2;  At = 0;    Last = 3;              Volume = 0.7, 0.5 }
    @{ File = 'ambient_town_bustle';    Shot = 2;  At = 0;    Last = 3;              Volume = 0.4, 1.1 }
    @{ File = 'forge_fire';             Shot = 2;  At = 2.5;  Last = 2;              Volume = 0.05, 0.9 }
    @{ File = 'forge_hammer_1', 'forge_hammer_4', 'forge_hammer_2', 'forge_hammer_5', 'forge_hammer_6', 'forge_hammer_3'
       Shot = 2;  At = 1.2;  Every = 1.2;  Last = 2;  Until = 9.7;                   Volume = 0.12, 0.85 }
    @{ File = 'footsteps_cobbles';      Shot = 3;  At = 0;    Last = 3;              Volume = 0.65 }
    # 4. Market: people, and the fountain among them
    @{ File = 'ambient_market_chatter'; Shot = 3;  At = 3;    Last = 3;              Volume = 0.05, 0.7; Muffled = 1500 }
    @{ File = 'ambient_market_chatter'; Shot = 4;  At = 0;    Last = 4; Skip = 6;    Volume = 0.9 }
    @{ File = 'ambient_town_bustle';    Shot = 4;  At = 0;    Last = 4; Skip = 4;    Volume = 0.5 }
    @{ File = 'fountain';               Shot = 4;  At = 0;    Last = 4;              Volume = 0.4 }
    # 5. Stream
    @{ File = 'ambient_brook';          Shot = 5;  At = 0;    Last = 5;              Volume = 1.0 }
    @{ File = 'ambient_birds';          Shot = 5;  At = 0;    Last = 5; Skip = 16;   Volume = 0.7 }
    # 6. Mill: the wind rises, the sails creak, the birds fall silent
    @{ File = 'ambient_birds';          Shot = 6;  At = 0;    Last = 6; Until = 6;   Volume = 0.6, 0.1 }
    @{ File = 'ambient_wind';           Shot = 6;  At = 0;    Last = 6;              Volume = 0.25, 1.0 }
    @{ File = 'mill_creak';             Shot = 6;  At = 0;    Last = 6; Skip = 5;    Volume = 0.45, 0.7 }
    # 7. and 8. Rain on the square, storm over the harbour
    @{ File = 'ambient_wind';           Shot = 7;  At = 0;    Last = 8; Until = 13;  Volume = 0.35; Skip = 12 }
    @{ File = 'ambient_rain_heavy';     Shot = 7;  At = 0;    Last = 8; Until = 12;  Volume = 0.6 }
    @{ File = 'ambient_market_chatter'; Shot = 7;  At = 0;    Last = 7;              Volume = 0.3; Muffled = 1800 }
    @{ File = 'ambient_surf';           Shot = 8;  At = 0;    Last = 8;              Volume = 0.7 }
    # Eleven seconds after the lightning it would really be; nobody waits that long.
    @{ File = 'thunder_far_1';          Shot = 8;  At = 4.2;  Last = 8; Once = $true; Volume = 0.7 }
    # 9. to 11. Evening and night: guests before the tavern, crickets, one stroke of a bell
    @{ File = 'ambient_night_crickets'; Shot = 9;  At = 0;    Last = 11;             Volume = 0.6, 1.0 }
    @{ File = 'ambient_tavern_chatter'; Shot = 9;  At = 0;    Last = 9; Skip = 3;    Volume = 1.2 }
    @{ File = 'ambient_wind';           Shot = 10; At = 0;    Last = 11; Skip = 30;  Volume = 0.55 }
    @{ File = 'church_bell_far';        Shot = 10; At = 3.2;  Once = $true;          Volume = 0.3 }
    @{ File = 'ambient_tavern_chatter'; Shot = 11; At = 0;    Last = 11; Skip = 12;  Volume = 0.5, 0.25; Muffled = 700 }
    @{ File = 'dog_far';                Shot = 11; At = 4.5;  Once = $true;          Volume = 0.2 }
)

# Pictures to look at: from which shot, how many seconds after it began.
$stills = @(
    @{ Shot = 1;  At = 2;   Name = '01-night-pier' }
    @{ Shot = 1;  At = 6.5; Name = '02-sunrise-pier' }
    @{ Shot = 2;  At = 7.5; Name = '03-forge' }
    @{ Shot = 3;  At = 5;   Name = '04-high-street' }
    @{ Shot = 4;  At = 5.8; Name = '05-market-at-noon' }
    @{ Shot = 5;  At = 8;   Name = '06-stream' }
    @{ Shot = 6;  At = 2;   Name = '07-mill-sun' }
    @{ Shot = 6;  At = 7;   Name = '08-mill-clouds' }
    @{ Shot = 7;  At = 7.5; Name = '09-rain-market' }
    @{ Shot = 8;  At = 4;   Name = '10-storm-harbour' }
    @{ Shot = 8;  At = 11;  Name = '11-storm-clears' }
    @{ Shot = 9;  At = 5;   Name = '12-tavern' }
    @{ Shot = 10; At = 4;   Name = '13-church-stars' }
    @{ Shot = 11; At = 9;   Name = '14-over-the-roofs' }
)

# The sound of the whole film as inputs and filters for ffmpeg; it ends in [sound]. Where
# the shots begin and how long they are, when the film ends, and how many inputs come before.
function Get-Soundtrack([double[]]$starts, [double[]]$lengths, [double]$end, [int]$before) {
    # First what is heard when; a sound with Every becomes one for every time.
    $parts = foreach ($sound in $sounds) {
        $from = $starts[$sound.Shot - 1] + $sound.At
        $to = if ($sound.Until) { $starts[$sound.Last - 1] + $sound.Until }
            elseif ($sound.Last) { $starts[$sound.Last - 1] + $lengths[$sound.Last - 1] }
        $first, $last = @($sound.Volume)[0, -1]
        if (-not $sound.Every) {
            @{ File = $sound.File; From = $from; To = $to; First = $first; Final = $last
                Once = $sound.Once; Skip = [double]$sound.Skip; Muffled = $sound.Muffled }
            continue
        }
        $files = @($sound.File)
        for ($n = 0; ($at = $from + $n * $sound.Every) -lt $to; $n++) {
            $volume = $first + ($last - $first) * ($at - $from) / ($to - $from)
            @{ File = $files[$n % $files.Count]; From = $at; First = $volume; Final = $volume
                Once = $true; Skip = 0.0; Muffled = $sound.Muffled }
        }
    }
    $inputs = @(); $graph = @(); $tracks = ''
    foreach ($part in $parts) {
        $i = $graph.Count
        $chain = @('aformat=sample_rates=48000:channel_layouts=stereo')
        if ($part.Muffled) { $chain += "lowpass=f=$($part.Muffled)" }
        # What lasts to a given time fades in and out where the pictures do.
        $volume = $part.First.ToString($numbers)
        if ($part.To) {
            $long = $part.To - $part.From
            $chain += "atrim=start=$(Format-Seconds $part.Skip):duration=$(Format-Seconds $long)", 'asetpts=PTS-STARTPTS',
                'afade=t=in:d=1.2:curve=qsin', "afade=t=out:st=$(Format-Seconds ($long - 1.8)):d=1.8:curve=qsin"
            if ($part.First -ne $part.Final) {
                $more = ($part.Final - $part.First).ToString($numbers)
                $volume = "'$volume+($more)*t/$(Format-Seconds $long)':eval=frame"
            }
        }
        $chain += "volume=$volume", "adelay=$([int]($part.From * 1000)):all=1"
        if (-not $part.Once) { $inputs += '-stream_loop', '-1' }
        $inputs += '-i', "assets\sounds\$($part.File).wav"
        $graph += "[$($before + $i):a]$($chain -join ',')[a$i]"
        $tracks += "[a$i]"
    }
    # The silence is as long as the film and ends the mix: with `apad` instead ffmpeg at times
    # does not find an end.
    $graph += "anullsrc=r=48000:cl=stereo,atrim=duration=$(Format-Seconds $end)[silence]"
    $graph += "[silence]${tracks}amix=inputs=$($graph.Count):duration=first:normalize=0,alimiter=limit=0.7:level=0,afade=t=out:st=$(Format-Seconds ($end - 2)):d=2[sound]"
    @{ Inputs = $inputs; Graph = $graph }
}

$env:MMO_SILENT = '1'
Push-Location $root
try {
    if ($Under) {
        # How long the shots are says the script: until the last pose of each.
        $starts = @(); $lengths = @(); $end = 0.0
        foreach ($line in Get-Content client\scripts\town-video.mmo) {
            if ($line -match '^pose\s+([\d.]+)') { $length = [double]::Parse($Matches[1], $numbers) }
            if ($line -match '^film \$') {
                $start = if ($starts.Count) { $end - $dissolve } else { 0.0 }
                $starts += $start; $lengths += $length; $end = $start + $length
            }
        }
        $film = [double]::Parse((ffprobe -v error -show_entries format=duration -of csv=p=0 $Under), $numbers)
        if ([Math]::Abs($film - $end) -gt 0.1) { throw "$Under lasts $film s, but the shots of the script $end s" }
        New-Item -ItemType Directory -Force $shots, (Split-Path $Out) | Out-Null
        $track = Get-Soundtrack $starts $lengths $end 1
        $list = Join-Path $shots 'graph.txt'
        [IO.File]::WriteAllText($list, ($track.Graph -join ";`n"))
        $inputs = $track.Inputs
        ffmpeg -hide_banner -loglevel error -nostdin -y -i $Under @inputs '-/filter_complex' $list -map 0:v -map '[sound]' `
            -c:v copy -c:a aac -b:a 160k -movflags +faststart $Out
        if ($LASTEXITCODE) { throw 'mixing the sound failed' }
        Write-Host "$Out has the pictures of $Under"
        return
    }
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

    # --- The sound
    $track = Get-Soundtrack $starts $lengths $end $files.Count
    $inputs += $track.Inputs; $graph += $track.Graph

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
