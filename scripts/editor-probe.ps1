$ErrorActionPreference='Stop'
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
$process = Get-Process -Id ([int]$env:AGENT_TEST_EDITOR_PID)
$end = [DateTime]::UtcNow.AddSeconds(45)
try {
    while ([DateTime]::UtcNow -lt $end) {
        Start-Sleep -Milliseconds 600
        $process.Refresh()
        if ($process.HasExited) { throw 'The disposable editor process exited early.' }
        if ($process.MainWindowHandle -eq 0 -or $process.MainWindowTitle -notlike '*agent-disposable-line-test*') { continue }
        $window=[Windows.Automation.AutomationElement]::FromHandle($process.MainWindowHandle)
        $all=$window.FindAll([Windows.Automation.TreeScope]::Descendants,[Windows.Automation.Condition]::TrueCondition)
        foreach ($item in $all) {
            if ($item.Current.Name -match '\bLn 73\b') {
                Write-Output 'Disposable file status Ln 73 confirmed'
                return
            }
        }
    }
    throw 'The disposable VS Code window did not expose its line indicator.'
} finally {
    if (!$process.HasExited) { $null = $process.CloseMainWindow() }
}
