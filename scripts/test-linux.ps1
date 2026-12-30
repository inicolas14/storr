# Runs the test suite on Linux from a Windows PC: builds here, runs in WSL.
# Needs `rustup target add x86_64-unknown-linux-musl` once.
param([string]$Distro = "Debian")
$ErrorActionPreference = "Stop"

$env:CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER = "rust-lld"
$messages = cargo test --no-run --target x86_64-unknown-linux-musl --message-format=json-render-diagnostics
if ($LASTEXITCODE -ne 0) { exit 1 }

$programs = @($messages | ConvertFrom-Json |
    Where-Object { $_.reason -eq "compiler-artifact" -and $_.profile.test -and $_.executable } |
    ForEach-Object { $_.executable })
if ($programs.Count -eq 0) { Write-Error "No test programs were built" }

$failed = 0
foreach ($program in $programs) {
    $path = wsl -d $Distro -- wslpath -a ($program -replace '\\', '/')
    Write-Host "== $(Split-Path $program -Leaf)"
    wsl -d $Distro -- $path
    if ($LASTEXITCODE -ne 0) { $failed++ }
}
Write-Host "$($programs.Count) test programs run on Linux, $failed failed"
exit [int]($failed -gt 0)
