# Windows PowerShell has the desktop UI Automation assemblies. Limit the
# search and the single invocation to the test Studio's own window.
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
$studio = Get-Process -Id ([int]$env:ZIGZAG_TEST_PID)
$element = [Windows.Automation.AutomationElement]
$button = [Windows.Automation.PropertyCondition]::new(
    $element::ControlTypeProperty, [Windows.Automation.ControlType]::Button)
$timer = [Diagnostics.Stopwatch]::StartNew()
while (-not $studio.HasExited -and $timer.Elapsed.TotalSeconds -lt 150) {
    Start-Sleep -Milliseconds 300
    $studio.Refresh()
    if (-not $studio.MainWindowHandle) { continue }
    $window = $element::FromHandle($studio.MainWindowHandle)
    if ($window.Current.ProcessId -ne $studio.Id) { throw 'Unexpected Studio process' }
    $buttons = $window.FindAll([Windows.Automation.TreeScope]::Descendants, $button)
    $hits = @($buttons | Where-Object {
        $_.Current.Name -ceq 'Relaunch to Update' -and $_.Current.ProcessId -eq $studio.Id
    })
    if ($hits.Count -ne 1 -or -not $hits[0].Current.IsEnabled -or $hits[0].Current.IsOffscreen) { continue }
    $hits[0].GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke()
    Write-Host 'Invoked Relaunch to Update'
    exit 0
}
throw 'The installed Studio never offered Relaunch to Update.'
