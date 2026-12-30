# Times the scanner against gdu on one folder or drive. Reads only.
# The first pair of runs is a warm-up and is not counted. Runs never overlap.
param(
    [Parameter(Mandatory)][string]$Path,
    [Parameter(Mandatory)][string]$Gdu,
    [int]$Runs = 5,
    [int]$Threads = 0
)
$ErrorActionPreference = "Stop"
$scan = Join-Path $PSScriptRoot "..\target\release\examples\scan.exe"
if (-not (Test-Path $scan)) { throw "Run: cargo build --release --example scan" }

function Measure-Run([string]$Program, [string[]]$Arguments) {
    $info = [Diagnostics.ProcessStartInfo]::new($Program)
    $Arguments | ForEach-Object { $info.ArgumentList.Add($_) }
    $info.UseShellExecute = $false
    $info.RedirectStandardOutput = $true
    $process = [Diagnostics.Process]::Start($info)
    $output = $process.StandardOutput.ReadToEndAsync()
    $peak = 0
    while (-not $process.WaitForExit(20)) {
        $process.Refresh()
        try { $peak = [Math]::Max($peak, $process.PeakWorkingSet64) } catch { }
    }
    if ($process.ExitCode -ne 0) { throw "$Program failed with code $($process.ExitCode)" }
    [pscustomobject]@{
        Ms     = [int]($process.ExitTime - $process.StartTime).TotalMilliseconds
        PeakMB = [int]($peak / 1MB)
        Output = $output.Result.Trim()
    }
}

$scanArguments = @($Path, "--json")
if ($Threads -gt 0) { $scanArguments += "--threads", "$Threads" }
$programs = @{
    storr = { Measure-Run $scan $scanArguments }
    gdu   = { Measure-Run $Gdu @("--non-interactive", "--no-progress", "--no-color", "--summarize", "--no-prefix", $Path) }
}
$results = @{ storr = @(); gdu = @() }
foreach ($run in 0..$Runs) {
    $order = if ($run % 2) { "gdu", "storr" } else { "storr", "gdu" }
    foreach ($name in $order) {
        $result = & $programs[$name]
        if ($run -gt 0) { $results[$name] += $result }
    }
}
foreach ($name in "storr", "gdu") {
    $times = @($results[$name].Ms | Sort-Object)
    [pscustomobject]@{
        Program  = $name
        MedianMs = $times[[int][Math]::Floor($times.Count / 2)]
        FastestMs = $times[0]
        SlowestMs = $times[-1]
        PeakMB   = ($results[$name].PeakMB | Measure-Object -Maximum).Maximum
        Output   = $results[$name][-1].Output
    }
}
