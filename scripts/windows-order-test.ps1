#requires -Version 7.2
# In-memory numeric fixtures only. This does not compile setup or read a profile.
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
Add-Type -Path "$PSScriptRoot\windows-release-order.cs"
$checks = 0
function Assert-ReleaseOrder([bool]$Condition) {
    if (!$Condition) { throw "Unexpected version result at check $($script:checks + 1)." }
    ++$script:checks
}
foreach ($patch in 0..11) {
    $source = "1.0.$patch"
    $newer = "1.0.$($patch + 1)"
    Assert-ReleaseOrder ([SetupVersions]::Compare(0, $source, 0, $source) -eq 0)
    Assert-ReleaseOrder ([SetupVersions]::Compare(0, $newer, 0, $source) -gt 0)
    Assert-ReleaseOrder ([SetupVersions]::Compare(0, $source, 0, $newer) -lt 0)
    Assert-ReleaseOrder ([SetupVersions]::SameSeriesReceipt(1, 1, $source, $source, $newer))
    Assert-ReleaseOrder (![SetupVersions]::SameSeriesReceipt(1, 1, $source, $newer, $newer))
    Assert-ReleaseOrder (![SetupVersions]::SameSeriesReceipt(1, 1, $newer, $source, $source))
    # A later series sorts above the old one even for the same display
    # version. Neither direction grants permission to change series.
    Assert-ReleaseOrder ([SetupVersions]::Compare(1, '1.0.0', 0, $source) -gt 0)
    Assert-ReleaseOrder ([SetupVersions]::Compare(0, $source, 1, '1.0.0') -lt 0)
    Assert-ReleaseOrder (![SetupVersions]::SameSeriesReceipt(0, 1, $source, $source, '1.0.0'))
    Assert-ReleaseOrder (![SetupVersions]::SameSeriesReceipt(0, 1, $source, $source, $newer))
    Assert-ReleaseOrder (![SetupVersions]::SameSeriesReceipt(1, 0, '1.0.0', '1.0.0', $newer))
    Assert-ReleaseOrder (![SetupVersions]::SameSeriesReceipt(0, 0, $source, $source, $newer))
}
foreach ($invalid in '01.0.1','1.1','1.0.1.0','1.0.1-rc','1.0.1+fixture','1.0.65536',' 1.0.1') {
    $rejected = $false
    try { [void][SetupVersions]::Compare(0, $invalid, 0, '1.0.0') }
    catch [System.Management.Automation.MethodInvocationException] { $rejected = $true }
    Assert-ReleaseOrder $rejected
}
Assert-ReleaseOrder ([SetupVersions]::Compare(0, '65535.65535.65535', 0, '1.0.0') -gt 0)
Write-Output "$checks in-memory Windows version checks passed."
