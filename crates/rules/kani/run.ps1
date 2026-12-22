<#
Proves the rules of the trade state machine with the Kani model checker, in a
Linux container. Needs only Docker; the first run downloads and builds the
image (about 3 GB).

  crates\rules\kani\run.ps1          prove the rules
  crates\rules\kani\run.ps1 -Demo    break the rules one by one in a copy and
                                     check that Kani notices
#>
param([switch]$Demo)

$Image = "mmo-rules-kani:0.68.0"
$Root = (Resolve-Path "$PSScriptRoot\..\..\..").Path

docker build --quiet --tag $Image $PSScriptRoot
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

$Command = @("bash", "/src/crates/rules/kani/prove.sh")
if ($Demo) { $Command += "--demo" }
docker run --rm --volume "${Root}:/src:ro" $Image @Command
exit $LASTEXITCODE
