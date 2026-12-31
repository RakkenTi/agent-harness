#requires -Version 7.2
[CmdletBinding()]
param(
    [string]$Image = 'src-tauri/target/release/agent-workspace.exe',
    [string]$Version = '',
    [string]$OutDir = 'dist/windows',
    [string]$MakeNSIS,
    [Parameter(DontShow)][string]$FixtureRoot,
    [Parameter(DontShow)][string]$FixturePin
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
if (-not $IsWindows -or [Runtime.InteropServices.RuntimeInformation]::ProcessArchitecture -ne 'X64') {
    throw 'Build the installer on Windows x64 with PowerShell 7 x64.'
}
$repo = Split-Path -Parent $PSScriptRoot
$manifest = Get-Content -Raw -LiteralPath "$repo/src-tauri/tauri.conf.json" | ConvertFrom-Json
if (!$Version) { $Version = $manifest.version }
if ($Version -cnotmatch '^(0|[1-9][0-9]{0,4})\.(0|[1-9][0-9]{0,4})\.(0|[1-9][0-9]{0,4})$' -or
    ($Version.Split('.') | Where-Object { [int]$_ -gt 65535 })) { throw 'Use major.minor.patch, each in 0-65535.' }
$Image = (Resolve-Path -LiteralPath $Image).ProviderPath
$OutDir = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutDir)
$compiler = Join-Path $env:SystemRoot 'Microsoft.NET\Framework64\v4.0.30319\csc.exe'
if (!$MakeNSIS) {
    $command = Get-Command makensis.exe -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
    if ($command) { $MakeNSIS = $command.Source }
    else {
        $MakeNSIS = @(
            (Join-Path ([Environment]::GetFolderPath('ProgramFilesX86')) 'NSIS\makensis.exe')
            (Join-Path $env:ProgramFiles 'NSIS\makensis.exe')
        ) | Where-Object { Test-Path -LiteralPath $_ -PathType Leaf } | Select-Object -First 1
    }
}
if (!$MakeNSIS) { throw 'Supply the path to a trusted NSIS 3 compiler using -MakeNSIS.' }
$MakeNSIS = (Resolve-Path -LiteralPath $MakeNSIS).ProviderPath
# Catch path-bearing diagnostics before creating an installer or publishing a feed.
# Check both alignments of UTF-16 strings in the native image.
function Assert-PortableImage([string]$Path) {
    $bytes = [IO.File]::ReadAllBytes($Path)
    $prefixes = @($HOME, $repo, [Environment]::GetFolderPath('UserProfile')) |
        Where-Object { $_ -and $_.Length -gt 3 } | Sort-Object -Unique
    foreach ($format in 'UTF8','Wide','OddWide') {
        $text = switch ($format) {
            'UTF8' { [Text.Encoding]::UTF8.GetString($bytes) }
            'Wide' { [Text.Encoding]::Unicode.GetString($bytes) }
            'OddWide' { [Text.Encoding]::Unicode.GetString($bytes, 1, $bytes.Length - 1) }
        }
        $text = $text.Replace('/', '\')
        foreach ($prefix in $prefixes) {
            if ($text.Contains($prefix.Replace('/', '\'), [StringComparison]::OrdinalIgnoreCase)) {
                throw 'Local build path in application image. Rebuild with scripts/windows-build.ps1.'
            }
        }
        if ($text -match '(?i)[a-z]:\\Users\\[^\\\x00-\x1F]{1,128}\\(?:\.cargo|\.rustup)\\') {
            throw 'Local build path in application image. Rebuild with scripts/windows-build.ps1.'
        }
    }
}

$stream = [IO.File]::OpenRead($Image)
try {
    $reader = [IO.BinaryReader]::new($stream)
    if ($reader.ReadUInt16() -ne 0x5a4d) { throw 'Expected a Windows executable.' }
    $stream.Position = 60
    $stream.Position = $reader.ReadUInt32()
    if ($reader.ReadUInt32() -ne 0x4550 -or $reader.ReadUInt16() -ne 0x8664) { throw 'Expected an x64 PE image.' }
} finally { $stream.Dispose() }
$hash = (Get-FileHash -LiteralPath $Image -Algorithm SHA256).Hash
$licensePath = Join-Path $repo 'LICENSE'
$noticesPath = Join-Path $repo 'THIRD-PARTY-NOTICES.txt'
$remaining = 10MB
foreach ($file in @($licensePath, $noticesPath)) {
    $item = Get-Item -LiteralPath $file
    if ($item.PSIsContainer -or $item.Attributes.HasFlag([IO.FileAttributes]::ReparsePoint) -or
        $item.Length -lt 1 -or $item.Length -gt $remaining) {
        throw 'Expected two ordinary license text files, up to 10 MiB in total.'
    }
    $bytes = [IO.File]::ReadAllBytes($file)
    $text = [Text.UTF8Encoding]::new($false, $true).GetString($bytes).TrimStart([char]0xfeff)
    if ($bytes.Length -ne $item.Length -or [string]::IsNullOrWhiteSpace($text) -or $text.Contains([char]0)) {
        throw 'Expected nonempty UTF-8 license text.'
    }
    $remaining -= $bytes.Length
}
$licenseHash = (Get-FileHash -LiteralPath $licensePath -Algorithm SHA256).Hash
$noticesHash = (Get-FileHash -LiteralPath $noticesPath -Algorithm SHA256).Hash
$flags = @()
$pin = [string]$env:HARNESS_DESKTOP_RELEASE_PUBLIC_KEY
$config = "static class Config { public const string Version = ""$Version"", Hash = ""$hash"";"
$config += "public const string LicenseHash = ""$licenseHash"", NoticesHash = ""$noticesHash"";"
$base = "Agent-Harness-$Version-x64-setup"
if ($FixtureRoot) {
    $pin = $FixturePin
    $FixtureRoot = (Resolve-Path -LiteralPath $FixtureRoot).ProviderPath
    $id = [IO.File]::ReadAllText((Join-Path $FixtureRoot 'fixture.id'))
    if ($id -cnotmatch '^[a-f0-9]{32}$' -or $id -cne $env:AGENT_SETUP_FIXTURE -or
        $FixtureRoot -ne (Join-Path $repo ".lab\windows-$id") -or $OutDir -ne $FixtureRoot) {
        throw 'Fixture packages are restricted to a fresh installer test directory.'
    }
    $flags = @('/define:FIXTURE')
    $config += 'public const string Id = "' + $id + '", Root = @"' + $FixtureRoot.Replace('"', '""') + '";'
    $base = "Fixture-$Version-" + $hash.Substring(0, 12)
} else {
    Assert-PortableImage $Image
    if ($FixturePin) { throw 'A fixture pin requires an authorized fixture root.' }
    if ($env:HARNESS_DESKTOP_RELEASE_FEED -and !$pin) { throw 'A verified release feed needs its matching public pin.' }
    if ($pin -and ![Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($Image)).Contains($pin)) {
        throw 'The release pin is missing from this image.'
    }
    $config += 'public const string ProductId = "dev.agentharness.universal";'
    $cargo = Get-Content -Raw -LiteralPath "$repo/src-tauri/Cargo.toml"
    $package = Get-Content -Raw -LiteralPath "$repo/package.json" | ConvertFrom-Json
    $native = [regex]::Match($cargo, '(?m)^version\s*=\s*"([^"]+)"').Groups[1].Value
    $info = [Diagnostics.FileVersionInfo]::GetVersionInfo($Image)
    if ($manifest.productName -cne 'Agent Harness Desktop' -or $manifest.identifier -cne 'dev.agentharness.universal' -or
        $manifest.version -cne $Version -or $native -cne $Version -or $package.version -cne $Version -or
        $info.ProductName -cne 'Agent Harness Desktop' -or $info.FileVersion -notin @($Version,"$Version.0") -or
        [IO.Path]::GetFileName($Image) -ine 'agent-workspace.exe') {
        throw 'Production identity or version mismatch. Supply the matching release image.'
    }
}
if ($pin -and ($pin -cnotmatch '^[a-zA-Z0-9+/]{43}=$' -or
    [Convert]::ToBase64String([Convert]::FromBase64String($pin)) -cne $pin)) {
    throw 'Expected the 32-byte Ed25519 release pin in standard base64.'
}
[void][IO.Directory]::CreateDirectory($OutDir)
$setup = Join-Path $OutDir "$base.exe"
if ((Test-Path -LiteralPath $setup) -or (Test-Path -LiteralPath "$setup.sha256")) {
    throw 'Choose an empty output location to preserve existing setup and checksum files.'
}
$work = Join-Path $OutDir ('.package-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $work | Out-Null
try {
    $helper = Join-Path $work 'Lifecycle.exe'
    $staged = Join-Path $work 'package.exe'
    $payload = Join-Path $work 'Image.bin'
    $order = "$PSScriptRoot\windows-release-order.cs"
    $inputs = @($MakeNSIS, $compiler, $licensePath, $noticesPath, "$PSScriptRoot\agent.nsi", "$PSScriptRoot\windows-lifecycle.cs", $order, "$repo\src-tauri\icons\icon.ico")
    $verifyFlag = @()
    $verifierHash = ''
    if ($pin) {
        $project = "$PSScriptRoot\receipt-verifier"
        $inputs += @("$project\Cargo.toml", "$project\Cargo.lock", "$project\src\main.rs")
        $verifiedInputs = (Get-FileHash -LiteralPath $inputs).Hash -join ','
        $target = Join-Path $repo '.lab\setup-verifier'
        # Keep local compiler paths out of the distributed verifier, including paths with spaces.
        $originalFlags = $env:CARGO_ENCODED_RUSTFLAGS
        try {
            $pathFlags = @($originalFlags, "--remap-path-prefix=$HOME=/build", "--remap-path-prefix=$repo=/src")
            $env:CARGO_ENCODED_RUSTFLAGS = ($pathFlags | Where-Object { $_ }) -join [char]31
            & cargo build --offline --release --locked --manifest-path "$project\Cargo.toml" --target-dir $target | Out-Host
        } finally {
            $env:CARGO_ENCODED_RUSTFLAGS = $originalFlags
        }
        if ($LASTEXITCODE -ne 0 -or ((Get-FileHash -LiteralPath $inputs).Hash -join ',') -cne $verifiedInputs) {
            throw 'Could not build the pinned receipt verifier.'
        }
        $verifier = "$target\release\setup-receipt-verifier.exe"
        $bytes = [IO.File]::ReadAllBytes($verifier)
        foreach ($prefix in @($HOME, $repo)) {
            if ([Text.Encoding]::UTF8.GetString($bytes).Contains($prefix) -or [Text.Encoding]::Unicode.GetString($bytes).Contains($prefix)) {
                throw 'The packaged verifier includes a private build path.'
            }
        }
        $inputs += $verifier
        $verifierHash = (Get-FileHash -LiteralPath $verifier).Hash
        $verifyFlag = @("/DRECEIPT_VERIFIER=$verifier")
    }
    $config += "public const string Pin = ""$pin"", VerifierHash = ""$verifierHash"";"
    $before = (Get-FileHash -LiteralPath $inputs).Hash -join ','
    if ((Get-FileHash -LiteralPath $licensePath -Algorithm SHA256).Hash -cne $licenseHash -or
        (Get-FileHash -LiteralPath $noticesPath -Algorithm SHA256).Hash -cne $noticesHash) {
        throw 'License input changed during packaging.'
    }
    [IO.File]::Copy($Image, $payload)
    if ((Get-FileHash -LiteralPath $payload).Hash -ne $hash) { throw 'Payload changed while staging.' }
    Set-Content -LiteralPath "$work\Config.cs" -Value ($config + '}') -Encoding utf8BOM
    & $compiler /nologo /target:exe /platform:x64 /optimize+ /debug- /warnaserror+ /reference:System.Web.Extensions.dll /reference:System.Security.dll @flags "/out:$helper" "$work\Config.cs" "$PSScriptRoot\windows-lifecycle.cs" $order | Out-Host
    if ($LASTEXITCODE -ne 0) { throw 'Lifecycle helper compilation failed.' }
    & $MakeNSIS /V2 /NOCONFIG "/DVERSION=$Version" "/DHELPER=$helper" "/DIMAGE=$payload" "/DLICENSEFILE=$licensePath" "/DNOTICESFILE=$noticesPath" "/DOUTPUT=$staged" @verifyFlag "$PSScriptRoot\agent.nsi" | Out-Host
    if ($LASTEXITCODE -ne 0 -or !(Test-Path -LiteralPath $staged)) { throw 'NSIS packaging failed.' }
    if ((Get-FileHash -LiteralPath $payload).Hash -ne $hash -or
        (Get-FileHash -LiteralPath $Image).Hash -ne $hash -or
        ((Get-FileHash -LiteralPath $inputs).Hash -join ',') -ne $before) { throw 'Packaging inputs changed.' }
    $digest = (Get-FileHash -LiteralPath $staged -Algorithm SHA256).Hash
    Set-Content -LiteralPath "$staged.sha256" -Value "$digest  $base.exe" -Encoding ascii
    [IO.File]::Move($staged, $setup)
    [IO.File]::Move("$staged.sha256", "$setup.sha256")
    [pscustomobject]@{ Setup = $setup; SHA256 = $digest; ImageSHA256 = $hash; Fixture = [bool]$FixtureRoot }
} finally {
    foreach ($leaf in 'Config.cs', 'Lifecycle.exe', 'Image.bin', 'package.exe', 'package.exe.sha256') {
        $file = Join-Path $work $leaf
        if ([IO.File]::Exists($file)) { [IO.File]::Delete($file) }
    }
    [IO.Directory]::Delete($work, $false)
}
