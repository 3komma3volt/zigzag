# Only for the disposable Windows release runner. Installs real, signed
# packages, including the already-published helper people are running.
param(
    [Parameter(Mandatory)][version]$Version,
    [Parameter(Mandatory)][version]$Baseline
)
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or
    $env:GITHUB_REPOSITORY -ne 'simpsoka/zigzag' -or -not $env:RUNNER_TEMP) {
    throw 'Only run this on the hosted ZigZag release runner.'
}
$first = [version]'0.1.26'
if ($Baseline -lt $first -or $Baseline -gt $Version -or ($Baseline -eq $Version -and $Version -ne $first)) {
    throw "Invalid upgrade from $Baseline to $Version"
}
$dir = Join-Path $env:RUNNER_TEMP 'ZigZag Test'
$homeDir = Join-Path $env:LOCALAPPDATA 'ZigZag\Updates\CURRENTUSER'
$stage = Join-Path $homeDir "$Version"
$checked = Join-Path $env:RUNNER_TEMP 'zigzag-checked'
$trial = Join-Path $env:RUNNER_TEMP "upgrade-$Baseline"
$key = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\{8A3F5864-AD0F-4B12-B0E0-D922FDFD53E9}_is1'
foreach ($path in $key, $dir, $stage, $checked, $trial) {
    if (Test-Path -LiteralPath $path) { throw "Expected a clean runner at $path" }
}
New-Item -ItemType Directory $trial | Out-Null
$candidate = (Resolve-Path "dist\ZigZag-$Version-x86_64-windows-setup.exe").Path
$setup = $candidate
if ($Baseline -lt $Version) {
    $baseUrl = "https://github.com/simpsoka/zigzag/releases/download/v$Baseline"
    $name = "ZigZag-$Baseline-x86_64-windows-setup.exe"
    $setup = Join-Path $trial $name
    Invoke-WebRequest "$baseUrl/$name" -OutFile $setup -MaximumRetryCount 3
    Invoke-WebRequest "$baseUrl/SHA256SUMS-windows.txt" -OutFile "$trial\sums" -MaximumRetryCount 3
    $sha = (Get-FileHash $setup -Algorithm SHA256).Hash
    if ((Get-Content "$trial\sums") -notcontains "$sha  $name") { throw "Bad checksum for $name" }
}
# Authenticate before executing any downloaded installer. Independently,
# the Rust updater checks the profile on both installers and both Studios.
$sig = Get-AuthenticodeSignature -LiteralPath $setup
$eku = $sig.SignerCertificate.Extensions | Where-Object { $_.Oid.Value -eq '2.5.29.37' }
$info = (Get-Item $setup).VersionInfo
if ($sig.Status -ne 'Valid' -or
    $eku.EnhancedKeyUsages.Value -notcontains '1.3.6.1.4.1.311.97.895964087.166153090.192422863.171221642' -or
    $info.FileDescription.Trim() -ne 'ZigZag Setup' -or
    "$($info.FileMajorPart).$($info.FileMinorPart).$($info.FileBuildPart)" -ne "$Baseline" -or
    $info.FilePrivatePart -ne 0) { throw "Unexpected installer for $Baseline" }

Write-Host "Checking ZigZag $Baseline -> $Version"
$quiet = @('/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART')
$install = Start-Process $setup -Wait -PassThru -ArgumentList ($quiet + @(
    '/CURRENTUSER', '/LANG=fr', '/TASKS=addtopath', ('/DIR="{0}"' -f $dir)))
if ($install.ExitCode -ne 0) { throw "Baseline Setup failed ($($install.ExitCode))" }

$env:ZIGZAG_BASELINE = "$Baseline"
$env:XDG_CONFIG_HOME = Join-Path $trial 'config'
$env:ZIGZAG_LANG = 'en'
$env:ZIGZAG_SERVER = 'http://127.0.0.1:1'
$env:ZIGZAG_MCP_PORT = '0'
$env:ZIGZAG_RENDERER = 'wgpu'
# Use the same target and features as the signed release, reusing dependencies.
cargo test --locked --release --features gui,ble --target x86_64-pc-windows-msvc --bin zigzag-studio update::windows::tests::release_upgrade -- --ignored --exact --nocapture
if ($LASTEXITCODE -ne 0 -or (Get-Content -Raw $checked) -ne "$Version") {
    throw 'Updater test failed or did not run.'
}
# An update must bring the original drawing back to the foreground.
$until = [DateTime]::UtcNow.AddSeconds(45)
do {
    Start-Sleep -Milliseconds 300
    $editor = Get-Process -Name ZigZag -ErrorAction SilentlyContinue | Where-Object {
        $_.Path -eq "$dir\ZigZag.exe" -and $_.MainWindowTitle -like '*UpdateTrial*'
    }
    if ([DateTime]::UtcNow -gt $until) { throw "Studio did not reopen the original drawing." }
} until ($editor -and -not (Get-Process -Name relaunch -ErrorAction SilentlyContinue))
# Keep the process handle open so ExitCode survives shutdown.
$null = $editor.Handle
if (-not $editor.CloseMainWindow() -or -not $editor.WaitForExit(30000) -or $editor.ExitCode -ne 0) {
    throw 'The updated Studio did not shut down cleanly.'
}
if ((Test-Path "$stage\pending") -or
    -not (Test-Path "$stage\ready") -or
    (Get-Item "$dir\ZigZag.exe").VersionInfo.ProductVersion -ne "$Version" -or
    (Get-FileHash "$dir\ZigZag-setup.exe").Hash -ne (Get-FileHash $candidate).Hash -or
    (Get-ItemPropertyValue -LiteralPath $key -Name DisplayVersion) -ne "$Version" -or
    (Get-ItemPropertyValue -LiteralPath 'HKCU:\Software\ZigZag' -Name Language) -ne 'fr' -or
    ([Environment]::GetEnvironmentVariable('Path', 'User') -split ';') -notcontains $dir) {
    throw "Failed upgrade, rollback, or lost preferences from $Baseline to $Version."
}
$uninstall = Start-Process "$dir\unins000.exe" -Wait -PassThru -ArgumentList $quiet
# Inno finishes from a copy, so wait for its last cleanup pass.
foreach ($try in 1..30) {
    if (-not (Test-Path $dir) -and -not (Test-Path $key)) { break }
    Start-Sleep -Seconds 1
}
if ($uninstall.ExitCode -ne 0 -or (Test-Path $key) -or (Test-Path $dir)) {
    throw 'Uninstall after update failed.'
}
Move-Item -LiteralPath $stage -Destination "$trial\stage"
Move-Item -LiteralPath $checked -Destination "$trial\checked"
Write-Host "Verified $Baseline -> $Version including editor startup and document restoration"
