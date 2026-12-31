#requires -Version 7.2
[CmdletBinding()]
param([string]$MakeNSIS)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
if (!$IsWindows -or ![Environment]::Is64BitProcess) { throw 'Use Windows x64 and PowerShell 7 x64.' }
$repo = Split-Path -Parent $PSScriptRoot
$id = [guid]::NewGuid().ToString('N')
$root = Join-Path $repo ".lab\windows-$id"
$reg = "Software\AgentHarnessTests.$id"
$key = "HKCU:\$reg"
$folder = Join-Path $root 'Programs\Agent Harness Desktop'
$app = Join-Path $folder 'Agent Harness Desktop.exe'
$un = Join-Path $folder 'Uninstall.exe'
$menu = Join-Path $root 'Menu\Agent Harness Desktop.lnk'
$desk = Join-Path $root 'Desktop\Agent Harness Desktop.lnk'
$pending = Join-Path $folder '.setup\pending.json'
$startup = 'AgentHarnessDesktop'
$oldId = $env:AGENT_SETUP_FIXTURE
$oldStop = $env:AGENT_SETUP_INTERRUPT
$script:checks = 0
function Assert-Setup([bool]$Pass, [string]$Message) {
    if (!$Pass) { throw $Message }
    ++$script:checks
}
function Get-Digest([string]$File) { (Get-FileHash -LiteralPath $File -Algorithm SHA256).Hash }
function New-TestSetup([string]$Version, [string]$Leaf) {
    $inputImage = Join-Path $env:SystemRoot "System32\$Leaf"
    $result = & "$PSScriptRoot\windows-package.ps1" -MakeNSIS $MakeNSIS -Version $Version -Image $inputImage -OutDir $root -FixtureRoot $root -FixturePin $signed.pin
    $leafName = "Fixture-$Version-" + (Get-Digest $inputImage).Substring(0, 12) + '.exe'
    $expected = Join-Path $root $leafName
    Assert-Setup ($result.Fixture -and $result.Setup -ceq $expected) 'Refusing a production setup.'
    Assert-Setup ($result.ImageSHA256 -ceq (Get-Digest $inputImage)) 'Wrong fixture image.'
    Assert-Setup ((Get-Content -LiteralPath "$expected.sha256" -Raw).Trim() -ceq "$(Get-Digest $expected)  $leafName") 'Wrong checksum.'
    return $result
}
function Invoke-TestSetup($Package, [string]$Flags = '', [int]$Expected = 0, [string]$StopAfter = '', [switch]$HoldUninstaller) {
    $file = $Package.Setup
    Assert-Setup ($Package.Fixture -and [IO.Path]::GetDirectoryName($file) -in @($root,$folder) -and
        (Get-Digest $file) -ceq $Package.SHA256 -and $id -ceq [IO.File]::ReadAllText("$root\fixture.id")) 'Fixture authorization failed.'
    $env:AGENT_SETUP_INTERRUPT = $StopAfter
    [IO.File]::Delete("$root\fixture-error.txt")
    $marker = Join-Path $root 'fixture-result.txt'
    [IO.File]::Delete($marker)
    if ($HoldUninstaller) {
        Assert-Setup ($file -ceq $un -and $StopAfter -ceq 'registration') 'Expected an uninstall interruption fixture.'
        $waiting = Join-Path $root 'fixture-uninstall-wait.txt'
        Assert-Setup (![IO.File]::Exists($waiting)) 'Unexpected uninstaller wait receipt.'
        $lock = [IO.File]::Open($un, 'Open', 'Read', 'Read')
        try {
            $p = Start-Process -FilePath $file -ArgumentList "/S $Flags" -WindowStyle Hidden -WorkingDirectory $root -PassThru
            $deadline = [DateTime]::UtcNow.AddSeconds(30)
            while (![IO.File]::Exists($waiting) -and ![IO.File]::Exists($marker) -and [DateTime]::UtcNow -lt $deadline) {
                Start-Sleep -Milliseconds 50
            }
        } finally { $lock.Dispose() }
        Assert-Setup ($p.WaitForExit(30000)) 'Uninstall bootstrap did not exit.'
        Assert-Setup ([IO.File]::Exists($waiting)) 'The uninstaller never observed the held file.'
    } else {
        $p = Start-Process -FilePath $file -ArgumentList "/S $Flags" -WindowStyle Hidden -WorkingDirectory $root -Wait -PassThru
    }
    $deadline = [DateTime]::UtcNow.AddSeconds(30)
    while (![IO.File]::Exists($marker) -and [DateTime]::UtcNow -lt $deadline) {
        Start-Sleep -Milliseconds 100
    }
    Assert-Setup ([IO.File]::Exists($marker)) "No helper receipt for $Flags $StopAfter at $($MyInvocation.ScriptLineNumber)."
    $helperCode = [int][IO.File]::ReadAllText($marker)
    if ($helperCode -ne $Expected -and (Test-Path -LiteralPath "$root\fixture-error.txt")) {
        Write-Host ([IO.File]::ReadAllText("$root\fixture-error.txt"))
    }
    Assert-Setup ($helperCode -eq $Expected) "Helper at $($MyInvocation.ScriptLineNumber) $Flags $StopAfter returned $helperCode, expected $Expected."
    $bootstrap = if ($file -eq $un) { 0 } else { $Expected }
    Assert-Setup ($p.ExitCode -eq $bootstrap) "Fixture setup $([IO.Path]::GetFileName($file)) $Flags $StopAfter returned $($p.ExitCode), expected $bootstrap."
}
function Get-TestUninstaller {
    $receipt = Get-Content -Raw -LiteralPath "$folder\.setup\receipt.json" | ConvertFrom-Json
    Assert-Setup ($receipt.Owner -ceq 'dev.agentharness.universal' -and $receipt.Current.Uninstall -ceq (Get-Digest $un)) 'Wrong fixture uninstaller.'
    return [pscustomobject]@{ Fixture = $true; Setup = $un; SHA256 = $receipt.Current.Uninstall }
}
function Assert-Installed($Package,[string]$Version) {
    foreach ($document in 'LICENSE','THIRD-PARTY-NOTICES.txt') {
        Assert-Setup ((Get-Digest (Join-Path $folder $document)) -ceq (Get-Digest (Join-Path $repo $document))) "Incorrect $document."
    }
    $actual = Get-Digest $app
    Assert-Setup ($actual -ceq $Package.ImageSHA256) "Wrong installed image at line $($MyInvocation.ScriptLineNumber) for $Version. Expected $($Package.ImageSHA256), got $actual."
    $entry = Get-ItemProperty -LiteralPath "$key\Uninstall"
    Assert-Setup ($entry.DisplayName -ceq 'Agent Harness Desktop' -and $entry.InstallLocation -ceq $folder -and
        $entry.DisplayVersion -ceq $Version -and $entry.UninstallString -ceq """$un""" -and
        $entry.Package -ceq $Package.ImageSHA256) 'Wrong registration.'
    Assert-Setup (!(Test-Path -LiteralPath $pending)) 'Pending transaction was not cleared.'
    $link = (New-Object -ComObject WScript.Shell).CreateShortcut($menu)
    Assert-Setup ($link.TargetPath -eq $app -and $link.WorkingDirectory -eq $folder) 'Wrong shortcut target.'
}
if (Test-Path -LiteralPath $key) { throw 'Test registry key already exists.' }
$lab = Join-Path $repo '.lab'
[void][IO.Directory]::CreateDirectory($lab)
if ([IO.File]::GetAttributes($lab).HasFlag([IO.FileAttributes]::ReparsePoint)) { throw 'Redirected test directory.' }
New-Item -Path $root -ItemType Directory | Out-Null
[IO.File]::WriteAllText("$root\fixture.id", $id)
try {
    $env:AGENT_SETUP_FIXTURE = $id
    $replacement = Join-Path $env:SystemRoot 'System32\findstr.exe'
    $signed = @'
import { generateKeyPairSync, sign, createHash } from 'node:crypto'
import { readFileSync } from 'node:fs'
const bytes = readFileSync(process.argv[2])
const { privateKey, publicKey } = generateKeyPairSync('ed25519')
const pin = publicKey.export({ format:'der', type:'spki' }).subarray(-32).toString('base64')
const issued = Date.now() - 172800000
const sha256 = createHash('sha256').update(bytes).digest('hex')
const catalog = {
  arch:'x86_64', expires:issued + 86400000, issued, platform:'windows', product:'dev.agentharness.universal',
  release:{artifact:{file:'Fixture.exe',sha256,size:bytes.length}, minimum:'1.0.0',notes:'Receipt fixture',
    plugin_api:1,protocol:1,schema:1,version:'1.0.1'}, sequence:3,series:1,tools:[],
}
const signature = sign(null,Buffer.from(JSON.stringify(catalog)),privateKey).toString('base64')
console.log(JSON.stringify({pin, document:JSON.stringify({catalog,signature})}))
'@ | node --input-type=module - $replacement | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or !$signed.pin) { throw 'Cannot prepare ephemeral release verification.' }
    $a = New-TestSetup '1.0.0' 'where.exe'
    $b = New-TestSetup '1.1.0' 'find.exe'
    $conflict = New-TestSetup '1.0.0' 'findstr.exe'
    New-Item -Path "$key\Run" -Force | Out-Null
    Set-ItemProperty -LiteralPath "$key\Run" -Name $startup -Value 'foreign'
    Invoke-TestSetup $a -Expected 2
    Assert-Setup (!(Test-Path -LiteralPath $app)) 'Sign-in collision created files.'
    Remove-ItemProperty -LiteralPath "$key\Run" -Name $startup
    $store = Join-Path $folder '.setup'
    [void][IO.Directory]::CreateDirectory($store)
    foreach ($leaf in 'previous.license','previous.notices') {
        $saved = Join-Path $store $leaf
        Assert-Setup (![IO.File]::Exists($saved)) 'Unexpected pre-existing fixture file.'
        [IO.File]::WriteAllText($saved, 'unowned recovery copy')
        Invoke-TestSetup $a -Expected 2
        Assert-Setup ([IO.File]::ReadAllText($saved) -ceq 'unowned recovery copy' -and
            ![IO.File]::Exists($app) -and ![IO.File]::Exists($un) -and ![IO.File]::Exists($pending) -and
            ![IO.File]::Exists((Join-Path $store 'receipt.json')) -and !(Test-Path -LiteralPath "$key\Uninstall")) "Setup claimed $leaf."
        [IO.File]::Delete($saved)
    }
    Invoke-TestSetup $a -Expected 77 -StopAfter 'shortcuts'
    Assert-Setup (Test-Path -LiteralPath $pending) 'Missing first-install journal.'
    Invoke-TestSetup $a '/RECOVER'
    Assert-Setup (!(Test-Path -LiteralPath $app) -and !(Test-Path -LiteralPath $menu)) 'First install was not reversed.'
    Invoke-TestSetup $a
    Assert-Installed $a '1.0.0'
    Invoke-TestSetup $conflict -Expected 2
    Assert-Installed $a '1.0.0'
    Assert-Setup (!(Test-Path -LiteralPath $desk) -and !$((Get-Item -LiteralPath "$key\Run").GetValue($startup))) 'Unexpected opt-in.'
    [IO.File]::Delete($menu)
    [IO.File]::Delete($app)
    [IO.File]::Delete($un)
    [IO.File]::Delete((Join-Path $folder 'LICENSE'))
    [IO.File]::Delete((Join-Path $folder 'THIRD-PARTY-NOTICES.txt'))
    Remove-ItemProperty -LiteralPath "$key\Uninstall" -Name 'DisplayName'
    Invoke-TestSetup $a '/DESKTOP /STARTUP'
    Assert-Installed $a '1.0.0'
    Assert-Setup ((Test-Path -LiteralPath $desk) -and (Get-ItemPropertyValue -LiteralPath "$key\Run" -Name $startup) -ceq """$app"" --tray") 'Opt-in failed.'
    [IO.File]::WriteAllText("$folder\keep.txt", 'unrelated')
    $lock = [IO.File]::Open($app, 'Open', 'Read', 'None')
    try { Invoke-TestSetup $b -Expected 2 } finally { $lock.Dispose() }
    Assert-Installed $a '1.0.0'
    # The image changes first. A read-shared uninstaller prevents the second replacement.
    $lock = [IO.File]::Open($un, 'Open', 'Read', 'Read')
    try { Invoke-TestSetup $b -Expected 2 } finally { $lock.Dispose() }
    Assert-Installed $a '1.0.0'
    Invoke-TestSetup $b -Expected 77 -StopAfter 'image'
    Assert-Setup ((Get-Digest $app) -ceq $b.ImageSHA256 -and (Test-Path -LiteralPath $pending)) 'Upgrade interruption fixture failed.'
    Invoke-TestSetup $a '/RECOVER'
    Assert-Installed $a '1.0.0'
    Invoke-TestSetup $b -Expected 77 -StopAfter 'registration'
    Invoke-TestSetup $b
    Assert-Installed $b '1.1.0'
    Invoke-TestSetup $a -Expected 2
    Assert-Installed $b '1.1.0'
    Invoke-TestSetup $b '/ROLLBACK'
    Assert-Installed $a '1.0.0'
    $original = [IO.File]::ReadAllBytes($app)
    [IO.File]::WriteAllText($app, 'foreign replacement')
    Invoke-TestSetup $b -Expected 2
    Assert-Setup ([IO.File]::ReadAllText($app) -ceq 'foreign replacement') 'Foreign replacement overwritten.'
    [IO.File]::WriteAllBytes($app, $original)
    # A successful in-place update leaves the setup receipt untouched.
    $profile = Join-Path $root 'workspace-v1'
    $updates = Join-Path $profile 'Updates'
    $ticket = [guid]::NewGuid().ToString('D')
    $ticketRoot = Join-Path $updates $ticket
    [void][IO.Directory]::CreateDirectory($ticketRoot)
    $state = @{id=$ticket;launcher="\\?\$app";profile="\\?\$profile";phase='Healthy';protocol=1;schema=1;from='1.0.0';from_series=1;to_series=1;
        at=[DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds();to='1.0.1';target=(Get-Digest $replacement).ToLowerInvariant()}
    function Write-TestTicket([string]$Name, [string]$Text) {
        [IO.File]::WriteAllBytes($Name,[Security.Cryptography.ProtectedData]::Protect(
            [Text.Encoding]::UTF8.GetBytes($Text),$null,[Security.Cryptography.DataProtectionScope]::CurrentUser))
    }
    Write-TestTicket "$updates\current.state" $ticket
    Write-TestTicket "$ticketRoot\ticket.state" ($state | ConvertTo-Json -Compress)
    [IO.File]::Copy($replacement,$app,$true)
    [IO.File]::WriteAllText("$ticketRoot\catalog.json",$signed.document.Replace('fixture','changed'))
    Invoke-TestSetup $a -Expected 2
    Assert-Setup ((Get-Digest $app) -ceq (Get-Digest $replacement)) 'Tampered receipt authorized setup.'
    [IO.File]::WriteAllText("$ticketRoot\catalog.json",$signed.document)
    $state.from_series = 0
    Write-TestTicket "$ticketRoot\ticket.state" ($state | ConvertTo-Json -Compress)
    Invoke-TestSetup $a -Expected 2
    $state.from_series = 1
    $state.phase = 'Testing'
    Write-TestTicket "$ticketRoot\ticket.state" ($state | ConvertTo-Json -Compress)
    Invoke-TestSetup $a -Expected 2
    $state.phase = 'Healthy'
    Write-TestTicket "$ticketRoot\ticket.state" ($state | ConvertTo-Json -Compress)
    $updated = [pscustomobject]@{ ImageSHA256 = Get-Digest $replacement }
    [IO.File]::Delete($menu)
    Invoke-TestSetup $a
    Assert-Installed $updated '1.0.1'
    [IO.File]::WriteAllText("$ticketRoot\catalog.json",$signed.document.Replace('fixture','changed'))
    # The NSIS uninstaller bootstrap returns 0 after detaching. The fixture
    # helper's diagnostic and unchanged installed files prove the refusal.
    Invoke-TestSetup (Get-TestUninstaller) -Expected 2
    Assert-Setup ([IO.File]::ReadAllText("$root\fixture-error.txt").Contains('The signed update receipt does not authorize this image.')) 'Expected a rejected signed receipt.'
    Assert-Installed $updated '1.0.1'
    [IO.File]::WriteAllText("$ticketRoot\catalog.json",$signed.document)
    Invoke-TestSetup $b -Expected 77 -StopAfter 'registration'
    Invoke-TestSetup $b '/RECOVER'
    Assert-Installed $updated '1.0.1'
    Invoke-TestSetup $b
    Assert-Installed $b '1.1.0'
    Invoke-TestSetup $b '/ROLLBACK'
    Assert-Installed $updated '1.0.1'
    Invoke-TestSetup $a '/ROLLBACK'
    Assert-Installed $a '1.0.0'
    [IO.File]::Copy($replacement,$app,$true)
    Invoke-TestSetup (Get-TestUninstaller)
    Assert-Setup (!(Test-Path -LiteralPath $app) -and !(Test-Path -LiteralPath $un)) 'Signed image removal failed.'
    Assert-Setup (Test-Path -LiteralPath "$ticketRoot\catalog.json") 'Uninstaller touched retained profile.'
    [IO.File]::Delete("$folder\keep.txt")
    Invoke-TestSetup $a '/DESKTOP /STARTUP'
    [IO.File]::WriteAllText("$folder\keep.txt", 'unrelated')
    Invoke-TestSetup $b
    $store = Join-Path $folder '.setup'
    $previous = [IO.File]::ReadAllBytes("$store\previous.image")
    [IO.File]::WriteAllText("$store\previous.image", 'changed')
    Invoke-TestSetup $b '/ROLLBACK' 2
    Assert-Installed $b '1.1.0'
    [IO.File]::WriteAllBytes("$store\previous.image", $previous)
    Invoke-TestSetup (Get-TestUninstaller) -StopAfter 'registration' -Expected 77 -HoldUninstaller
    Assert-Setup (Test-Path -LiteralPath $pending) 'Missing interrupted removal journal.'
    Invoke-TestSetup $b '/RECOVER'
    Assert-Installed $b '1.1.0'
    Set-ItemProperty -LiteralPath "$key\Run" -Name $startup -Value 'foreign'
    [IO.File]::WriteAllText($desk, 'edited')
    [IO.File]::WriteAllText((Join-Path $folder 'LICENSE'), 'personal copy')
    Invoke-TestSetup (Get-TestUninstaller)
    Assert-Setup (!(Test-Path -LiteralPath $app) -and !(Test-Path -LiteralPath $un) -and !(Test-Path -LiteralPath $menu) -and
        !(Test-Path -LiteralPath "$key\Uninstall") -and !(Test-Path -LiteralPath $store)) 'Owned installation files remain.'
    Assert-Setup ([IO.File]::ReadAllText($desk) -ceq 'edited' -and [IO.File]::ReadAllText("$folder\keep.txt") -ceq 'unrelated' -and
        (Get-ItemPropertyValue -LiteralPath "$key\Run" -Name $startup) -ceq 'foreign') 'Unowned data changed.'
    Assert-Setup ([IO.File]::ReadAllText((Join-Path $folder 'LICENSE')) -ceq 'personal copy' -and
        !(Test-Path -LiteralPath (Join-Path $folder 'THIRD-PARTY-NOTICES.txt'))) 'Incorrect license ownership after removal.'
    Write-Output "Windows installer lifecycle passed ($script:checks checks)."
} finally {
    $env:AGENT_SETUP_FIXTURE = $oldId
    $env:AGENT_SETUP_INTERRUPT = $oldStop
    if ($id -cmatch '^[a-f0-9]{32}$' -and $reg -ceq "Software\AgentHarnessTests.$id" -and
        $root -ceq (Join-Path $repo ".lab\windows-$id") -and
        [IO.Path]::GetFullPath($root) -ceq $root -and
        ![IO.File]::GetAttributes($root).HasFlag([IO.FileAttributes]::ReparsePoint) -and
        [IO.File]::ReadAllText("$root\fixture.id") -ceq $id) {
        [Microsoft.Win32.Registry]::CurrentUser.DeleteSubKeyTree($reg, $false)
        Remove-Item -LiteralPath $root -Recurse -Force
    } else { throw 'Refusing cleanup outside the authorized test area.' }
}
