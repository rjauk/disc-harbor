# Makes the copy of Disc Harbor to put on another computer:
#   dist\Disc Harbor <version>\  (Disc Harbor.exe, Read me.txt, licences)
#   dist\DiscHarbor-<version>-windows-x64.zip  (the same, zipped)
# Run it with "Make package.cmd" (double-click), or:
#   powershell -ExecutionPolicy Bypass -File packaging\package.ps1
#
# It's built without Hi-MD writing, whose code (from himd-js) is GPL-2.0-only
# and can't be given out together with the rest (see LICENSES.md).
# -WithHimdWrite builds it in, for your own computers only:
#   powershell -ExecutionPolicy Bypass -File packaging\package.ps1 -WithHimdWrite

param([switch]$WithHimdWrite)

$ErrorActionPreference = 'Stop'
$app = Split-Path -Parent $PSScriptRoot
Set-Location $app

$version = (Select-String -Path 'Cargo.toml' -Pattern '^version\s*=\s*"([^"]+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
Write-Host "Building Disc Harbor $version (release)... this takes a few minutes the first time."
if ($WithHimdWrite) {
    Write-Host "With Hi-MD writing: for your own use only, don't give this copy to others."
    cargo build --release --locked
} else {
    cargo build --release --locked --no-default-features
}
if ($LASTEXITCODE -ne 0) { throw 'The build failed (see above).' }

$dist = Join-Path $app 'dist'
$suffix = if ($WithHimdWrite) { '-personal' } else { '' }
$folder = Join-Path $dist "Disc Harbor $version$suffix"
$zip = Join-Path $dist "DiscHarbor-$version-windows-x64$suffix.zip"
if (Test-Path $folder) { Remove-Item -Recurse -Force $folder }
if (Test-Path $zip) { Remove-Item -Force $zip }
$lic = Join-Path $folder 'Licences'
New-Item -ItemType Directory -Force (Join-Path $lic 'atracdenc') | Out-Null

Copy-Item 'target\release\disc-harbor.exe' (Join-Path $folder 'Disc Harbor.exe')
Copy-Item 'packaging\Read me.txt' $folder
Copy-Item 'LICENSE' (Join-Path $lic 'Disc Harbor - GPL-3.0.txt')
Copy-Item 'licenses\THIRD-PARTY-LICENSES.txt' $lic
Copy-Item 'third_party\atracdenc\LICENSE', 'third_party\atracdenc\LICENSE-libgha', 'third_party\atracdenc\NOTICE.txt' (Join-Path $lic 'atracdenc')
if ($WithHimdWrite) {
    New-Item -ItemType Directory -Force (Join-Path $lic 'himd-js') | Out-Null
    Copy-Item 'third_party\himd-js\*' (Join-Path $lic 'himd-js')
}

Compress-Archive -Path $folder -DestinationPath $zip
$mb = [math]::Round((Get-Item $zip).Length / 1MB, 1)
Write-Host ""
Write-Host "Done: $zip ($mb MB)"
Write-Host "Copy it to the other computer, unzip it and double-click Disc Harbor.exe (see Read me.txt)."
