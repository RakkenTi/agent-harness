#requires -Version 7.2
[CmdletBinding()]
param()
$ErrorActionPreference = 'Stop'
if (!$IsWindows) { throw 'Run on the native Windows build host.' }
$repo = Split-Path -Parent $PSScriptRoot
$original = $env:CARGO_ENCODED_RUSTFLAGS
try {
    $flags = @($original, "--remap-path-prefix=$HOME=/build", "--remap-path-prefix=$repo=/src")
    $env:CARGO_ENCODED_RUSTFLAGS = ($flags | Where-Object { $_ }) -join [char]31
    & cargo build --locked --release --features custom-protocol --manifest-path "$repo/src-tauri/Cargo.toml" --bin agent-workspace
    if ($LASTEXITCODE) { throw 'Windows build failed.' }
} finally {
    $env:CARGO_ENCODED_RUSTFLAGS = $original
}
