# From the repo root. The two official installers and their extracted ZIPs
# and SHA256SUMS-windows.txt live under $Releases\v0.1.24 and v0.1.25.
# Only test-specific wrappers run Setup. No registration or shortcuts.
param(
    [Parameter(Mandatory)][string]$Releases,
    [string]$Compiler = 'ISCC.exe'
)
$ErrorActionPreference = 'Stop'
$env:ZIGZAG_TEST_RELEASES = (Resolve-Path $Releases).Path
$trial = Join-Path ([IO.Path]::GetTempPath()) ("zigzag-trial-" + [guid]::NewGuid())
New-Item -ItemType Directory $trial | Out-Null
$env:ZIGZAG_TEST_TRIAL = $trial
try {
    cargo test --locked --features gui --bin zigzag-studio update::windows::tests::signed_windows_releases -- --ignored --exact
    if ($LASTEXITCODE -ne 0) { throw 'Signed release verification failed' }
    foreach ($patch in 24,25) {
        $version = "0.1.$patch"
        $name = "ZigZag-$version-x86_64-windows"
        $path = Join-Path $env:ZIGZAG_TEST_RELEASES "v$version"
        $sum = (Select-String -Path "$path\SHA256SUMS-windows.txt" -SimpleMatch "$name.zip").Line.Split(' ')[0]
        if ((Get-FileHash "$path\$name.zip" -Algorithm SHA256).Hash -ne $sum) { throw "Bad ZIP $name" }
        Expand-Archive "$path\$name.zip" "$trial\$patch"
        & $Compiler /Qp /DUpdaterTrial=1 "/DAppVersion=$version" "/DSourceDir=$trial\$patch\$name" "/DOutputDir=$trial" "/DOutputName=trial$patch" packaging/windows/installer.iss
        if ($LASTEXITCODE -ne 0) { throw 'Could not build trial installer' }
    }
    cargo test --locked --features gui --bin zigzag-studio update::windows::tests::windows_installs_and_recovers -- --ignored --exact
    if ($LASTEXITCODE -ne 0) { throw 'Trial upgrade failed' }
} finally {
    Remove-Item Env:ZIGZAG_TEST_TRIAL, Env:ZIGZAG_TEST_RELEASES
    Remove-Item -Recurse -Force -LiteralPath $trial
}
