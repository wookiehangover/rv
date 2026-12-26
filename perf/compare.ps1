$ErrorActionPreference = "Stop"
Push-Location $PSScriptRoot
try {
    $metadata = cargo metadata --format-version 1 --locked --filter-platform x86_64-pc-windows-msvc | ConvertFrom-Json
    if ($LASTEXITCODE) { throw "cargo metadata failed" }
    $manifest = ($metadata.packages | Where-Object name -eq "vnc-rs").manifest_path
    $env:VNC_BASELINE = Split-Path -Parent $manifest
    cargo run --release --locked
    if ($LASTEXITCODE) { throw "codec test failed" }
} finally {
    Pop-Location
}
